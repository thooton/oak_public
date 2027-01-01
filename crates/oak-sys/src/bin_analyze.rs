//! `oak-bin` (`oak --bin`): a custom pure-Rust binary analysis & reverse-
//! engineering CLI bundled in Oak's `bin/` directory on `PATH`.
//!
//! Provides zero-dependency static inspection (PE/ELF/Mach-O headers, demangled
//! Rust/C++ symbols, imports/exports, VA-mapped UTF-8 and UTF-16LE strings,
//! focused x86/x64 disassembly via `iced-x86`, and VA-based hexdumps), external
//! RE toolchain discovery (`ghidra`, `radare2`/`rizin`, `objdump`, `ilspycmd`,
//! `jadx`, `gdb`/`lldb`/`cdb`, `frida`, etc.), and a cached Ghidra headless
//! wrapper (`functions`, `decompile`, `xrefs`, `callgraph`).

use iced_x86::{Decoder, DecoderOptions, Formatter, IntelFormatter, Instruction};
use object::{ExportTarget, NameOrOrdinal, Object, ObjectSection, ObjectSymbol};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const USAGE: &str = "\
oak-bin (custom Oak binary analysis CLI)

Usage:
  oak-bin info <file>                              Format, arch, entry point, sections (VA/offset/size), debug/PDB info
  oak-bin symbols <file> [filter] [-n LIMIT]       Demangled symbols (Rust/C++; also from a PDB beside the file) with VAs and sizes (default limit 200)
  oak-bin imports <file> [filter] [-n LIMIT]       Demangled imported functions and libraries
  oak-bin exports <file> [filter] [-n LIMIT]       Demangled exported functions with VAs
  oak-bin strings <file> [filter] [-m MIN] [-n N]  UTF-8 and UTF-16LE strings mapped to section + virtual address
  oak-bin disasm <file> <symbol|0xVA> [-n INSNS]   Focused x86/x64 Intel disassembly with symbol annotations (default 60)
  oak-bin read <file> <0xVA> [LEN]                 Hex + ASCII dump directly from a virtual address (default 256 bytes)
  oak-bin tools                                    Locate installed RE toolchains (ghidra, radare2, rizin, objdump, etc.)
  oak-bin ghidra <cmd> <file> [target]             Cached Ghidra headless queries (caches project by SHA-256):
      functions [filter]                           List analyzed functions with VAs and sizes
      decompile <name|0xVA>                        Decompile a function to C pseudocode
      xrefs <0xVA|string>                          Cross-references to an address or matching string
      callgraph <name|0xVA>                        Callers and callees of a function
";

pub fn main(args: &[String]) -> i32 {
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print!("{USAGE}");
        return 0;
    }
    let res = match args[0].as_str() {
        "info" => cmd_info(&args[1..]),
        "symbols" | "syms" => cmd_symbols(&args[1..]),
        "imports" => cmd_imports(&args[1..]),
        "exports" => cmd_exports(&args[1..]),
        "strings" => cmd_strings(&args[1..]),
        "disasm" | "dis" => cmd_disasm(&args[1..]),
        "read" | "hex" | "hexdump" => cmd_read(&args[1..]),
        "tools" => cmd_tools(),
        "ghidra" => cmd_ghidra(&args[1..]),
        other => Err(format!("Unknown subcommand {other:?}.\n\n{USAGE}")),
    };
    match res {
        Ok(text) => {
            use std::io::Write;
            let _ = std::io::stdout().lock().write_all(text.as_bytes());
            0
        }
        Err(e) => {
            eprintln!("oak-bin: {e}");
            1
        }
    }
}

fn demangle(raw: &str) -> String {
    if let Ok(d) = rustc_demangle::try_demangle(raw) {
        return format!("{d:#}");
    }
    let trimmed = raw.strip_prefix('_').unwrap_or(raw);
    for candidate in [raw, trimmed] {
        if candidate.starts_with("_Z")
            && let Ok(sym) = cpp_demangle::Symbol::new(candidate)
            && let Ok(s) = sym.demangle()
        {
            return s;
        }
    }
    raw.to_string()
}

fn parse_va(s: &str) -> Option<u64> {
    let t = s.trim();
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else if t.chars().all(|c| c.is_ascii_hexdigit()) && t.chars().any(|c| c.is_ascii_alphabetic()) {
        u64::from_str_radix(t, 16).ok()
    } else {
        t.parse::<u64>().ok()
    }
}

fn parse_filter_and_opts(args: &[String], default_limit: usize, default_min: usize) -> Result<(Option<String>, usize, usize), String> {
    let mut filter = None;
    let mut limit = default_limit;
    let mut min_len = default_min;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-n" | "--limit" => {
                i += 1;
                limit = args.get(i).and_then(|v| v.parse().ok()).ok_or("-n takes an integer")?;
            }
            "-m" | "--min" => {
                i += 1;
                min_len = args.get(i).and_then(|v| v.parse().ok()).ok_or("-m takes an integer")?;
            }
            s if s.starts_with('-') => return Err(format!("Unknown flag {s}")),
            s if filter.is_none() => filter = Some(s.to_ascii_lowercase()),
            s => return Err(format!("Unexpected argument {s:?}")),
        }
        i += 1;
    }
    Ok((filter, limit.max(1), min_len.max(2)))
}

fn load_bytes(args: &[String]) -> Result<(PathBuf, Vec<u8>), String> {
    let p = args.first().ok_or("Missing binary file path.")?;
    let path = PathBuf::from(p);
    let data = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((path, data))
}

fn cmd_info(args: &[String]) -> Result<String, String> {
    let (path, data) = load_bytes(args)?;
    let obj = object::File::parse(&*data).map_err(|e| format!("Not a recognized PE/ELF/Mach-O/COFF/WASM binary: {e}"))?;
    let mut out = String::new();
    let _ = writeln!(out, "File:        {}", path.display());
    let _ = writeln!(out, "Size:        {} bytes", data.len());
    let _ = writeln!(out, "Format:      {:?}", obj.format());
    let _ = writeln!(out, "Kind:        {:?}", obj.kind());
    let _ = writeln!(out, "Arch:        {:?} ({}-bit, {:?})", obj.architecture(), if obj.is_64() { 64 } else { 32 }, obj.endianness());
    let _ = writeln!(out, "Entry:       0x{:x}", obj.entry());
    let _ = writeln!(out, "RelBase:     0x{:x}", obj.relative_address_base());
    if let Ok(Some(pdb)) = obj.pdb_info() {
        let _ = writeln!(out, "PDB:         {}", String::from_utf8_lossy(pdb.path()));
    }
    if let Ok(Some(bid)) = obj.build_id() {
        let hex: String = bid.iter().map(|b| format!("{b:02x}")).collect();
        let _ = writeln!(out, "Build-ID:    {hex}");
    }
    let _ = writeln!(out, "\nSections ({}):", obj.sections().count());
    let _ = writeln!(out, "{:<20} {:>18} {:>12} {:>12}  {}", "Name", "VirtualAddr", "Size", "FileOff", "Kind");
    for sec in obj.sections() {
        let name = sec.name().unwrap_or("<invalid>");
        let off = sec.file_range().map(|(o, _)| format!("0x{o:x}")).unwrap_or_else(|| "-".into());
        let _ = writeln!(out, "{:<20} 0x{:016x} 0x{:010x} {:>12}  {:?}", name, sec.address(), sec.size(), off, sec.kind());
    }
    Ok(out)
}

/// A symbol of a binary, from its own tables or its PDB.
struct Sym {
    va: u64,
    size: u64,
    section: String,
    /// As stored (mangled), and as read by people.
    raw: String,
    name: String,
}

/// The symbols of the binary at `path`, by address: those in the file, and
/// those of the PDB beside it, where Windows' linkers put them. The note says
/// why a PDB wasn't read.
fn all_symbols(path: &Path, obj: &object::File<'_>) -> (Vec<Sym>, Option<String>) {
    let mut syms: Vec<Sym> = vec![];
    for sym in obj.symbols().chain(obj.dynamic_symbols()) {
        let Ok(raw) = sym.name() else { continue };
        if raw.is_empty() {
            continue;
        }
        let section = sym.section_index().and_then(|i| obj.section_by_index(i).ok()).and_then(|s| s.name().ok().map(str::to_string));
        syms.push(Sym { va: sym.address(), size: sym.size(), section: section.unwrap_or_else(|| "-".into()), raw: raw.to_string(), name: demangle(raw) });
    }
    let note = match pdb_symbols(path, obj) {
        Ok(more) => {
            syms.extend(more);
            None
        }
        Err(e) => Some(e),
    };
    let sizes = unwind_sizes(obj);
    for sym in syms.iter_mut().filter(|s| s.size == 0) {
        sym.size = sizes.get(&sym.va).copied().unwrap_or(0);
    }
    syms.sort_by(|a, b| a.va.cmp(&b.va).then_with(|| a.name.cmp(&b.name)));
    syms.dedup_by(|a, b| a.va == b.va && a.name == b.name);
    (syms, note)
}

/// The size of each function (by address) of a 64-bit Windows program, from
/// its exception table (`.pdata`), which has all but those that call nothing
/// and keep nothing on the stack. A function the compiler split has only its
/// first part counted, with the parts that follow right on.
fn unwind_sizes(obj: &object::File<'_>) -> HashMap<u64, u64> {
    let mut sizes = HashMap::new();
    if obj.format() != object::BinaryFormat::Pe || obj.architecture() != object::Architecture::X86_64 {
        return sizes;
    }
    let base = obj.relative_address_base();
    let Some(table) = obj.section_by_name(".pdata").and_then(|s| s.data().ok()) else { return sizes };
    let sections: Vec<(u64, &[u8])> = obj.sections().filter_map(|s| Some((s.address(), s.data().ok()?))).collect();
    // UNW_FLAG_CHAININFO, in the first byte of the unwind info: the entry
    // carries on the function of another.
    let chained = |rva: u32| {
        let va = base + rva as u64;
        sections.iter().find_map(|(from, data)| data.get(usize::try_from(va.checked_sub(*from)?).ok()?)).is_some_and(|b| (b >> 3) & 4 != 0)
    };
    let mut last: Option<(u64, u64)> = None;
    for entry in table.chunks_exact(12) {
        let at = |i: usize| u32::from_le_bytes([entry[i], entry[i + 1], entry[i + 2], entry[i + 3]]);
        let (from, to) = (base + at(0) as u64, base + at(4) as u64);
        if at(0) == 0 || to <= from {
            continue;
        }
        let start = match last {
            Some((start, end)) if end == from && chained(at(8)) => start,
            _ => from,
        };
        sizes.insert(start, to - start);
        last = Some((start, to));
    }
    sizes
}

/// The functions and data named in the PDB of `obj`, one name for each
/// address; empty for a binary without one. Only the file's own folder is
/// searched: the path in the binary is whatever its maker wrote there, and
/// opening one on a network share would sign in to it.
fn pdb_symbols(path: &Path, obj: &object::File<'_>) -> Result<Vec<Sym>, String> {
    use pdb2::FallibleIterator;
    let Ok(Some(info)) = obj.pdb_info() else { return Ok(vec![]) };
    let stored = String::from_utf8_lossy(info.path()).into_owned();
    let name = stored.rsplit(['/', '\\']).next().unwrap_or("").to_string();
    let candidates = [path.with_file_name(&name), path.with_extension("pdb")];
    let Some(file) = candidates.iter().find(|p| p.is_file()) else {
        return Err(format!("its PDB, {name}, isn't beside it"));
    };
    let read = || -> pdb2::Result<Option<Vec<Sym>>> {
        let mut pdb = pdb2::PDB::open(std::fs::File::open(file)?)?;
        if pdb.pdb_information()?.guid.to_bytes_le() != info.guid() {
            return Ok(None);
        }
        let map = pdb.address_map()?;
        // By address: the size, the readable name of a function or variable
        // and the linker's (mangled) one.
        let mut found: std::collections::BTreeMap<u32, (u64, Option<String>, Option<String>)> = Default::default();
        let mut add = |symbol: pdb2::Symbol<'_>| {
            // (A kind of symbol the parser doesn't know isn't worth failing for.)
            let (offset, size, name, public) = match symbol.parse() {
                Ok(pdb2::SymbolData::Procedure(p)) => (p.offset, p.len as u64, p.name, false),
                Ok(pdb2::SymbolData::Data(d)) => (d.offset, 0, d.name, false),
                Ok(pdb2::SymbolData::Public(p)) => (p.offset, 0, p.name, true),
                _ => return,
            };
            let Some(rva) = offset.to_rva(&map) else { return };
            let entry = found.entry(rva.0).or_default();
            entry.0 = entry.0.max(size);
            let slot = if public { &mut entry.2 } else { &mut entry.1 };
            slot.get_or_insert_with(|| name.to_string().into_owned());
        };
        let globals = pdb.global_symbols()?;
        let mut symbols = globals.iter();
        while let Some(s) = symbols.next()? {
            add(s);
        }
        let dbi = pdb.debug_information()?;
        let mut modules = dbi.modules()?;
        while let Some(module) = modules.next()? {
            let Some(module) = pdb.module_info(&module)? else { continue };
            let mut symbols = module.symbols()?;
            while let Some(s) = symbols.next()? {
                add(s);
            }
        }
        let sections: Vec<(u64, u64, String)> = obj.sections().map(|s| (s.address(), s.address() + s.size(), s.name().unwrap_or("?").to_string())).collect();
        let syms = found.into_iter().map(|(rva, (size, plain, public))| {
            let va = obj.relative_address_base() + rva as u64;
            let section = sections.iter().find(|(from, to, _)| (*from..*to).contains(&va)).map_or("-", |s| &s.2).to_string();
            // The linker's name has the whole path, when it can be read.
            let read = public.as_deref().map(demangle).filter(|d| Some(d) != public.as_ref());
            let raw = public.or_else(|| plain.clone()).unwrap_or_default();
            let name = read.or(plain).unwrap_or_else(|| raw.clone());
            Sym { va, size, section, raw, name }
        });
        Ok(Some(syms.collect()))
    };
    match read() {
        Ok(Some(syms)) => Ok(syms),
        Ok(None) => Err(format!("{} is of another build of it", file.display())),
        Err(e) => Err(format!("{} couldn't be read: {e}", file.display())),
    }
}

fn cmd_symbols(args: &[String]) -> Result<String, String> {
    let (path, data) = load_bytes(args)?;
    let (filter, limit, _) = parse_filter_and_opts(&args[1..], 200, 4)?;
    let obj = object::File::parse(&*data).map_err(|e| format!("Couldn't parse binary: {e}"))?;
    let (mut syms, note) = all_symbols(&path, &obj);
    if let Some(f) = &filter {
        syms.retain(|s| s.name.to_ascii_lowercase().contains(f) || s.raw.to_ascii_lowercase().contains(f));
    }
    let total = syms.len();
    let mut out = format!("{total} matching symbol{} (showing up to {limit}):\n", crate::plural(total));
    for Sym { va, size, section, name, .. } in syms.into_iter().take(limit) {
        let _ = writeln!(out, "0x{va:016x}  size={size:<8} {section:<16} {name}");
    }
    if total > limit {
        let _ = writeln!(out, "\n[... {} more; pass a filter or -n {total}]", total - limit);
    }
    if let Some(note) = note {
        let _ = writeln!(out, "\n[Without debug symbols: {note}]");
    }
    Ok(out)
}

fn export_addr(exp: &object::Export<'_>) -> u64 {
    match exp.target() {
        ExportTarget::Address { address } => address,
        ExportTarget::TlvDescriptor { address } => address,
        ExportTarget::Absolute { value } => value,
        _ => 0,
    }
}

fn format_name_or_ordinal(n: NameOrOrdinal<&[u8]>) -> String {
    match n {
        NameOrOrdinal::Name(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        NameOrOrdinal::Ordinal(ord) => format!("#{ord}"),
    }
}

fn cmd_imports(args: &[String]) -> Result<String, String> {
    let (_, data) = load_bytes(args)?;
    let (filter, limit, _) = parse_filter_and_opts(&args[1..], 200, 4)?;
    let obj = object::File::parse(&*data).map_err(|e| format!("Couldn't parse binary: {e}"))?;
    let imports = obj.imports().map_err(|e| format!("Couldn't read imports: {e}"))?;
    let mut rows: Vec<(String, String)> = vec![];
    for imp in imports.into_iter().flatten() {
        let lib = String::from_utf8_lossy(imp.library()).into_owned();
        let raw = format_name_or_ordinal(imp.name());
        let dem = demangle(&raw);
        if let Some(f) = &filter
            && !dem.to_ascii_lowercase().contains(f)
            && !lib.to_ascii_lowercase().contains(f)
        {
            continue;
        }
        rows.push((lib, dem));
    }
    let total = rows.len();
    let mut out = format!("{total} matching import{} (showing up to {limit}):\n", crate::plural(total));
    for (lib, name) in rows.into_iter().take(limit) {
        let _ = writeln!(out, "{:<28} {name}", lib);
    }
    if total > limit {
        let _ = writeln!(out, "\n[... {} more; pass a filter or -n {total}]", total - limit);
    }
    Ok(out)
}

fn cmd_exports(args: &[String]) -> Result<String, String> {
    let (_, data) = load_bytes(args)?;
    let (filter, limit, _) = parse_filter_and_opts(&args[1..], 200, 4)?;
    let obj = object::File::parse(&*data).map_err(|e| format!("Couldn't parse binary: {e}"))?;
    let exports = obj.exports().map_err(|e| format!("Couldn't read exports: {e}"))?;
    let mut rows: Vec<(u64, String)> = vec![];
    for exp in exports.into_iter().flatten() {
        let raw = format_name_or_ordinal(exp.name());
        let dem = demangle(&raw);
        if let Some(f) = &filter
            && !dem.to_ascii_lowercase().contains(f)
        {
            continue;
        }
        rows.push((export_addr(&exp), dem));
    }
    rows.sort_by_key(|(va, _)| *va);
    let total = rows.len();
    let mut out = format!("{total} matching export{} (showing up to {limit}):\n", crate::plural(total));
    for (va, name) in rows.into_iter().take(limit) {
        let _ = writeln!(out, "0x{va:016x}  {name}");
    }
    if total > limit {
        let _ = writeln!(out, "\n[... {} more; pass a filter or -n {total}]", total - limit);
    }
    Ok(out)
}

fn is_printable(b: u8) -> bool {
    (0x20..=0x7e).contains(&b) || b == b'\t'
}

fn cmd_strings(args: &[String]) -> Result<String, String> {
    let (_, data) = load_bytes(args)?;
    let (filter, limit, min_len) = parse_filter_and_opts(&args[1..], 200, 5)?;
    let obj = object::File::parse(&*data).map_err(|e| format!("Couldn't parse binary: {e}"))?;
    let mut hits: Vec<(u64, String, &'static str, String)> = vec![];

    for sec in obj.sections() {
        let Ok(bytes) = sec.data() else { continue };
        let base_va = sec.address();
        let sec_name = sec.name().unwrap_or("?").to_string();

        // ASCII / UTF-8 printable runs
        let mut i = 0;
        while i < bytes.len() {
            if is_printable(bytes[i]) {
                let start = i;
                while i < bytes.len() && is_printable(bytes[i]) {
                    i += 1;
                }
                if i - start >= min_len {
                    let s = String::from_utf8_lossy(&bytes[start..i]).into_owned();
                    if filter.as_ref().is_none_or(|f| s.to_ascii_lowercase().contains(f)) {
                        hits.push((base_va + start as u64, sec_name.clone(), "u8", s));
                    }
                }
            } else {
                i += 1;
            }
        }

        // UTF-16LE printable ASCII runs (common in Windows PE binaries)
        let mut j = 0;
        while j + 1 < bytes.len() {
            if is_printable(bytes[j]) && bytes[j + 1] == 0 {
                let start = j;
                let mut s = String::new();
                while j + 1 < bytes.len() && is_printable(bytes[j]) && bytes[j + 1] == 0 {
                    s.push(bytes[j] as char);
                    j += 2;
                }
                if s.len() >= min_len && filter.as_ref().is_none_or(|f| s.to_ascii_lowercase().contains(f)) {
                    hits.push((base_va + start as u64, sec_name.clone(), "u16", s));
                }
            } else {
                j += 1;
            }
        }
    }

    let total = hits.len();
    let mut out = format!("{total} string{} (min={min_len}, showing up to {limit}):\n", crate::plural(total));
    for (va, sec, enc, s) in hits.into_iter().take(limit) {
        let shown = if s.len() > 200 { format!("{}…", &s[..200]) } else { s };
        let _ = writeln!(out, "0x{va:016x}  {:<12} [{enc}] {shown:?}", sec);
    }
    if total > limit {
        let _ = writeln!(out, "\n[... {} more; pass a filter or -n {total}]", total - limit);
    }
    Ok(out)
}

fn build_sym_map(syms: &[Sym], obj: &object::File<'_>) -> HashMap<u64, String> {
    let mut map = HashMap::new();
    for sym in syms.iter().filter(|s| s.va != 0) {
        map.entry(sym.va).or_insert_with(|| sym.name.clone());
    }
    if let Ok(exps) = obj.exports() {
        for exp in exps.into_iter().flatten() {
            let va = export_addr(&exp);
            if va != 0 {
                map.entry(va).or_insert_with(|| demangle(&format_name_or_ordinal(exp.name())));
            }
        }
    }
    map
}

fn resolve_target_va(syms: &[Sym], obj: &object::File<'_>, target: &str) -> Result<(u64, Option<String>), String> {
    if let Some(va) = parse_va(target) {
        return Ok((va, None));
    }
    let want = target.to_ascii_lowercase();
    let mut partial = None;
    for sym in syms.iter().filter(|s| s.va != 0) {
        if sym.raw == target || sym.name == target {
            return Ok((sym.va, Some(sym.name.clone())));
        }
        if partial.is_none() && (sym.name.to_ascii_lowercase().contains(&want) || sym.raw.to_ascii_lowercase().contains(&want)) {
            partial = Some((sym.va, Some(sym.name.clone())));
        }
    }
    if let Ok(exps) = obj.exports() {
        for exp in exps.into_iter().flatten() {
            let raw = format_name_or_ordinal(exp.name());
            let dem = demangle(&raw);
            let va = export_addr(&exp);
            if va == 0 {
                continue;
            }
            if raw == target || dem == target {
                return Ok((va, Some(dem)));
            }
            if partial.is_none() && dem.to_ascii_lowercase().contains(&want) {
                partial = Some((va, Some(dem)));
            }
        }
    }
    partial.ok_or_else(|| format!("Couldn't resolve symbol or VA {target:?}."))
}

fn slice_at_va<'a>(obj: &'a object::File<'a>, va: u64) -> Result<(&'a str, &'a [u8]), String> {
    for sec in obj.sections() {
        let start = sec.address();
        let end = start.saturating_add(sec.size());
        if va >= start && va < end {
            let bytes = sec.data().map_err(|e| format!("Couldn't read section data: {e}"))?;
            let off = (va - start) as usize;
            if off < bytes.len() {
                return Ok((sec.name().unwrap_or("?"), &bytes[off..]));
            }
        }
    }
    Err(format!("Virtual address 0x{va:x} is not mapped in any section with file data."))
}

fn cmd_disasm(args: &[String]) -> Result<String, String> {
    let (path, data) = load_bytes(args)?;
    let target = args.get(1).ok_or("Usage: oak-bin disasm <file> <symbol|0xVA> [-n INSNS]")?;
    let (_, max_insns, _) = parse_filter_and_opts(&args[2..], 60, 4)?;
    let obj = object::File::parse(&*data).map_err(|e| format!("Couldn't parse binary: {e}"))?;
    let bitness = match obj.architecture() {
        object::Architecture::X86_64 => 64,
        object::Architecture::I386 => 32,
        other => {
            return Err(format!(
                "Built-in disasm supports x86/x64 (this binary is {:?}). Run `oak-bin tools` to find llvm-objdump/objdump/ghidra/radare2.",
                other
            ));
        }
    };
    let (syms, note) = all_symbols(&path, &obj);
    let (va, label) = resolve_target_va(&syms, &obj, target).map_err(|e| note.map_or(e.clone(), |n| format!("{e} (Without debug symbols: {n}.)")))?;
    let (sec_name, code) = slice_at_va(&obj, va)?;
    let sym_map = build_sym_map(&syms, &obj);
    let mut decoder = Decoder::with_ip(bitness, code, va, DecoderOptions::NONE);
    let mut fmt = IntelFormatter::new();
    let mut out = String::new();
    if let Some(name) = label {
        let _ = writeln!(out, "; {name} @ 0x{va:x} ({sec_name}, x{bitness})");
    } else {
        let _ = writeln!(out, "; 0x{va:x} ({sec_name}, x{bitness})");
    }
    let mut insn = Instruction::default();
    let mut txt = String::new();
    let mut count = 0usize;
    while decoder.can_decode() && count < max_insns {
        decoder.decode_out(&mut insn);
        let ip = insn.ip();
        let off = (ip - va) as usize;
        let len = insn.len();
        let raw_bytes: String = code.get(off..off + len).unwrap_or(&[]).iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
        txt.clear();
        fmt.format(&insn, &mut txt);
        let mut note = String::new();
        let target_ip = insn.near_branch_target();
        if target_ip != 0
            && let Some(sym) = sym_map.get(&target_ip)
        {
            note = format!("  ; {sym}");
        } else if insn.is_ip_rel_memory_operand() {
            let mem = insn.ip_rel_memory_address();
            if let Some(sym) = sym_map.get(&mem) {
                note = format!("  ; {sym}");
            } else {
                note = format!("  ; 0x{mem:x}");
            }
        }
        let _ = writeln!(out, "0x{ip:016x}  {:<24} {txt}{note}", raw_bytes);
        count += 1;
    }
    Ok(out)
}

fn cmd_read(args: &[String]) -> Result<String, String> {
    let (_, data) = load_bytes(args)?;
    let va_str = args.get(1).ok_or("Usage: oak-bin read <file> <0xVA> [LEN]")?;
    let va = parse_va(va_str).ok_or_else(|| format!("Invalid virtual address {va_str:?}"))?;
    let len = args.get(2).and_then(|s| s.parse::<usize>().ok()).unwrap_or(256).clamp(1, 16_384);
    let obj = object::File::parse(&*data).map_err(|e| format!("Couldn't parse binary: {e}"))?;
    let (sec_name, slice) = slice_at_va(&obj, va)?;
    let bytes = &slice[..slice.len().min(len)];
    let mut out = format!("; 0x{va:x} ({sec_name}, {} bytes)\n", bytes.len());
    for (row, chunk) in bytes.chunks(16).enumerate() {
        let addr = va + (row * 16) as u64;
        let hex: String = chunk.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" ");
        let ascii: String = chunk.iter().map(|&b| if (0x20..=0x7e).contains(&b) { b as char } else { '.' }).collect();
        let _ = writeln!(out, "0x{addr:016x}  {:<47}  |{ascii}|", hex);
    }
    Ok(out)
}

fn find_on_path(names: &[&str]) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH").unwrap_or_default();
    let dirs: Vec<PathBuf> = std::env::split_paths(&path_var).collect();
    for name in names {
        for d in &dirs {
            let cand = d.join(name);
            if cand.is_file() {
                return Some(cand);
            }
            #[cfg(windows)]
            {
                let exe = d.join(format!("{name}.exe"));
                if exe.is_file() {
                    return Some(exe);
                }
                let bat = d.join(format!("{name}.bat"));
                if bat.is_file() {
                    return Some(bat);
                }
            }
        }
    }
    None
}

fn find_ghidra_headless() -> Option<PathBuf> {
    let script = if cfg!(windows) { "analyzeHeadless.bat" } else { "analyzeHeadless" };
    for env_key in ["GHIDRA_INSTALL_DIR", "GHIDRA_HOME"] {
        if let Some(root) = std::env::var_os(env_key).map(PathBuf::from) {
            let p = root.join("support").join(script);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    if let Some(p) = find_on_path(&["analyzeHeadless"]) {
        return Some(p);
    }
    let mut roots: Vec<PathBuf> = vec![];
    #[cfg(windows)]
    {
        for base in ["C:\\Tools", "C:\\ghidra", "C:\\Program Files", "C:\\Program Files (x86)"] {
            roots.push(PathBuf::from(base));
        }
        if let Some(home) = dirs::home_dir() {
            roots.push(home.clone());
            roots.push(home.join("Downloads"));
            roots.push(home.join("Tools"));
            roots.push(home.join("scoop").join("apps").join("ghidra").join("current"));
        }
    }
    #[cfg(not(windows))]
    {
        roots.extend(["/opt", "/usr/share", "/usr/local/share"].into_iter().map(PathBuf::from));
        if let Some(home) = dirs::home_dir() {
            roots.push(home.clone());
            roots.push(home.join("Tools"));
            roots.push(home.join("ghidra"));
        }
    }
    for root in roots {
        let direct = root.join("support").join(script);
        if direct.is_file() {
            return Some(direct);
        }
        if let Ok(entries) = std::fs::read_dir(&root) {
            let mut dirs_found: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir() && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_ascii_lowercase().starts_with("ghidra")))
                .collect();
            dirs_found.sort();
            dirs_found.reverse();
            for d in dirs_found {
                let p = d.join("support").join(script);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

fn cmd_tools() -> Result<String, String> {
    let mut out = String::from("Installed reverse-engineering & binary analysis toolchains:\n\n");
    match find_ghidra_headless() {
        Some(p) => {
            let _ = writeln!(out, "  ghidra          {}", p.display());
        }
        None => {
            let _ = writeln!(out, "  ghidra          (not found; set GHIDRA_INSTALL_DIR if installed)");
        }
    }
    let checks: &[(&str, &[&str])] = &[
        ("radare2", &["r2", "radare2"]),
        ("rabin2", &["rabin2"]),
        ("rizin", &["rizin"]),
        ("rz-bin", &["rz-bin"]),
        ("llvm-objdump", &["llvm-objdump"]),
        ("objdump", &["objdump"]),
        ("readelf", &["readelf"]),
        ("nm", &["llvm-nm", "nm"]),
        ("strings", &["strings"]),
        ("ilspycmd (.NET)", &["ilspycmd"]),
        ("jadx (APK/JAR)", &["jadx"]),
        ("wasm-tools", &["wasm-tools"]),
        ("diec", &["diec"]),
        ("capa", &["capa"]),
        ("gdb", &["gdb"]),
        ("lldb", &["lldb"]),
        ("cdb (WinDbg)", &["cdb"]),
        ("frida", &["frida"]),
    ];
    for (label, names) in checks {
        if let Some(p) = find_on_path(names) {
            let _ = writeln!(out, "  {:<16}{}", label, p.display());
        }
    }
    Ok(out)
}

/// The most the analyses of earlier binaries may take up. Each is about ten
/// times its binary, and every build of one is another.
const GHIDRA_CACHE_MAX: u64 = 2 << 30;
const LAST_USED: &str = "last-used";

/// Deletes the analyses used longest ago until the others fit, but not
/// `current`, nor one that may be in use.
fn prune_ghidra_cache(current: &Path) {
    let Some(entries) = current.parent().and_then(|dir| std::fs::read_dir(dir).ok()) else { return };
    let mut kept = vec![];
    for dir in entries.flatten().map(|e| e.path()).filter(|p| p.is_dir() && p != current) {
        let size = folder_size(&dir);
        let used = std::fs::metadata(dir.join(LAST_USED)).or_else(|_| std::fs::metadata(&dir)).and_then(|m| m.modified()).ok();
        let age = used.and_then(|t| t.elapsed().ok()).unwrap_or_default();
        kept.push((age, size, dir));
    }
    kept.sort();
    let mut total = 0;
    for (age, size, dir) in kept {
        total += size;
        if total > GHIDRA_CACHE_MAX && age > std::time::Duration::from_secs(3600) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

fn folder_size(dir: &Path) -> u64 {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    entries.filter_map(|e| Some((e.metadata().ok()?, e.path()))).map(|(m, path)| if m.is_dir() { folder_size(&path) } else { m.len() }).sum()
}

fn cmd_ghidra(args: &[String]) -> Result<String, String> {
    let sub = args.first().map(String::as_str).ok_or("Usage: oak-bin ghidra <functions|decompile|xrefs|callgraph> <file> [target]")?;
    if !matches!(sub, "functions" | "decompile" | "xrefs" | "callgraph") {
        return Err(format!("Unknown ghidra subcommand {sub:?}: use functions, decompile, xrefs or callgraph."));
    }
    let file = args.get(1).ok_or("Missing binary file path.")?;
    let bin_path = std::fs::canonicalize(file).map_err(|e| format!("{file}: {e}"))?;
    let target = args.get(2).map(String::as_str).unwrap_or("");
    if matches!(sub, "decompile" | "xrefs" | "callgraph") && target.is_empty() {
        return Err(format!("oak-bin ghidra {sub} requires a target name, address (0x...), or string."));
    }
    let headless = find_ghidra_headless().ok_or("Ghidra's analyzeHeadless wasn't found. Install Ghidra or set GHIDRA_INSTALL_DIR.")?;

    let bytes = std::fs::read(&bin_path).map_err(|e| format!("{}: {e}", bin_path.display()))?;
    let digest: String = Sha256::digest(&bytes).iter().take(8).map(|b| format!("{b:02x}")).collect();
    let cache_dir = crate::paths::dir().join("ghidra-cache").join(&digest);
    std::fs::create_dir_all(&cache_dir).map_err(|e| format!("Couldn't create Ghidra cache dir: {e}"))?;
    // (Its age is its last use, for `prune_ghidra_cache`.)
    let _ = std::fs::write(cache_dir.join(LAST_USED), b"");
    prune_ghidra_cache(&cache_dir);
    let proj_name = "oak_proj";
    let gpr = cache_dir.join(format!("{proj_name}.gpr"));
    let prog_name = bin_path.file_name().and_then(|n| n.to_str()).unwrap_or("target.bin");

    let script_dir = crate::temp_dir().join(format!("oak-ghidra-script-{}-{}", std::process::id(), crate::paths::now_ms()));
    std::fs::create_dir_all(&script_dir).map_err(|e| e.to_string())?;
    let out_file = script_dir.join("out.txt");
    let script_file = script_dir.join("OakQuery.java");
    std::fs::write(&script_file, GHIDRA_JAVA).map_err(|e| e.to_string())?;

    let mut cmd = if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/c", &headless.to_string_lossy()]);
        c
    } else {
        Command::new(&headless)
    };
    cmd.arg(&cache_dir).arg(proj_name);
    if gpr.is_file() {
        cmd.args(["-process", prog_name, "-noanalysis"]);
    } else {
        cmd.arg("-import").arg(&bin_path);
    }
    cmd.arg("-scriptPath")
        .arg(&script_dir)
        .arg("-postScript")
        .arg("OakQuery.java")
        .arg(sub)
        .arg(&out_file)
        // (Last: Ghidra's launcher drops an empty one.)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }

    let output = cmd.output().map_err(|e| format!("Failed to run Ghidra analyzeHeadless: {e}"))?;
    let result_text = std::fs::read_to_string(&out_file).ok();
    let _ = std::fs::remove_dir_all(&script_dir);

    if let Some(text) = result_text
        && !text.trim().is_empty()
    {
        return Ok(text);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let tail: String = stderr.lines().chain(stdout.lines()).rev().take(20).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
    Err(format!("Ghidra exited ({}) without writing output:\n{tail}", output.status))
}

const GHIDRA_JAVA: &str = r#"
import ghidra.app.decompiler.*;
import ghidra.app.script.GhidraScript;
import ghidra.program.model.address.*;
import ghidra.program.model.listing.*;
import ghidra.program.model.symbol.*;
import ghidra.program.model.data.*;
import java.io.*;
import java.util.*;

public class OakQuery extends GhidraScript {
    private Function findFunc(String q) {
        FunctionManager fm = currentProgram.getFunctionManager();
        String norm = q.trim();
        if (norm.startsWith("0x") || norm.startsWith("0X")) {
            try {
                Address a = toAddr(Long.parseUnsignedLong(norm.substring(2), 16));
                Function f = fm.getFunctionContaining(a);
                if (f != null) return f;
            } catch (Exception ignored) {}
        }
        Function partial = null;
        String low = norm.toLowerCase();
        for (Function f : fm.getFunctions(true)) {
            if (f.getName().equals(norm) || f.getName(true).equals(norm)) return f;
            if (partial == null && f.getName(true).toLowerCase().contains(low)) partial = f;
        }
        return partial;
    }

    @Override
    public void run() throws Exception {
        String[] a = getScriptArgs();
        String cmd = a.length > 0 ? a[0] : "functions";
        String outPath = a.length > 1 ? a[1] : "";
        String target = a.length > 2 ? a[2] : "";
        StringBuilder sb = new StringBuilder();
        FunctionManager fm = currentProgram.getFunctionManager();

        if (cmd.equals("functions")) {
            String low = target.toLowerCase();
            int shown = 0, total = 0;
            for (Function f : fm.getFunctions(true)) {
                if (!low.isEmpty() && !f.getName(true).toLowerCase().contains(low)) continue;
                total++;
                if (shown < 300) {
                    sb.append(String.format("0x%s  size=%-8d %s\n", f.getEntryPoint().toString(), f.getBody().getNumAddresses(), f.getName(true)));
                    shown++;
                }
            }
            sb.insert(0, total + " function(s) (showing " + shown + "):\n");
        } else if (cmd.equals("decompile")) {
            Function f = findFunc(target);
            if (f == null) {
                sb.append("Function not found: ").append(target).append("\n");
            } else {
                DecompInterface ifc = new DecompInterface();
                ifc.openProgram(currentProgram);
                DecompileResults res = ifc.decompileFunction(f, 60, monitor);
                sb.append("// ").append(f.getName(true)).append(" @ 0x").append(f.getEntryPoint()).append("\n");
                if (res.decompileCompleted() && res.getDecompiledFunction() != null) {
                    sb.append(res.getDecompiledFunction().getC());
                } else {
                    sb.append("Decompilation failed: ").append(res.getErrorMessage()).append("\n");
                }
                ifc.dispose();
            }
        } else if (cmd.equals("callgraph")) {
            Function f = findFunc(target);
            if (f == null) {
                sb.append("Function not found: ").append(target).append("\n");
            } else {
                sb.append("Function: ").append(f.getName(true)).append(" @ 0x").append(f.getEntryPoint()).append("\n\nCallers:\n");
                for (Function c : f.getCallingFunctions(monitor)) {
                    sb.append("  0x").append(c.getEntryPoint()).append("  ").append(c.getName(true)).append("\n");
                }
                sb.append("\nCallees:\n");
                for (Function c : f.getCalledFunctions(monitor)) {
                    sb.append("  0x").append(c.getEntryPoint()).append("  ").append(c.getName(true)).append("\n");
                }
            }
        } else if (cmd.equals("xrefs")) {
            ReferenceManager rm = currentProgram.getReferenceManager();
            List<Address> targets = new ArrayList<>();
            if (target.startsWith("0x") || target.startsWith("0X")) {
                targets.add(toAddr(Long.parseUnsignedLong(target.substring(2), 16)));
            } else {
                String low = target.toLowerCase();
                for (Data d : currentProgram.getListing().getDefinedData(true)) {
                    Object val = d.getValue();
                    if (val instanceof String && ((String) val).toLowerCase().contains(low)) {
                        targets.add(d.getAddress());
                        if (targets.size() >= 25) break;
                    }
                }
                Function f = findFunc(target);
                if (f != null) targets.add(f.getEntryPoint());
            }
            if (targets.isEmpty()) {
                sb.append("No address, function, or defined string matching: ").append(target).append("\n");
            } else {
                for (Address addr : targets) {
                    sb.append("Target 0x").append(addr).append(":\n");
                    ReferenceIterator it = rm.getReferencesTo(addr);
                    int n = 0;
                    while (it.hasNext() && n < 100) {
                        Reference r = it.next();
                        Function fn = fm.getFunctionContaining(r.getFromAddress());
                        String fnName = fn != null ? fn.getName(true) : "<no-func>";
                        sb.append("  from 0x").append(r.getFromAddress()).append("  (").append(fnName).append(")  ").append(r.getReferenceType()).append("\n");
                        n++;
                    }
                    if (n == 0) sb.append("  (no xrefs)\n");
                }
            }
        }

        try (FileWriter fw = new FileWriter(outPath)) {
            fw.write(sb.toString());
        }
    }
}
"#;
