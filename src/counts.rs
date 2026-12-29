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
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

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

/// For each number of a line, twice (as the program's line on the way, and
/// as the line itself): objects, bytes, references, and the times memory
/// was not used again because the old value was shared, or given away.
static COUNTS: OnceLock<Box<[[AtomicU64; 5]]>> = OnceLock::new();

/// What the import does. One run is counted in a process.
pub fn add(own: i32, line: i32, what: i32, amount: i64) {
    let Some(counts) = COUNTS.get() else { return };
    for at in [own as usize * 2, line as usize * 2 + 1] {
        let Some(c) = counts.get(at) else { continue };
        match what {
            ALLOCATED => {
                c[0].fetch_add(1, Ordering::Relaxed);
                c[1].fetch_add(amount as u64, Ordering::Relaxed);
            }
            MISSED if amount == crate::codegen::Missed::Shared as i64 => {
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
                s.i32_const(REFERENCE).i64_const(1).call(add);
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
        if at.is_some() {
            locals.push((1, ValType::I32));
        }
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
            if let (true, Some(line)) = (calls || why.is_some(), at) {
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
