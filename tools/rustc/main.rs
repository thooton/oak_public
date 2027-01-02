//! rustc, splitting Oak's crates so that an edit rebuilds less.
//!
//! An incremental build compiles again each codegen unit an edit touches. rustc
//! makes one unit of a module's own functions, but puts a generic function
//! of another crate in the unit of the module that *defines* it. So every
//! `Vec::from_iter(.. closure ..)` of a crate shares one unit, as does every
//! `egui::Frame::show(|ui| ..)`: a line added anywhere compiles all of them
//! again, one after the other, and everything else waits for that.
//!
//! Here such a function goes with the module whose closure or type it was
//! made for, and a unit that is still large is cut in parts by function.
//!
//! And rustc compares functions with their line numbers, so that what an
//! edit only moved down counts as changed, as does whatever had it inlined.
//! Without debug info a line is of use only where a panic may tell it: the
//! others are left out (`forget_lines`).
//!
//! Last, a crate isn't compiled again when what it can see of those it uses
//! stayed the same (`rdr.rs`).
//!
//! What is compiled, and how, is the same. A crate in one unit (Oak's drawing
//! ones, see Cargo.toml) stays as rustc has it.
//!
//! `cargo.sh` beside this builds it against the installed compiler's own
//! library and runs Cargo with it.

#![feature(rustc_private)]

extern crate rustc_data_structures;
extern crate rustc_driver;
extern crate rustc_errors;
extern crate rustc_hir;
extern crate rustc_index;
extern crate rustc_interface;
extern crate rustc_middle;
extern crate rustc_session;
extern crate rustc_span;

use rustc_data_structures::fx::{FxHashMap, FxIndexMap, FxIndexSet};
use rustc_hir::LangItem;
use rustc_hir::attrs::Linkage;
use rustc_hir::def::DefKind;
use rustc_hir::def_id::{DefId, LOCAL_CRATE, LocalDefId};
use rustc_index::IndexVec;
use rustc_middle::middle::codegen_fn_attrs::CodegenFnAttrFlags;
use rustc_middle::mir::interpret::{Allocation, GlobalAlloc};
use rustc_middle::mir::visit::MutVisitor;
use rustc_middle::mir::{Body, Location, Promoted, SourceScopeData, Terminator, TerminatorKind};
use rustc_middle::mono::{CodegenUnit, CodegenUnitNameBuilder, CollectionMode, InstantiationMode, MonoItem, MonoItemData, MonoItemPartitions, Visibility};
use rustc_middle::ty::{self, GenericArgsRef, InstanceKind, TyCtxt, TypingEnv};
use rustc_session::config::DebugInfo;
use rustc_span::{DUMMY_SP, Span, Symbol, SyntaxContext, sym};
use std::process::ExitCode;
use std::sync::OnceLock;

mod rdr;

type Partition = for<'tcx> fn(TyCtxt<'tcx>, ()) -> MonoItemPartitions<'tcx>;

/// rustc's own partitioning, optimized functions and made-up functions.
static THEIRS: OnceLock<Partition> = OnceLock::new();
static OPTIMIZED: OnceLock<for<'tcx> fn(TyCtxt<'tcx>, LocalDefId) -> &'tcx Body<'tcx>> = OnceLock::new();
static PROMOTED: OnceLock<for<'tcx> fn(TyCtxt<'tcx>, LocalDefId) -> &'tcx IndexVec<Promoted, Body<'tcx>>> = OnceLock::new();
static SHIMS: OnceLock<for<'tcx> fn(TyCtxt<'tcx>, InstanceKind<'tcx>) -> Body<'tcx>> = OnceLock::new();

/// About how large a unit may be (in MIR statements) before it is cut.
const LARGE: usize = 4_000;

struct Split;

impl rustc_driver::Callbacks for Split {
    fn config(&mut self, config: &mut rustc_interface::Config) {
        if config.opts.incremental.is_some() {
            rdr::watch(config);
            config.override_queries = Some(|sess, providers| {
                if sess.opts.debuginfo == DebugInfo::None && !sess.instrument_coverage() {
                    rdr::provide(providers);
                    let _ = OPTIMIZED.set(providers.queries.optimized_mir);
                    providers.queries.optimized_mir = |tcx, def| {
                        let mut body = OPTIMIZED.get().unwrap()(tcx, def).clone();
                        forget_lines(tcx, &mut body);
                        tcx.arena.alloc(body)
                    };
                    let _ = PROMOTED.set(providers.queries.promoted_mir);
                    providers.queries.promoted_mir = |tcx, def| {
                        let mut bodies = PROMOTED.get().unwrap()(tcx, def).clone();
                        bodies.iter_mut().for_each(|body| forget_lines(tcx, body));
                        tcx.arena.alloc(bodies)
                    };
                    let _ = SHIMS.set(providers.queries.mir_shims);
                    providers.queries.mir_shims = |tcx, of| {
                        let mut body = SHIMS.get().unwrap()(tcx, of);
                        forget_lines(tcx, &mut body);
                        body
                    };
                }
                let _ = THEIRS.set(providers.queries.collect_and_partition_mono_items);
                providers.queries.collect_and_partition_mono_items = partition;
            });
        }
    }
}

/// Takes out of `body` the places in the source that no panic in it can tell.
fn forget_lines<'tcx>(tcx: TyCtxt<'tcx>, body: &mut Body<'tcx>) {
    let env = body.typing_env(tcx);
    let told = body
        .basic_blocks
        .iter()
        .map(|block| match &block.terminator().kind {
            TerminatorKind::Call { func, .. } | TerminatorKind::TailCall { func, .. } => match *func.ty(&body.local_decls, tcx).kind() {
                ty::FnDef(def, args) => tells(tcx, env, def, args),
                _ => false,
            },
            TerminatorKind::Assert { .. } | TerminatorKind::InlineAsm { .. } => true,
            _ => false,
        })
        .collect();
    Forget { tcx, env, told }.visit_body_preserves_cfg(body);
}

/// The place a panic at `span` tells: of the macro call, when it is in one.
/// (In a library, a span in a macro refers to the crate's macro calls by number,
/// which another call anywhere in it changes.)
fn place(span: Span) -> Span {
    span.ctxt().outer_expn().expansion_cause().unwrap_or(span).with_ctxt(SyntaxContext::root()).with_parent(None)
}

/// Whether a call of this may tell where it is.
fn tells<'tcx>(tcx: TyCtxt<'tcx>, env: TypingEnv<'tcx>, def: DefId, args: GenericArgsRef<'tcx>) -> bool {
    match ty::Instance::try_resolve(tcx, env, def, args) {
        Ok(Some(to)) => matches!(to.def, InstanceKind::Intrinsic(_)) || instance_tells(tcx, env, to),
        _ => may_tell(tcx, def),
    }
}

fn instance_tells<'tcx>(tcx: TyCtxt<'tcx>, env: TypingEnv<'tcx>, of: ty::Instance<'tcx>) -> bool {
    of.def.requires_caller_location(tcx)
        && match converts(tcx, of) {
            Some((from, args)) => tells(tcx, env, from, args),
            None => true,
        }
}

/// The `From::from` that a `?` or an `into()` is: those only pass on where they
/// were called.
fn converts<'tcx>(tcx: TyCtxt<'tcx>, of: ty::Instance<'tcx>) -> Option<(DefId, GenericArgsRef<'tcx>)> {
    let within = tcx.trait_impl_of_assoc(of.def_id())?;
    let to = tcx.impl_trait_ref(within).instantiate(tcx, of.args).skip_norm_wip();
    let (is, was) = if is_into(tcx, within) {
        (to.args.type_at(1), to.self_ty())
    } else if tcx.trait_of_assoc(tcx.lang_items().from_residual_fn()?) == Some(to.def_id) {
        // `Result<T, F>` from `Result<Infallible, E>`.
        let error = |ty: ty::Ty<'tcx>| match ty.kind() {
            ty::Adt(adt, args) if tcx.is_diagnostic_item(sym::Result, adt.did()) => Some(args.type_at(1)),
            _ => None,
        };
        (error(to.self_ty())?, error(to.args.type_at(1))?)
    } else {
        return None;
    };
    Some((from(tcx)?, tcx.mk_args(&[is.into(), was.into()])))
}

/// `From::from`.
fn from(tcx: TyCtxt<'_>) -> Option<DefId> {
    tcx.associated_item_def_ids(tcx.get_diagnostic_item(sym::From)?).first().copied()
}

/// std's `Into` for all that has `From`.
fn is_into(tcx: TyCtxt<'_>, within: DefId) -> bool {
    tcx.is_diagnostic_item(sym::Into, tcx.impl_trait_id(within)) && tcx.get_diagnostic_item(sym::Into).is_some_and(|into| into.krate == within.krate)
}

/// Whether a trait's method, for a type not known yet, may tell where it was
/// called: if the trait says so, or any implementation does. (One in a crate
/// that is yet to be compiled isn't seen: should it alone say so, it tells a
/// wrong place when called from generic code of a crate before it.)
fn may_tell(tcx: TyCtxt<'_>, method: DefId) -> bool {
    let tells = |def| tcx.codegen_fn_attrs(def).flags.contains(CodegenFnAttrFlags::TRACK_CALLER);
    let Some(of) = tcx.trait_of_assoc(method) else { return true };
    tells(method)
        || tcx.all_impls(of).any(|within| match tcx.impl_item_implementor_ids(within).get(&method) {
            Some(def) if tells(*def) => !is_into(tcx, within) || from(tcx).is_none_or(|from| may_tell(tcx, from)),
            _ => false,
        })
}

struct Forget<'tcx> {
    tcx: TyCtxt<'tcx>,
    env: TypingEnv<'tcx>,
    /// The blocks whose last step's place matters.
    told: Vec<bool>,
}

impl<'tcx> MutVisitor<'tcx> for Forget<'tcx> {
    fn tcx(&self) -> TyCtxt<'tcx> {
        self.tcx
    }

    fn visit_span(&mut self, span: &mut Span) {
        *span = DUMMY_SP;
    }

    fn visit_terminator(&mut self, terminator: &mut Terminator<'tcx>, at: Location) {
        let span = terminator.source_info.span;
        let call = match &terminator.kind {
            TerminatorKind::Call { fn_span, .. } | TerminatorKind::TailCall { fn_span, .. } => Some(*fn_span),
            _ => None,
        };
        self.super_terminator(terminator, at);
        if self.told[at.block.as_usize()] {
            terminator.source_info.span = place(span);
            if let (Some(call), TerminatorKind::Call { fn_span, .. } | TerminatorKind::TailCall { fn_span, .. }) = (call, &mut terminator.kind) {
                *fn_span = place(call);
            }
        }
    }

    fn visit_source_scope_data(&mut self, scope: &mut SourceScopeData<'tcx>) {
        let inlined = scope.inlined;
        self.super_source_scope_data(scope);
        // A `#[track_caller]` function put into this one tells where it was.
        if let (Some((of, was)), Some((_, span))) = (inlined, &mut scope.inlined)
            && instance_tells(self.tcx, self.env, of)
        {
            *span = place(was);
        }
    }
}

/// The unit a root item goes in.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Place {
    /// The one rustc put it in.
    Theirs(usize),
    /// What was made for something in this module (`made_for`).
    With(DefId),
}

fn partition<'tcx>(tcx: TyCtxt<'tcx>, (): ()) -> MonoItemPartitions<'tcx> {
    let theirs = THEIRS.get().unwrap()(tcx, ());
    let asm = |u: &CodegenUnit<'tcx>| u.items().keys().any(|item| matches!(item, MonoItem::GlobalAsm(_)));
    if theirs.codegen_units.len() < 2 || tcx.sess.instrument_coverage() || theirs.codegen_units.iter().any(asm) {
        return theirs;
    }
    // Where each root item goes. (The others are copies, one in each unit
    // that uses them.)
    let mut places: FxIndexMap<Place, Vec<(MonoItem<'tcx>, MonoItemData)>> = FxIndexMap::default();
    for (i, unit) in theirs.codegen_units.iter().enumerate() {
        for (item, data) in unit.items().iter().filter(|(_, d)| !d.inlined) {
            let place = made_for(tcx, *item).map_or(Place::Theirs(i), |def| Place::With(module(tcx, def)));
            places.entry(place).or_default().push((*item, *data));
        }
    }

    // The units, large ones cut by function.
    let mut names = CodegenUnitNameBuilder::new(tcx);
    let mut units: Vec<(Symbol, Vec<(MonoItem<'tcx>, MonoItemData)>)> = vec![];
    for (place, items) in places {
        let size: usize = items.iter().map(|(_, d)| d.size_estimate).sum();
        // (A power of two, so that a unit growing seldom moves everything.)
        let parts = (size / LARGE).next_power_of_two().min(32) as u64;
        let mut cut: FxIndexMap<u64, Vec<_>> = FxIndexMap::default();
        for (item, data) in items {
            cut.entry(if parts < 2 { 0 } else { function(tcx, item) % parts }).or_default().push((item, data));
        }
        for (part, items) in cut {
            let suffix = format!("{part}-of-{parts}");
            let name = match place {
                Place::Theirs(i) if parts < 2 => theirs.codegen_units[i].name(),
                Place::Theirs(i) => {
                    let whole = theirs.codegen_units[i].name();
                    names.build_cgu_name(LOCAL_CRATE, [whole.as_str()], Some(suffix))
                }
                Place::With(def) => {
                    let path = tcx.def_path(def).to_string_no_crate_verbose().replace("::", "-");
                    names.build_cgu_name(LOCAL_CRATE, [path.as_str(), "made-for"], Some(suffix))
                }
            };
            units.push((name, items));
        }
    }

    // What each unit uses: the copies it needs, and which root items are
    // called from more units than their own.
    let mut home: FxHashMap<MonoItem<'tcx>, usize> = FxHashMap::default();
    for (i, (_, items)) in units.iter().enumerate() {
        home.extend(items.iter().map(|(item, _)| (*item, i)));
    }
    let mut shared: FxIndexSet<MonoItem<'tcx>> = FxIndexSet::default();
    let mut copies: Vec<FxIndexSet<MonoItem<'tcx>>> = vec![];
    for (i, (_, items)) in units.iter().enumerate() {
        let mut inlined = FxIndexSet::default();
        let mut todo: Vec<MonoItem<'tcx>> = items.iter().map(|(item, _)| *item).collect();
        while let Some(item) = todo.pop() {
            for used in uses(tcx, item) {
                if matches!(used.instantiation_mode(tcx), InstantiationMode::LocalCopy) {
                    if inlined.insert(used) {
                        todo.push(used);
                    }
                } else if home.get(&used).is_some_and(|h| *h != i) {
                    shared.insert(used);
                }
            }
        }
        copies.push(inlined);
    }

    let mut ours: Vec<CodegenUnit<'tcx>> = units
        .into_iter()
        .zip(copies)
        .map(|((name, items), copies)| {
            let mut unit = CodegenUnit::new(name);
            for (item, mut data) in items {
                // rustc made it private to its unit: that holds while nothing
                // outside uses it.
                if data.linkage == Linkage::Internal && shared.contains(&item) {
                    data.linkage = Linkage::External;
                    data.visibility = Visibility::Hidden;
                }
                unit.items_mut().insert(item, data);
            }
            for item in copies {
                let size_estimate = item.size_estimate(tcx);
                unit.items_mut().entry(item).or_insert(MonoItemData { inlined: true, linkage: Linkage::Internal, visibility: Visibility::Default, size_estimate });
            }
            unit.compute_size_estimate();
            unit
        })
        .collect();
    ours.sort_by(|a, b| a.name().as_str().cmp(b.name().as_str()));
    ours[0].make_primary();
    MonoItemPartitions { codegen_units: tcx.arena.alloc_from_iter(ours), all_mono_items: theirs.all_mono_items }
}

/// What `item` uses, as rustc's collector finds it.
fn uses<'tcx>(tcx: TyCtxt<'tcx>, item: MonoItem<'tcx>) -> Vec<MonoItem<'tcx>> {
    let mut used = vec![];
    match item {
        MonoItem::Fn(instance) => used.extend(tcx.items_of_instance((instance, CollectionMode::UsedItems)).map_or(&[][..], |u| u.0).iter().map(|u| u.node)),
        // What its first value points to: a `LazyLock`'s function, say.
        MonoItem::Static(def) => {
            if let Ok(first) = tcx.eval_static_initializer(def) {
                pointed_to(tcx, first.inner(), &mut used);
            }
        }
        // (`partition` leaves a crate with any as it is.)
        MonoItem::GlobalAsm(_) => {}
    }
    used
}

fn pointed_to<'tcx>(tcx: TyCtxt<'tcx>, at: &Allocation, used: &mut Vec<MonoItem<'tcx>>) {
    for to in at.provenance().ptrs().values() {
        match tcx.global_alloc(to.alloc_id()) {
            GlobalAlloc::Memory(at) => pointed_to(tcx, at.inner(), used),
            GlobalAlloc::Function { instance } if tcx.should_codegen_locally(instance) => used.push(MonoItem::Fn(instance)),
            GlobalAlloc::VTable(ty, of) => {
                let of = of.principal().map(|of| tcx.instantiate_bound_regions_with_erased(of));
                if let GlobalAlloc::Memory(at) = tcx.global_alloc(tcx.vtable_allocation((ty, of))) {
                    pointed_to(tcx, at.inner(), used);
                }
            }
            GlobalAlloc::Static(def) => used.push(MonoItem::Static(def)),
            GlobalAlloc::Function { .. } | GlobalAlloc::TypeId { .. } => {}
        }
    }
}

/// The closure, function or type of this crate that a generic function, or
/// the glue of a type, was made for: the first closure or function there is,
/// else the first type. None for what isn't generic.
fn made_for<'tcx>(tcx: TyCtxt<'tcx>, item: MonoItem<'tcx>) -> Option<DefId> {
    let MonoItem::Fn(instance) = item else { return None };
    if let InstanceKind::Item(def) = instance.def
        && (!item.is_generic_fn() || tcx.is_closure_like(def))
    {
        // (rustc has every type's own `Drop::drop` in one unit.)
        let of = tcx.trait_impl_of_assoc(def).filter(|of| def.is_local() && tcx.is_lang_item(tcx.impl_trait_id(*of), LangItem::Drop));
        return of.map(|_| def);
    }
    let mut first = None;
    let glue = if let InstanceKind::DropGlue(_, Some(of)) = instance.def { Some(of.into()) } else { None };
    for arg in glue.into_iter().chain(instance.args) {
        for part in arg.walk() {
            let Some(of) = part.as_type() else { continue };
            match *of.kind() {
                ty::Closure(def, _) | ty::Coroutine(def, _) | ty::FnDef(def, _) if def.is_local() => return Some(def),
                ty::Adt(adt, _) if adt.did().is_local() => first = first.or(Some(adt.did())),
                _ => {}
            }
        }
    }
    first
}

/// The module `def` is in, past any function around it.
fn module(tcx: TyCtxt<'_>, def: DefId) -> DefId {
    let (mut at, mut found) = (def, None);
    while !at.is_crate_root() {
        if tcx.def_kind(at) == DefKind::Mod {
            found = found.or(Some(at));
        } else {
            found = None;
        }
        at = tcx.parent(at);
    }
    found.unwrap_or(at)
}

/// Tells the functions of a unit apart, the same in every build: by the
/// outermost function `item` is in or was made for; what was made for a type
/// (all its serde, say) by its own definition too.
fn function<'tcx>(tcx: TyCtxt<'tcx>, item: MonoItem<'tcx>) -> u64 {
    let hash = |def| tcx.def_path_hash(def).local_hash().as_u64();
    let of = made_for(tcx, item);
    let mut def = of.unwrap_or_else(|| item.def_id());
    while tcx.is_closure_like(def) {
        def = tcx.parent(def);
    }
    if of.is_some() && !matches!(tcx.def_kind(def), DefKind::Fn | DefKind::AssocFn) {
        return hash(def) ^ hash(item.def_id()).rotate_left(1);
    }
    hash(def)
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().collect();
    // Cargo gives the compiler's path first.
    if args.get(1).is_some_and(|a| std::path::Path::new(a).file_stem().is_some_and(|s| s == "rustc")) {
        args.remove(1);
    }
    if rdr::skip(&args) {
        return ExitCode::SUCCESS;
    }
    let start = std::time::SystemTime::now();
    rustc_driver::install_ice_hook("https://github.com/thooton/oak_public/issues", |_| ());
    let mut went_well = false;
    let code = rustc_driver::catch_with_exit_code(|| {
        rustc_driver::run_compiler(&args, &mut Split);
        went_well = true;
    });
    if went_well {
        rdr::done(&args, start);
    }
    code
}
