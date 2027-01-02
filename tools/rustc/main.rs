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
//! made for, and a unit that is still large is cut in parts by function. What
//! is compiled, and how, is the same: only which unit it is in differs.
//!
//! `build.sh` beside this builds it against the installed compiler's own
//! library, and prints its path for `RUSTC_WORKSPACE_WRAPPER`.

#![feature(rustc_private)]

extern crate rustc_data_structures;
extern crate rustc_driver;
extern crate rustc_hir;
extern crate rustc_interface;
extern crate rustc_middle;
extern crate rustc_session;
extern crate rustc_span;

use rustc_data_structures::fx::{FxHashMap, FxIndexMap, FxIndexSet};
use rustc_hir::attrs::Linkage;
use rustc_hir::def::DefKind;
use rustc_hir::def_id::{DefId, LOCAL_CRATE};
use rustc_middle::mono::{CodegenUnit, CodegenUnitNameBuilder, CollectionMode, InstantiationMode, MonoItem, MonoItemData, MonoItemPartitions, Visibility};
use rustc_middle::ty::{self, InstanceKind, TyCtxt};
use rustc_span::Symbol;
use std::process::ExitCode;
use std::sync::OnceLock;

type Partition = for<'tcx> fn(TyCtxt<'tcx>, ()) -> MonoItemPartitions<'tcx>;

/// rustc's own partitioning.
static THEIRS: OnceLock<Partition> = OnceLock::new();

/// About how large a unit may be (in MIR statements) before it is cut.
const LARGE: usize = 12_000;

struct Split;

impl rustc_driver::Callbacks for Split {
    fn config(&mut self, config: &mut rustc_interface::Config) {
        if config.opts.incremental.is_some() {
            config.override_queries = Some(|_, providers| {
                let _ = THEIRS.set(providers.queries.collect_and_partition_mono_items);
                providers.queries.collect_and_partition_mono_items = partition;
            });
        }
    }
}

/// A root item's place: the module it goes with, and whether it is there for
/// what it was made for (`made_for`) rather than by its own definition.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Place {
    /// The unit rustc put it in.
    Theirs(usize),
    With(DefId),
}

fn partition<'tcx>(tcx: TyCtxt<'tcx>, (): ()) -> MonoItemPartitions<'tcx> {
    let theirs = THEIRS.get().unwrap()(tcx, ());
    if theirs.codegen_units.len() < 2 || tcx.sess.instrument_coverage() {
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
        let parts = (size / LARGE).next_power_of_two().min(16) as u64;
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

    let moved: FxIndexSet<MonoItem<'tcx>> = {
        let names: FxHashMap<MonoItem<'tcx>, Symbol> = units.iter().flat_map(|(name, items)| items.iter().map(|(item, _)| (*item, *name))).collect();
        theirs.codegen_units.iter().flat_map(|u| u.items().iter().filter(|(_, d)| !d.inlined).map(|(item, _)| (*item, u.name()))).filter(|(item, name)| names[item] != *name).map(|(item, _)| item).collect()
    };
    let mut ours: Vec<CodegenUnit<'tcx>> = units
        .into_iter()
        .zip(copies)
        .map(|((name, items), copies)| {
            let mut unit = CodegenUnit::new(name);
            for (item, mut data) in items {
                // rustc made it private to its unit: that holds while nothing
                // outside uses it. (A static's uses aren't known here, so what
                // moved isn't private.)
                if data.linkage == Linkage::Internal && (moved.contains(&item) || shared.contains(&item)) {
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
    if std::env::var_os("OAK_RUSTC_UNITS").is_some() {
        for u in &ours {
            eprintln!("unit {} {} {}", u.size_estimate(), u.items().len(), u.name());
        }
    }
    MonoItemPartitions { codegen_units: tcx.arena.alloc_from_iter(ours), all_mono_items: theirs.all_mono_items }
}

/// What `item` uses, as the collector found it.
fn uses<'tcx>(tcx: TyCtxt<'tcx>, item: MonoItem<'tcx>) -> impl Iterator<Item = MonoItem<'tcx>> {
    let used = match item {
        MonoItem::Fn(instance) => tcx.items_of_instance((instance, CollectionMode::UsedItems)).map_or(&[][..], |u| u.0),
        _ => &[],
    };
    used.iter().map(|u| u.node)
}

/// The closure, function or type of this crate that a generic function, or
/// the glue of a type, was made for: the first closure or function there is,
/// else the first type. None for what isn't generic.
fn made_for<'tcx>(tcx: TyCtxt<'tcx>, item: MonoItem<'tcx>) -> Option<DefId> {
    let MonoItem::Fn(instance) = item else { return None };
    if let InstanceKind::Item(def) = instance.def
        && (!item.is_generic_fn() || tcx.is_closure_like(def))
    {
        return None;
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
/// outermost function `item` is in or was made for.
fn function<'tcx>(tcx: TyCtxt<'tcx>, item: MonoItem<'tcx>) -> u64 {
    let mut def = made_for(tcx, item).unwrap_or_else(|| item.def_id());
    while tcx.is_closure_like(def) {
        def = tcx.parent(def);
    }
    tcx.def_path_hash(def).local_hash().as_u64()
}

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().collect();
    // Cargo gives the compiler's path first.
    if args.get(1).is_some_and(|a| std::path::Path::new(a).file_stem().is_some_and(|s| s == "rustc")) {
        args.remove(1);
    }
    rustc_driver::install_ice_hook(rustc_driver::DEFAULT_BUG_REPORT_URL, |_| ());
    rustc_driver::catch_with_exit_code(|| rustc_driver::run_compiler(&args, &mut Split))
}
