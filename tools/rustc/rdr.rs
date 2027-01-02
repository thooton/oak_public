//! Relink, don't rebuild: a library isn't compiled again when nothing it can
//! see of the crates it uses has changed. Cargo compiles what uses a changed
//! crate, always; here that returns at once, with the library there was.
//!
//! Beside a library in `deps/` go, as it is compiled:
//!
//! - `.api`: a hash of what other crates can see of it.
//! - `.svh`: rustc's own hash of it, which those that use it have in them.
//! - `.places`: a hash of exactly where in its files a panic can be that was
//!   copied out of it.
//! - `.deps`: Oak's crates it was compiled against, with their `.svh`; marked
//!   when it has such places of theirs.
//! - `.key`: what it was made from: the arguments, its sources, the variables
//!   it reads, and the `.api` of what it uses. The same key again is the same
//!   library, but for the hashes in it, which are written over (`tell`).
//! - `.rlib.kept`, `.rmeta.kept`: it, under a name Cargo doesn't delete.
//!
//! What `.api` leaves out must be what no other crate can tell. It has every
//! definition in order, since crates refer to each other's by number, private
//! ones too; each item as written, without its body; what rustc works out of
//! the bodies (types of closures and `impl Trait`, values of constants); and
//! the bodies other crates get a copy of. That is what rustc writes into
//! `.rmeta` (`rustc_metadata/src/rmeta/encoder.rs`; only with the compiler it was
//! compared with is anything skipped: `cargo.sh`) without documentation and places in the source, but
//! for the line and column of a panic that is copied. So a skipped crate has its
//! dependencies' old places, and a note in an error may point a little off.

use rustc_data_structures::fx::FxHashSet;
use rustc_data_structures::stable_hash::{StableHash, StableHasher};
use rustc_errors::{DiagInner, ErrorGuaranteed, TRACK_DIAGNOSTIC};
use rustc_hir::def::DefKind;
use rustc_hir::def_id::{LOCAL_CRATE, LocalDefId};
use rustc_hir::{self as hir};
use rustc_middle::ich::StableHashState;
use rustc_middle::mir::{Body, TerminatorKind};
use rustc_middle::mir::visit::Visitor;
use rustc_middle::query::LocalCrate;
use rustc_middle::ty::{AssocContainer, TyCtxt};
use rustc_span::{DUMMY_SP, Span};
use rustc_span::def_id::CrateNum;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

type Svh = rustc_data_structures::svh::Svh;
type Track = fn(DiagInner, &mut dyn FnMut(DiagInner) -> Option<ErrorGuaranteed>) -> Option<ErrorGuaranteed>;

/// Where the library being compiled has its `.api`.
static OUT: OnceLock<Option<PathBuf>> = OnceLock::new();
static CRATE_HASH: OnceLock<for<'tcx> fn(TyCtxt<'tcx>, LocalCrate) -> Svh> = OnceLock::new();
/// rustc had something to say: compiled again, it says it again.
static SAID: AtomicBool = AtomicBool::new(false);
static TRACK: OnceLock<&'static Track> = OnceLock::new();

/// Has the compile under way write what `skip` needs.
pub fn watch(config: &mut rustc_interface::Config) {
    config.psess_created = Some(Box::new(|_| {
        let _ = TRACK.set(&*TRACK_DIAGNOSTIC);
        TRACK_DIAGNOSTIC.swap(
            &((|diag, emit| {
                SAID.store(true, Ordering::Relaxed);
                TRACK.get().unwrap()(diag, emit)
            }) as Track),
        );
    }));
}

pub fn provide(providers: &mut rustc_middle::util::Providers) {
    if OUT.get_or_init(|| stem(&std::env::args().collect::<Vec<_>>()).map(|s| with(&s, "api"))).is_some() {
        let _ = CRATE_HASH.set(providers.queries.crate_hash);
        providers.queries.crate_hash = crate_hash;
    }
}

struct Api<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    hcx: StableHashState<'a>,
    all: StableHasher,
    /// Parts by name, to tell what changed (`OAK_RUSTC_LOG`).
    parts: Option<std::collections::BTreeMap<&'static str, StableHasher>>,
    places: StableHasher,
    /// The crates that have some of those places.
    theirs: FxHashSet<CrateNum>,
}

/// The places left in a body.
struct Told(Vec<Span>);

impl<'tcx> Visitor<'tcx> for Told {
    fn visit_span(&mut self, span: Span) {
        if !span.is_dummy() {
            self.0.push(span);
        }
    }
}

impl Api<'_, '_> {
    fn put(&mut self, part: &'static str, v: impl StableHash) {
        self.hcx.while_hashing_spans(false, |hcx| {
            v.stable_hash(hcx, &mut self.all);
            if let Some(parts) = &mut self.parts {
                v.stable_hash(hcx, parts.entry(part).or_default());
            }
        });
    }

    /// A body others get, with the places a panic in it tells (`forget_lines`
    /// took out the rest).
    fn put_body(&mut self, part: &'static str, body: &Body<'_>) {
        self.put(part, body);
        let mut told = Told(vec![]);
        told.visit_body(body);
        let map = self.tcx.sess.source_map();
        for span in told.0 {
            let at = map.lookup_char_pos(span.lo());
            self.put(part, (at.file.stable_id, at.line, at.col.0));
            let file = map.lookup_source_file(span.lo());
            (file.stable_id, span.lo().0 - file.start_pos.0, span.hi().0 - file.start_pos.0).stable_hash(&mut self.hcx, &mut self.places);
            self.theirs.insert(file.cnum);
        }
    }
}

fn crate_hash(tcx: TyCtxt<'_>, _: LocalCrate) -> Svh {
    let start = std::time::Instant::now();
    let (hash, parts, places, theirs) = tcx.with_stable_hashing_context(|hcx| {
        let parts = std::env::var_os("OAK_RUSTC_LOG").map(|_| Default::default());
        let mut api = Api { tcx, hcx, all: StableHasher::new(), parts, places: StableHasher::new(), theirs: Default::default() };
        root(&mut api);
        for id in tcx.iter_local_def_id() {
            item(&mut api, id);
        }
        mir(&mut api);
        let hash: rustc_data_structures::fingerprint::Fingerprint = api.all.finish();
        let parts = api.parts.map(|p| p.into_iter().map(|(k, h)| (k, h.finish::<rustc_data_structures::fingerprint::Fingerprint>())).collect::<Vec<_>>());
        let places: rustc_data_structures::fingerprint::Fingerprint = api.places.finish();
        (hash, parts, places, api.theirs)
    });
    let svh = CRATE_HASH.get().unwrap()(tcx, LocalCrate);
    if let Some(Some(to)) = OUT.get() {
        let _ = std::fs::write(to.with_extension("svh"), svh.to_string());
        let _ = std::fs::write(to.with_extension("places"), places.to_string());
        // The crates of ours it was compiled against.
        let mut deps = String::new();
        for &c in tcx.crates(()) {
            if let Some(svh) = tcx.used_crate_source(c).paths().next().map(|p| p.with_extension("svh"))
                && svh.exists()
            {
                deps += &format!("{} {} {}\n", tcx.crate_hash(c), if theirs.contains(&c) { "places" } else { "-" }, svh.display());
            }
        }
        let _ = std::fs::write(to.with_extension("deps"), deps);
        if let Some(parts) = parts {
            let now: Vec<String> = parts.iter().map(|(k, h)| format!("{k} {h}")).collect();
            let was = std::fs::read_to_string(to.with_extension("parts")).unwrap_or_default();
            let changed: Vec<&str> = now.iter().filter(|l| !was.lines().any(|w| w == *l)).map(|l| l.split(' ').next().unwrap()).collect();
            log(&format!("api {} {:.0}ms changed: {}", tcx.crate_name(LOCAL_CRATE), start.elapsed().as_secs_f32() * 1000.0, changed.join(",")));
            let _ = std::fs::write(to.with_extension("parts"), now.join("\n"));
        }
        let _ = std::fs::write(to, Svh::new(hash).to_string());
    }
    svh
}

fn root(api: &mut Api<'_, '_>) {
    let tcx = api.tcx;
    api.put("root", tcx.sess.opts.dep_tracking_hash(true));
    api.put("root", tcx.stable_crate_id(LOCAL_CRATE));
    let shown = |c: CrateNum| tcx.used_crate_source(c).paths().next().and_then(|p| std::fs::read_to_string(p.with_extension("api")).ok()).unwrap_or_else(|| tcx.crate_hash(c).to_string());
    let mut up: Vec<(String, String)> = tcx.crates(()).iter().map(|&c| (format!("{:?}", tcx.stable_crate_id(c)), shown(c))).collect();
    up.sort_by(|a, b| a.0.cmp(&b.0));
    for (id, hash) in up {
        api.put("upstream", (id, hash));
    }
    api.put("root", tcx.hir_krate_attrs());
    api.put("native", tcx.native_libraries(LOCAL_CRATE));
    api.put("symbols", tcx.exported_non_generic_symbols(LOCAL_CRATE));
    api.put("symbols", tcx.exported_generic_symbols(LOCAL_CRATE));
    let impls = tcx.crate_inherent_impls(()).0;
    for (of, impls) in impls.inherent_impls.iter() {
        api.put("impls", (of.to_def_id(), &impls[..]));
    }
    for (of, impls) in impls.incoherent_impls.iter() {
        api.put("impls", (of, &impls[..]));
    }
    for (_, module) in tcx.foreign_modules(LOCAL_CRATE).iter() {
        api.put("native", (module.def_id, &module.foreign_items));
    }
    api.put("root", tcx.has_global_allocator(LOCAL_CRATE));
    api.put("vis", &tcx.resolutions(()).visibilities_for_hashing);
    // (Places elsewhere name a file by its number.)
    for file in tcx.sess.source_map().files().iter().filter(|f| f.cnum == LOCAL_CRATE) {
        api.put("files", file.stable_id);
    }
    // Every item as written. (Of its body it has a number only.)
    for id in tcx.hir_crate_items(()).owners() {
        // (A function's own number there changes with what is in it.)
        match tcx.hir_owner_node(id) {
            hir::OwnerNode::Item(hir::Item { kind: hir::ItemKind::Fn { sig, ident, generics, .. }, .. }) => api.put("items", (sig, ident, generics)),
            hir::OwnerNode::ImplItem(hir::ImplItem { kind: hir::ImplItemKind::Fn(sig, _), ident, generics, .. }) => api.put("items", (sig, ident, generics)),
            hir::OwnerNode::TraitItem(hir::TraitItem { kind: hir::TraitItemKind::Fn(sig, hir::TraitFn::Provided(_)), ident, generics, .. }) => api.put("items", (sig, ident, generics)),
            node => api.put("items", node),
        }
    }
}

fn item(api: &mut Api<'_, '_>, id: LocalDefId) {
    let tcx = api.tcx;
    let (def, kind) = (id.to_def_id(), tcx.def_kind(id));
    // In order: what another crate has of this one is numbers.
    api.put("defs", tcx.def_path_hash(def));
    api.put("defs", kind);
    if kind == DefKind::AnonConst && matches!(tcx.hir_node_by_def_id(id), hir::Node::ConstArg(c) if !matches!(c.kind, hir::ConstArgKind::Anon(..))) {
        return;
    }
    use DefKind::*;
    let attrs = if matches!(kind, Mod | Struct | Union | Enum | Variant | Trait | TyAlias | ForeignTy | TraitAlias | AssocTy | Fn | Const { .. } | Static { .. } | AssocFn | AssocConst { .. } | Macro(..) | Field | Impl { .. } | Use | Closure) { tcx.hir_attrs(tcx.local_def_id_to_hir_id(id)) } else { &[] };
    for attr in attrs.iter().filter(|a| !matches!(a, hir::Attribute::Parsed(hir::attrs::AttributeKind::DocComment { .. }))) {
        api.put("attrs", attr);
    }
    if kind.has_codegen_attrs() {
        api.put("attrs", tcx.codegen_fn_attrs(def));
    }
    if matches!(kind, Mod | Struct | Union | Enum | Variant | Trait | TyAlias | ForeignTy | TraitAlias | AssocTy | Fn | Const { .. } | Static { .. } | Ctor(..) | AssocFn | AssocConst { .. } | Macro(..) | Field) {
        api.put("vis", tcx.local_visibility(id));
    }
    if matches!(kind, Struct | Union | Enum | OpaqueTy | Fn | Ctor(..) | AssocFn) {
        api.put("variances", tcx.variances_of(def));
    }
    if matches!(kind, Fn | AssocFn | Ctor(_, hir::def::CtorKind::Fn)) {
        api.put("sigs", tcx.fn_sig(def));
    }
    if matches!(kind, Struct | Union | Enum | Variant | Trait | TyAlias | ForeignTy | TraitAlias | AssocTy | Fn | Const { .. } | Static { .. } | Ctor(..) | AssocFn | AssocConst { .. } | AnonConst | InlineConst | OpaqueTy | Impl { .. } | Field | TyParam | Closure | SyntheticCoroutineBody) {
        if !matches!(kind, TyParam | Field | Variant) {
            api.put("generics", tcx.generics_of(def));
            api.put("generics", tcx.explicit_predicates_of(def));
            api.put("generics", tcx.inferred_outlives_of(def));
            for param in &tcx.generics_of(def).own_params {
                if let rustc_middle::ty::GenericParamDefKind::Const { has_default: true, .. } = param.kind {
                    api.put("generics", tcx.const_param_default(param.def_id));
                }
            }
        }
    }
    let typed = match kind {
        Struct | Union | Enum | Ctor(..) | Field | Fn | Const { .. } | Static { .. } | TyAlias | ForeignTy | Impl { .. } | AssocFn | AssocConst { .. } | ConstParam | AnonConst | InlineConst | Variant | Closure | SyntheticCoroutineBody => true,
        OpaqueTy => match tcx.opaque_ty_origin(def) {
            hir::OpaqueTyOrigin::FnReturn { parent, .. } | hir::OpaqueTyOrigin::AsyncFn { parent, .. } => !matches!(tcx.hir_node_by_def_id(parent.expect_local()), hir::Node::TraitItem(hir::TraitItem { kind: hir::TraitItemKind::Fn(_, hir::TraitFn::Required(_)), .. })),
            hir::OpaqueTyOrigin::TyAlias { .. } => true,
        },
        AssocTy => match tcx.associated_item(def).container {
            AssocContainer::InherentImpl | AssocContainer::TraitImpl(_) => true,
            AssocContainer::Trait => tcx.defaultness(def).has_value(),
        },
        TyParam => matches!(tcx.hir_node_by_def_id(id), hir::Node::GenericParam(p) if matches!(p.kind, hir::GenericParamKind::Type { default: Some(_), .. })),
        _ => false,
    };
    if typed {
        api.put("types", tcx.type_of(def));
    }
    if let Some(name) = tcx.intrinsic(def) {
        api.put("sigs", name);
    }
    match kind {
        Struct | Union | Enum => {
            let adt = tcx.adt_def(def);
            api.put("adts", adt);
            api.put("adts", adt.repr());
            api.put("adts", tcx.adt_destructor(id));
            api.put("children", tcx.module_children_local(id));
        }
        Mod => api.put("children", tcx.module_children_local(id)),
        Trait | TraitAlias => {
            api.put("traits", tcx.trait_def(def));
            api.put("traits", tcx.explicit_super_predicates_of(def));
            api.put("traits", tcx.explicit_implied_predicates_of(def));
        }
        Impl { of_trait: true } => api.put("impls", tcx.impl_trait_header(def)),
        Static { .. } if !tcx.is_foreign_item(def) => {
            if let Ok(first) = tcx.eval_static_initializer(def) {
                api.put("statics", first);
            }
        }
        OpaqueTy => {
            api.put("opaque", tcx.explicit_item_bounds(def));
            api.put("opaque", tcx.opaque_ty_origin(def));
        }
        Macro(_) => {
            let (_, macro_def, _) = tcx.hir_expect_item(id).expect_macro();
            api.put("macros", macro_def);
        }
        _ => {}
    }
    if matches!(kind, Trait | Impl { .. }) {
        for &of in tcx.associated_item_def_ids(def) {
            api.put("assoc", tcx.associated_item(of));
            if tcx.associated_item(of).container == AssocContainer::Trait && tcx.associated_item(of).is_type() {
                api.put("assoc", tcx.explicit_item_bounds(of));
            }
        }
    }
    if matches!(kind, Fn | AssocFn | Ctor(_, hir::def::CtorKind::Fn) | Impl { of_trait: false }) {
        api.put("sigs", tcx.constness(def));
        if matches!(kind, Fn | AssocFn) {
            api.put("sigs", tcx.asyncness(def));
        }
    }
}

/// The bodies other crates get (`should_encode_mir` in rustc).
fn mir(api: &mut Api<'_, '_>) {
    let tcx = api.tcx;
    let reachable = tcx.reachable_set(());
    for &id in tcx.mir_keys(()) {
        let def = id.to_def_id();
        let (constant, runs) = match tcx.def_kind(id) {
            DefKind::Ctor(..) | DefKind::AnonConst | DefKind::InlineConst | DefKind::AssocConst { .. } | DefKind::Const { .. } => (true, false),
            DefKind::Closure if tcx.is_coroutine(def) => (false, true),
            DefKind::SyntheticCoroutineBody => (false, true),
            DefKind::AssocFn | DefKind::Fn | DefKind::Closure => (tcx.is_const_fn(def), reachable.contains(&id) && (tcx.generics_of(def).requires_monomorphization(tcx) || tcx.cross_crate_inlinable(def))),
            _ => (false, false),
        };
        if !constant && !runs {
            continue;
        }
        api.put("mir", tcx.def_path_hash(def));
        if runs {
            api.put("mir", tcx.cross_crate_inlinable(def));
            api.put_body("mir", tcx.optimized_mir(id));
            if tcx.is_coroutine(def) {
                api.put("mir", tcx.mir_coroutine_witnesses(id));
            }
        }
        if constant {
            // (What it works out to may be a place: `Location::caller`.)
            let mut body = tcx.mir_for_ctfe(id).clone();
            crate::forget_lines(tcx, &mut body);
            // (A check in it, as of overflow, speaks as it is compiled only.)
            for block in body.basic_blocks.as_mut_preserves_cfg() {
                if let Some(end) = &mut block.terminator
                    && matches!(end.kind, TerminatorKind::Assert { .. })
                {
                    end.source_info.span = DUMMY_SP;
                }
            }
            api.put_body("consts", &body);
        }
        for body in tcx.promoted_mir(id) {
            api.put_body("promoted", body);
        }
    }
}

// ---- not compiling again what stayed the same

fn arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    let i = args.iter().position(|a| a == name)?;
    args.get(i + 1).map(String::as_str)
}

fn codegen<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2).filter(|w| w[0] == "-C").find_map(|w| w[1].strip_prefix(name)?.strip_prefix('='))
}

/// The path of a library Cargo has compiled, without its extension. None for
/// all else: programs, checks, and builds with debug info (whose places in
/// the source are part of them).
fn stem(args: &[String]) -> Option<PathBuf> {
    let plain = arg(args, "--crate-type") == Some("lib")
        && args.iter().any(|a| a.starts_with("--emit=") && a.contains("link") && a.contains("metadata"))
        && codegen(args, "incremental").is_some()
        && codegen(args, "debuginfo").is_none_or(|d| d == "0")
        && !args.iter().any(|a| a == "-g");
    plain.then_some(())?;
    Some(Path::new(arg(args, "--out-dir")?).join(format!("lib{}{}", arg(args, "--crate-name")?, codegen(args, "extra-filename")?)))
}

fn with(stem: &Path, ext: &str) -> PathBuf {
    PathBuf::from(format!("{}.{ext}", stem.display()))
}

/// What the library is made from, as all of it is now. None if it was never
/// compiled, or if a source was written to since `start`: what was compiled
/// may then be what it was before.
fn key(args: &[String], start: Option<SystemTime>) -> Option<String> {
    let stem = stem(args)?;
    let name = stem.file_name()?.to_str()?.strip_prefix("lib")?;
    let info = std::fs::read_to_string(stem.with_file_name(format!("{name}.d"))).ok()?;
    let mut h = DefaultHasher::new();
    // (How wide the terminal is changes only how errors look.)
    for arg in args.iter().filter(|a| !a.starts_with("--diagnostic-width")) {
        arg.hash(&mut h);
    }
    for line in info.lines() {
        if let Some(env) = line.strip_prefix("# env-dep:") {
            let name = env.split('=').next()?;
            (name, std::env::var(name).ok()).hash(&mut h);
        } else if let Some(file) = line.strip_suffix(':') {
            let file = file.replace("\\ ", " ");
            if start.is_some_and(|start| std::fs::metadata(&file).and_then(|m| m.modified()).is_ok_and(|at| at >= start)) {
                return None;
            }
            (&file, std::fs::read(&file).ok()?).hash(&mut h);
        }
    }
    for w in args.windows(2).filter(|w| w[0] == "--extern") {
        let Some((_, path)) = w[1].split_once('=') else { continue };
        match std::fs::read(Path::new(path).with_extension("api")) {
            Ok(api) => (path, api).hash(&mut h),
            Err(_) => {
                let m = std::fs::metadata(path).ok()?;
                (path, m.len(), m.modified().ok()?).hash(&mut h);
            }
        }
    }
    // Places it has copies of have to be exactly where they were.
    for line in std::fs::read_to_string(with(&stem, "deps")).ok()?.lines() {
        if let [_, "places", of] = line.splitn(3, ' ').collect::<Vec<_>>()[..] {
            std::fs::read(Path::new(of).with_extension("places")).ok()?.hash(&mut h);
        }
    }
    Some(format!("{:016x}", h.finish()))
}

/// Whether the library there was is the one to make: then it is in place,
/// and Cargo knows.
pub fn skip(args: &[String]) -> bool {
    if !cfg!(skip) {
        return false;
    }
    let Some(stem) = stem(args) else { return false };
    let was = std::fs::read_to_string(with(&stem, "key")).ok();
    let same = was.is_some() && was == key(args, None) && put_back(&stem).is_some();
    if same {
        // (As rustc says it with `--json=artifacts`.)
        for (ext, emit) in [("rmeta", "metadata"), ("rlib", "link")] {
            eprintln!("{{\"$message_type\":\"artifact\",\"artifact\":{:?},\"emit\":\"{emit}\"}}", with(&stem, ext).display().to_string());
        }
        log(&format!("skipped {}", arg(args, "--crate-name").unwrap_or("?")));
    } else {
        // A compile that fails may leave another `.api` with this library.
        let _ = std::fs::remove_file(with(&stem, "key"));
    }
    same
}

fn put_back(stem: &Path) -> Option<()> {
    for ext in ["rmeta", "rlib"] {
        let file = with(stem, ext);
        if !file.exists() {
            std::fs::hard_link(kept(&file), &file).ok()?;
        }
    }
    tell(stem)?;
    let now = SystemTime::now();
    for ext in ["rmeta", "rlib"] {
        std::fs::File::options().write(true).open(with(stem, ext)).ok()?.set_modified(now).ok()?;
    }
    Some(())
}

fn kept(file: &Path) -> PathBuf {
    PathBuf::from(format!("{}.kept", file.display()))
}

/// Writes the hashes its dependencies now have into a library.
fn tell(stem: &Path) -> Option<()> {
    let deps = std::fs::read_to_string(with(stem, "deps")).ok()?;
    let mut changes = vec![];
    let mut now = String::new();
    for line in deps.lines() {
        let [was, places, of] = line.splitn(3, ' ').collect::<Vec<_>>()[..] else { return None };
        let is = std::fs::read_to_string(of).ok()?;
        if was != is {
            changes.push((bytes(was)?, bytes(&is)?));
        }
        now += &format!("{is} {places} {of}\n");
    }
    if changes.is_empty() {
        return Some(());
    }
    // Found in both before either is written to.
    let mut writes = vec![];
    for ext in ["rmeta", "rlib"] {
        let path = with(stem, ext);
        let all = std::fs::read(&path).ok()?;
        for (was, is) in &changes {
            let at = find(&all, was);
            if at.is_empty() {
                return None;
            }
            writes.extend(at.into_iter().map(|at| (path.clone(), at, *is)));
        }
    }
    for (path, at, is) in writes {
        use std::io::{Seek, SeekFrom, Write};
        let mut file = std::fs::File::options().write(true).open(path).ok()?;
        file.seek(SeekFrom::Start(at as u64)).ok()?;
        file.write_all(&is).ok()?;
    }
    std::fs::write(with(stem, "deps"), now).ok()
}

/// A hash as it is in a library.
fn bytes(hex: &str) -> Option<[u8; 16]> {
    Some(u128::from_str_radix(hex, 16).ok()?.to_le_bytes())
}

fn find(all: &[u8], what: &[u8; 16]) -> Vec<usize> {
    let first = u64::from_ne_bytes(what[..8].try_into().unwrap());
    (0..all.len().saturating_sub(15)).filter(|&i| u64::from_ne_bytes(all[i..i + 8].try_into().unwrap()) == first && all[i..i + 16] == *what).collect()
}

/// A compile begun at `start` went well: the next may be skipped.
pub fn done(args: &[String], start: SystemTime) {
    log(&format!("compiled {}{}", arg(args, "--crate-name").unwrap_or("?"), if SAID.load(Ordering::Relaxed) { " (it said something)" } else { "" }));
    let Some(stem) = stem(args) else { return };
    for ext in ["rmeta", "rlib"] {
        let file = with(&stem, ext);
        let _ = std::fs::remove_file(kept(&file));
        let _ = std::fs::hard_link(&file, kept(&file));
    }
    if !SAID.load(Ordering::Relaxed)
        && let Some(key) = key(args, Some(start))
    {
        let _ = std::fs::write(with(&stem, "key"), key);
    }
}

/// To the file `OAK_RUSTC_LOG` names, when it does.
fn log(line: &str) {
    use std::io::Write;
    if let Some(to) = std::env::var_os("OAK_RUSTC_LOG")
        && let Ok(mut file) = std::fs::File::options().append(true).create(true).open(to)
    {
        let _ = writeln!(file, "{line}");
    }
}
