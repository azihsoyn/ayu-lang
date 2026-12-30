//! `ayu run --counts` (SPEC §12.7, "What a run allocates"): how many objects
//! each line allocates, of how many bytes, and how many references it adds.
//!
//! The module is rewritten, not compiled another way: it has the marks of
//! [`crate::lines`], and each reference added is a call of `ayu.dup`
//! ([`crate::codegen::Options::counted`]). Before each call, a function of
//! Ayu leaves the number of its line in a global, and the helpers that
//! allocate and add references tell the host that number as they start.
//! A second global has the last line of the program's own on the way there,
//! so that what `map` allocates is counted for the line that calls `map`. A
//! function of the standard library keeps what it was entered with and
//! leaves that again before each call: a closure it ran may have changed it.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use wasm_encoder::reencode::{Error, Reencode, utils};
use wasm_encoder::{BlockType, EntityType, Function, GlobalType, SectionId, ValType};
use wasmparser::{Operator, Parser, Payload};

use crate::hot_lines::Sources;
use crate::lines::{Line, Lines};

/// The import of a module that counts: `add(own, line, what, amount)`.
pub const MODULE: &str = "ayu:counts";
const ALLOCATED: i32 = 0;
const REFERENCE: i32 = 1;
/// Memory not used again where the compiler had planned to: `amount` says
/// why (see [`crate::codegen::Missed`]).
const MISSED: i32 = 2;
/// The same where the old value was shared: `amount` is the object.
const SHARED: i32 = 3;
/// Before a reference is added to a value read out of an object: `amount`
/// is the object, with bit 32 if it is shared and bit 33 if it is the first
/// on the way to the value (`through` in [`crate::codegen`]).
const THROUGH: i32 = 4;

/// For each number of a line, twice (as the program's line on the way, and
/// as the line itself): objects, bytes, references, and the times memory
/// was not used again because the old value was shared, or given away.
static COUNTS: OnceLock<Box<[[AtomicU64; 5]]>> = OnceLock::new();

/// For each object, the number of the line that last added a reference to
/// it; and how often memory was not used again at a line because the old
/// value was shared, for each line that last added a reference to that
/// value (`None` if no line did). An object that is shared had a reference
/// added since it was allocated, so what an object freed since left at its
/// address is never read.
#[derive(Default)]
struct Shared {
    last: HashMap<u32, u32>,
    kept: HashMap<(u32, Option<u32>), u64>,
}

static SHARED_BY: Mutex<Option<Shared>> = Mutex::new(None);

thread_local! {
    /// After [`THROUGH`] with a shared object: the line it was told at, and
    /// the line that shared the object, which the reference added next at
    /// that line is of. So where a function reads the parts of a shared
    /// value, and their parts, each part's line is the one that shared the
    /// value at the top, not the function's own.
    static CAUSE: std::cell::Cell<Option<(u32, u32)>> = const { std::cell::Cell::new(None) };
}

/// What the import does. One run is counted in a process.
pub fn add(own: i32, line: i32, what: i32, amount: i64) {
    let Some(counts) = COUNTS.get() else { return };
    if what == THROUGH {
        // Of the objects on the way to a value, the first that is shared.
        if amount >> 33 & 1 == 1 {
            CAUSE.set(None);
        }
        if amount >> 32 & 1 == 1 && CAUSE.get().is_none() {
            let shared = SHARED_BY.lock().unwrap_or_else(|e| e.into_inner());
            let by = shared.as_ref().and_then(|s| s.last.get(&(amount as u32)));
            CAUSE.set(by.map(|by| (line as u32, *by)));
        }
        return;
    }
    let cause = CAUSE.take().filter(|(at, _)| *at == line as u32);
    if what == REFERENCE || what == SHARED {
        let mut shared = SHARED_BY.lock().unwrap_or_else(|e| e.into_inner());
        let shared = shared.get_or_insert_with(Shared::default);
        if what == REFERENCE {
            let by = cause.map_or(line as u32, |(_, by)| by);
            shared.last.insert(amount as u32, by);
        } else {
            let by = shared.last.get(&(amount as u32)).copied();
            *shared.kept.entry((line as u32, by)).or_default() += 1;
        }
    }
    for at in [own as usize * 2, line as usize * 2 + 1] {
        let Some(c) = counts.get(at) else { continue };
        match what {
            ALLOCATED => {
                c[0].fetch_add(1, Ordering::Relaxed);
                c[1].fetch_add(amount as u64, Ordering::Relaxed);
            }
            SHARED => {
                c[3].fetch_add(1, Ordering::Relaxed);
            }
            MISSED => {
                c[4].fetch_add(1, Ordering::Relaxed);
            }
            _ => {
                c[2].fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// What [`counting`] has to know of a module before it rewrites it.
#[derive(Default)]
struct Module {
    /// How many parameters each type of a function has; 0 for other types.
    params: Vec<u32>,
    /// Whether it has an import section, and how many functions it imports.
    imports: bool,
    imported: u32,
    globals: u32,
    /// The type of each function defined here.
    functions: Vec<u32>,
    names: HashMap<u32, String>,
}

impl Module {
    fn read(wasm: &[u8]) -> Option<Module> {
        let mut m = Module::default();
        for payload in Parser::new(0).parse_all(wasm) {
            match payload.ok()? {
                Payload::TypeSection(r) => {
                    for group in r {
                        for t in group.ok()?.into_types() {
                            m.params.push(match &t.composite_type.inner {
                                wasmparser::CompositeInnerType::Func(f) => f.params().len() as u32,
                                _ => 0,
                            });
                        }
                    }
                }
                Payload::ImportSection(r) => {
                    m.imports = true;
                    for i in r.into_imports() {
                        match i.ok()?.ty {
                            wasmparser::TypeRef::Func(_) => m.imported += 1,
                            wasmparser::TypeRef::Global(_) => m.globals += 1,
                            _ => {}
                        }
                    }
                }
                Payload::FunctionSection(r) => {
                    m.functions = r.into_iter().collect::<Result<_, _>>().ok()?
                }
                Payload::GlobalSection(r) => m.globals += r.count(),
                Payload::CustomSection(c) => {
                    if let wasmparser::KnownCustom::Name(names) = c.as_known() {
                        for n in names {
                            if let wasmparser::Name::Function(map) = n.ok()? {
                                for n in map {
                                    let n = n.ok()?;
                                    m.names.insert(n.index, n.name.to_string());
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Some(m)
    }
}

struct Counting<'a> {
    module: Module,
    /// Whether a line, by its number, is the program's or expanded in one.
    ours: &'a dyn Fn(u32) -> bool,
    bodies: u32,
}

impl Counting<'_> {
    fn import(&self, imports: &mut wasm_encoder::ImportSection) {
        let ty = self.module.params.len() as u32;
        imports.import(MODULE, "add", EntityType::Function(ty));
    }

    /// The two globals: the line, and the program's line.
    fn line(&self) -> u32 {
        self.module.globals
    }

    fn own(&self) -> u32 {
        self.module.globals + 1
    }

    /// At the start of a helper: tells the host what it is about to do.
    fn tell(&self, f: &mut Function, name: &str) {
        let mut s = f.instructions();
        let add = self.module.imported;
        match name {
            "ayu.alloc" => {
                s.global_get(self.own()).global_get(self.line());
                s.i32_const(ALLOCATED);
                // As the allocator rounds it: to 8 bytes, and at least 8.
                s.local_get(0)
                    .i32_const(7)
                    .i32_add()
                    .i32_const(-8)
                    .i32_and();
                s.i32_const(8);
                s.local_get(0).i32_const(8).i32_gt_u().select();
                s.i64_extend_i32_u().call(add);
            }
            "ayu.dup" => {
                // An empty variable has no object, and one that is part of
                // the module is not counted.
                let count = crate::codegen::mem(crate::codegen::HDR_RC, 2);
                s.local_get(0).if_(BlockType::Empty);
                s.local_get(0)
                    .i32_const(crate::codegen::HEADER as i32)
                    .i32_sub();
                s.i32_load(count)
                    .i32_const(0)
                    .i32_ge_s()
                    .if_(BlockType::Empty);
                s.global_get(self.own()).global_get(self.line());
                s.i32_const(REFERENCE);
                s.local_get(0).i64_extend_i32_u().call(add);
                s.end().end();
            }
            _ => {}
        }
    }
}

/// The line a mark (`nop`, then a constant that is dropped) is of.
fn mark(ops: &[Operator<'_>]) -> Option<u32> {
    match ops {
        [Operator::Nop, Operator::I32Const { value }, ..] => Some(*value as u32),
        _ => None,
    }
}

/// Why memory was not used again, at a mark of that (`nop`, then a 64-bit
/// constant that is dropped: see [`crate::codegen::Missed`]).
fn missed(ops: &[Operator<'_>]) -> Option<i64> {
    match ops {
        [
            Operator::Nop,
            Operator::I64Const { value },
            Operator::Drop,
            ..,
        ] => Some(*value),
        _ => None,
    }
}

/// The local of the old value, at a mark of memory not used again because
/// that value was shared (`nop`, the local, `drop`: see
/// `missed_shared` in [`crate::codegen`]).
fn missed_shared(ops: &[Operator<'_>]) -> Option<u32> {
    match ops {
        [
            Operator::Nop,
            Operator::LocalGet { local_index },
            Operator::Drop,
            ..,
        ] => Some(*local_index),
        _ => None,
    }
}

/// Whether a mark of an object a value is read out of is here (`nop`,
/// `drop`, after the 64 bits that say it: see `through` in
/// [`crate::codegen`]). No other `nop` is followed by a `drop`.
fn through(ops: &[Operator<'_>]) -> bool {
    matches!(ops, [Operator::Nop, Operator::Drop, ..])
}

impl Reencode for Counting<'_> {
    type Error = ();

    fn function_index(&mut self, f: u32) -> Result<u32, Error<()>> {
        Ok(f + u32::from(f >= self.module.imported))
    }

    fn parse_type_section(
        &mut self,
        types: &mut wasm_encoder::TypeSection,
        section: wasmparser::TypeSectionReader<'_>,
    ) -> Result<(), Error<()>> {
        utils::parse_type_section(self, types, section)?;
        let i32 = ValType::I32;
        types.ty().function([i32, i32, i32, ValType::I64], []);
        Ok(())
    }

    fn parse_import_section(
        &mut self,
        imports: &mut wasm_encoder::ImportSection,
        section: wasmparser::ImportSectionReader<'_>,
    ) -> Result<(), Error<()>> {
        utils::parse_import_section(self, imports, section)?;
        self.import(imports);
        Ok(())
    }

    /// A module that imports nothing has no section to add the import to.
    fn intersperse_section_hook(
        &mut self,
        module: &mut wasm_encoder::Module,
        after: Option<SectionId>,
        _: Option<SectionId>,
    ) -> Result<(), Error<()>> {
        if after == Some(SectionId::Type) && !self.module.imports {
            let mut imports = wasm_encoder::ImportSection::new();
            self.import(&mut imports);
            module.section(&imports);
        }
        Ok(())
    }

    fn parse_global_section(
        &mut self,
        globals: &mut wasm_encoder::GlobalSection,
        section: wasmparser::GlobalSectionReader<'_>,
    ) -> Result<(), Error<()>> {
        utils::parse_global_section(self, globals, section)?;
        let ty = GlobalType {
            val_type: ValType::I32,
            mutable: true,
            shared: false,
        };
        for _ in 0..2 {
            globals.global(ty, &wasm_encoder::ConstExpr::i32_const(0));
        }
        Ok(())
    }

    fn parse_function_body(
        &mut self,
        code: &mut wasm_encoder::CodeSection,
        body: wasmparser::FunctionBody<'_>,
    ) -> Result<(), Error<()>> {
        let defined = self.bodies;
        self.bodies += 1;
        let mut locals = Vec::new();
        let mut entered = self.module.params[self.module.functions[defined as usize] as usize];
        for l in body.get_locals_reader()? {
            let (n, ty) = l?;
            entered += n;
            locals.push((n, self.val_type(ty)?));
        }
        let ops: Vec<Operator<'_>> = body
            .get_operators_reader()?
            .into_iter()
            .collect::<Result<_, _>>()?;
        // What is before the first mark is of the same line. A helper has none.
        let mut at = (0..ops.len()).find_map(|i| mark(&ops[i..]));
        // Two locals more: the program's line the function was entered
        // with, and the 64 bits of a mark of `through`.
        if at.is_some() {
            locals.push((1, ValType::I32));
            locals.push((1, ValType::I64));
        }
        let counted = at.is_some();
        let mut f = Function::new(locals);
        match at {
            Some(_) => {
                f.instructions().global_get(self.own()).local_set(entered);
            }
            None => {
                let name = self.module.names.get(&(self.module.imported + defined));
                let name = name.cloned().unwrap_or_default();
                self.tell(&mut f, &name);
            }
        }
        for i in 0..ops.len() {
            if let Some(line) = mark(&ops[i..]) {
                at = Some(line);
            }
            let calls = matches!(
                ops[i],
                Operator::Call { .. }
                    | Operator::CallIndirect { .. }
                    | Operator::ReturnCall { .. }
                    | Operator::ReturnCallIndirect { .. }
            );
            let why = missed(&ops[i..]);
            let old = missed_shared(&ops[i..]);
            let through = counted && through(&ops[i..]);
            if let (true, Some(line)) = (calls || why.is_some() || old.is_some() || through, at) {
                let mut s = f.instructions();
                s.i32_const(line as i32).global_set(self.line());
                if (self.ours)(line) {
                    s.i32_const(line as i32);
                } else {
                    s.local_get(entered);
                }
                s.global_set(self.own());
            }
            if let Some(why) = why {
                let mut s = f.instructions();
                s.global_get(self.own()).global_get(self.line());
                s.i32_const(MISSED)
                    .i64_const(why)
                    .call(self.module.imported);
            }
            if let Some(old) = old {
                let mut s = f.instructions();
                s.global_get(self.own()).global_get(self.line());
                s.i32_const(SHARED)
                    .local_get(old)
                    .i64_extend_i32_u()
                    .call(self.module.imported);
            }
            if through {
                // The 64 bits are on the stack, under the line just set.
                let mut s = f.instructions();
                s.local_set(entered + 1);
                s.global_get(self.own()).global_get(self.line());
                s.i32_const(THROUGH)
                    .local_get(entered + 1)
                    .call(self.module.imported)
                    .local_get(entered + 1);
            }
            f.instruction(&self.instruction(ops[i].clone())?);
        }
        code.function(&f);
        Ok(())
    }
}

/// `wasm`, which has the marks, made to count, and the lines of its marks.
/// `None` if it has something this does not read.
pub fn counting(wasm: &[u8], sources: &Sources) -> Option<(Vec<u8>, Lines)> {
    let lines = Lines::of_module(wasm)?;
    let ours = |id: u32| lines.of(id).iter().any(|l| sources.ours(l));
    let mut rewrite = Counting {
        module: Module::read(wasm)?,
        ours: &ours,
        bodies: 0,
    };
    let mut out = wasm_encoder::Module::new();
    rewrite
        .parse_core_module(&mut out, Parser::new(0), wasm)
        .ok()?;
    COUNTS.get_or_init(|| {
        (0..(lines.count() + 1) * 2)
            .map(|_| Default::default())
            .collect()
    });
    Some((out.finish(), lines))
}

/// How many lines a table shows.
const SHOWN: usize = 15;

/// A column of a table: its name, which count it shows, and its width.
type Column = (&'static str, usize, usize);

/// The tables `ayu run --counts` writes on stderr.
pub fn table(sources: &Sources, lines: &Lines) -> String {
    let counts = COUNTS.get().map(|c| &c[..]).unwrap_or_default();
    // The rows of the lines that have some of the columns `of`, the most first.
    let rows = |which: usize, line_of: &dyn Fn(Vec<Line>) -> Option<Line>, of: &[usize]| {
        let mut rows: BTreeMap<Option<Line>, [u64; 5]> = BTreeMap::new();
        for (i, c) in counts.iter().enumerate().filter(|(i, _)| i % 2 == which) {
            let c = [0, 1, 2, 3, 4].map(|k| c[k].load(Ordering::Relaxed));
            if of.iter().any(|&k| c[k] != 0) {
                let row = rows.entry(line_of(lines.of(i as u32 / 2))).or_default();
                (0..5).for_each(|k| row[k] += c[k]);
            }
        }
        let mut rows: Vec<_> = rows.into_iter().collect();
        rows.sort_by_key(|(_, c)| std::cmp::Reverse(of.iter().map(|&k| c[k]).sum::<u64>()));
        rows
    };
    let costs = [0, 2];
    let own = rows(0, &|l| l.into_iter().find(|l| sources.ours(l)), &costs);
    let every = rows(1, &|l| l.into_iter().next(), &costs);
    let misses = rows(1, &|l| l.into_iter().next(), &[3, 4]);
    let sum = |k: usize| every.iter().map(|(_, c)| c[k]).sum::<u64>();
    let mut out = format!(
        "counts: {} objects allocated, {} bytes; {} references added\n",
        grouped(sum(0)),
        grouped(sum(1)),
        grouped(sum(2))
    );
    let tables: [(&str, Vec<_>, &[Column]); 3] = [
        (
            "the program's lines, each with what it calls:",
            own,
            &[("objects", 0, 14), ("bytes", 1, 16), ("references", 2, 14)],
        ),
        (
            "every line, the standard library's too, by itself:",
            every,
            &[("objects", 0, 14), ("bytes", 1, 16), ("references", 2, 14)],
        ),
        (
            "where an old value's memory was not used again, each line by itself:",
            misses,
            &[("shared", 3, 14), ("given away", 4, 14)],
        ),
    ];
    for (title, rows, columns) in tables {
        if rows.is_empty() {
            continue;
        }
        let _ = writeln!(out, "{title}");
        let mut head = String::new();
        for (i, (name, _, width)) in columns.iter().enumerate() {
            let gap = if i == 0 { "" } else { " " };
            let _ = write!(head, "{gap}{name:>width$}");
        }
        let _ = writeln!(out, "{head}");
        let more = rows.len().saturating_sub(SHOWN);
        let shown: Vec<_> = rows
            .iter()
            .take(SHOWN)
            .map(|(l, c)| {
                let place = l
                    .as_ref()
                    .map_or(("(no line)".into(), ""), |l| sources.show(l));
                (place, c)
            })
            .collect();
        let width = shown.iter().map(|((at, _), _)| at.chars().count()).max();
        let width = width.unwrap_or(0).min(48);
        for ((at, text), c) in shown {
            let mut row = String::new();
            for (i, (_, k, w)) in columns.iter().enumerate() {
                let gap = if i == 0 { "" } else { " " };
                let _ = write!(row, "{gap}{:>w$}", grouped(c[*k]));
            }
            let text: String = text.chars().take(90).collect();
            let row = format!("{row}  {at:width$}  {text}");
            let _ = writeln!(out, "{}", row.trim_end());
        }
        if more > 0 {
            let _ = writeln!(out, "  and {more} lines more");
        }
    }
    out.push_str(&kept_table(sources, lines));
    out
}

/// The last table: the times memory was not used again because the old
/// value was shared, for each line that last added a reference to that
/// value. That line is where to look for why it was shared; a line of the
/// function that walks the value only read a part out of one shared above
/// it.
/// How many lines the last table shows, and how many lines that added a
/// reference under each.
const KEPT_LINES: usize = 6;
const KEPT_BY: usize = 8;

fn kept_table(sources: &Sources, lines: &Lines) -> String {
    let shared = SHARED_BY.lock().unwrap_or_else(|e| e.into_inner());
    let Some(shared) = shared.as_ref() else {
        return String::new();
    };
    let line = |n: u32| lines.of(n).into_iter().next();
    let mut rows: BTreeMap<(Option<Line>, Option<Line>), u64> = BTreeMap::new();
    for ((at, by), n) in &shared.kept {
        *rows.entry((line(*at), by.and_then(line))).or_default() += n;
    }
    if rows.is_empty() {
        return String::new();
    }
    // Each line where memory was not used again, the most first, with the
    // lines that added the references, the most first.
    let mut groups: BTreeMap<Option<Line>, Vec<(Option<Line>, u64)>> = BTreeMap::new();
    for ((at, by), n) in rows {
        groups.entry(at).or_default().push((by, n));
    }
    let mut groups: Vec<_> = groups.into_iter().collect();
    groups.sort_by_key(|(_, by)| std::cmp::Reverse(by.iter().map(|(_, n)| n).sum::<u64>()));
    let place = |l: &Option<Line>| match l {
        Some(l) => sources.show(l).0,
        None => "(no line)".into(),
    };
    let mut out = String::from(
        "the shared ones, by the line that last added a reference to the old value:\n",
    );
    let more = groups.len().saturating_sub(KEPT_LINES);
    for (at, mut by) in groups.into_iter().take(KEPT_LINES) {
        by.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        let all: u64 = by.iter().map(|(_, n)| n).sum();
        let _ = writeln!(
            out,
            "{:>14}  {}, the reference added at",
            grouped(all),
            place(&at)
        );
        for (by, n) in by.iter().take(KEPT_BY) {
            let _ = writeln!(out, "{:>14}    {}", grouped(*n), place(by));
        }
        if by.len() > KEPT_BY {
            let rest: u64 = by.iter().skip(KEPT_BY).map(|(_, n)| n).sum();
            let _ = writeln!(
                out,
                "{:>14}    {} lines more",
                grouped(rest),
                by.len() - KEPT_BY
            );
        }
    }
    if more > 0 {
        let _ = writeln!(out, "  and {more} lines more");
    }
    out
}

/// `1234567` as `1,234,567`.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_module_made_to_count_is_valid() {
        let options = crate::codegen::Options {
            lines: true,
            counted: true,
            trace: false,
            ..Default::default()
        };
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        for program in ["bench/programs/routes.ayu", "bench/programs/words.ayu"] {
            let path = dir.join(program);
            let checked =
                crate::check_path_with(&path, crate::Mode::Build, &mut Vec::new(), |_| {});
            let wasm = crate::codegen::generate(&checked.ok().unwrap(), options);
            let (wasm, _) = counting(&wasm, &Sources::load(&path)).unwrap();
            let features = wasmparser::WasmFeatures::all();
            if let Err(e) = wasmparser::Validator::new_with_features(features).validate_all(&wasm) {
                panic!("{program}: {e}");
            }
        }
    }
}
