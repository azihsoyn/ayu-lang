//! The tests `ayu test` saw pass, kept so that a test whose code did not
//! change is not run again (SPEC §12.2).
//!
//! A test is known by a fingerprint of the compiled code it can reach: the
//! functions its export calls, and those they call, numbered in the order a
//! walk from the test first meets them, so that code elsewhere in the module
//! moving or changing leaves it as it was. With them go what any function may
//! read: the module's data, globals, tables and memories, whole. A test run
//! is decided by these and by the host, which the compiler's identity stands
//! for, since the host and the compiler are one executable; a test runs with
//! virtual time, a fixed random stream and its schedule seed, so the same
//! code gives the same result.
//!
//! Some tests are not kept at all: one that can reach the world outside
//! (files, the network, a database, the environment, processes, signals,
//! the `Test` capability's state shared between tests, or `assert_scales`'
//! measuring). Only a test with no such import in reach can be.

use sha2::{Digest, Sha256};
use std::collections::HashMap;
use wasmparser::{BlockType, Operator, Payload, TypeRef};

/// The imports a kept test may reach: what gives the same answer each run
/// of the same test.
fn steady(module: &str, name: &str) -> bool {
    match module {
        // Under a test, virtual time; a stream fixed by the seed.
        "ayu:clock" | "ayu:sched" | "wasi" | "ayu:trace" | "ayu:dom" | "ayu:cases" => true,
        "ayu:random" => name == "bits",
        "ayu:crypto" => true,
        // Printing is recorded; a test that printed is not kept.
        "ayu:stdio" => true,
        _ => false,
    }
}

/// One function, as a fingerprint sees it.
struct Func {
    /// Its body (or its import's name) and type, without the functions it
    /// calls.
    own: [u8; 32],
    /// Its type, as written.
    ty: String,
    /// The functions it calls or names, in order.
    calls: Vec<u32>,
    /// The types of the functions it calls through a table or a reference.
    indirect: Vec<String>,
    /// For an import that a kept test may not reach: false.
    steady: bool,
}

/// What the fingerprints of a module's tests are made from.
pub struct Fingerprints {
    funcs: Vec<Func>,
    exports: HashMap<String, u32>,
    /// The functions of element segments: what a call through a table may
    /// reach, if it is of their type.
    table: Vec<u32>,
    /// Whether a type is declared a subtype of another: then a call through
    /// a table may reach a function of another type, and so any.
    subtypes: bool,
    start: Option<u32>,
    /// The module's data, globals, tables and memories.
    shared: [u8; 32],
}

fn sha(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p);
    }
    h.finalize().into()
}

impl Fingerprints {
    /// Reads `wasm`; `None` if it cannot be read, and then no test is kept.
    pub fn new(wasm: &[u8]) -> Option<Fingerprints> {
        let mut types: Vec<String> = Vec::new();
        let mut subtypes = false;
        let mut funcs: Vec<Func> = Vec::new();
        let mut defined_types: Vec<u32> = Vec::new();
        let mut exports = HashMap::new();
        let mut table = Vec::new();
        let mut start = None;
        let mut shared = Sha256::new();
        let mut body_at = 0usize;
        let bytes = |r: std::ops::Range<u64>| &wasm[r.start as usize..r.end as usize];
        for payload in wasmparser::Parser::new(0).parse_all(wasm) {
            match payload.ok()? {
                Payload::TypeSection(r) => {
                    for group in r {
                        for t in group.ok()?.into_types() {
                            subtypes |= !t.supertype_idxs.is_empty();
                            types.push(format!("{:?}", t.composite_type));
                        }
                    }
                }
                Payload::ImportSection(r) => {
                    for import in r.into_imports() {
                        let import = import.ok()?;
                        if let TypeRef::Func(t) = import.ty {
                            let ty = types.get(t as usize)?;
                            funcs.push(Func {
                                own: sha(&[
                                    b"import",
                                    import.module.as_bytes(),
                                    import.name.as_bytes(),
                                    ty.as_bytes(),
                                ]),
                                ty: ty.clone(),
                                calls: Vec::new(),
                                indirect: Vec::new(),
                                steady: steady(import.module, import.name),
                            });
                        } else {
                            shared.update(format!("{:?}", import.ty));
                        }
                    }
                }
                Payload::FunctionSection(r) => {
                    for t in r {
                        defined_types.push(t.ok()?);
                    }
                }
                Payload::ExportSection(r) => {
                    for e in r {
                        let e = e.ok()?;
                        if e.kind == wasmparser::ExternalKind::Func {
                            exports.insert(e.name.to_string(), e.index);
                        }
                    }
                }
                Payload::StartSection { func, .. } => start = Some(func),
                Payload::ElementSection(r) => {
                    for el in r {
                        let el = el.ok()?;
                        match el.items {
                            wasmparser::ElementItems::Functions(fs) => {
                                for f in fs {
                                    table.push(f.ok()?);
                                }
                            }
                            wasmparser::ElementItems::Expressions(_, es) => {
                                for e in es {
                                    for op in e.ok()?.get_operators_reader() {
                                        if let Operator::RefFunc { function_index } = op.ok()? {
                                            table.push(function_index);
                                        }
                                    }
                                }
                            }
                        }
                        // Where each segment goes, in the order of the
                        // functions it holds.
                        match el.kind {
                            wasmparser::ElementKind::Active {
                                table_index,
                                offset_expr,
                            } => {
                                shared.update(format!("active {table_index:?}"));
                                for op in offset_expr.get_operators_reader() {
                                    shared.update(format!("{:?};", op.ok()?));
                                }
                            }
                            wasmparser::ElementKind::Passive => shared.update("passive"),
                            wasmparser::ElementKind::Declared => shared.update("declared"),
                        }
                    }
                }
                Payload::DataSection(r) => shared.update(bytes(r.range())),
                Payload::GlobalSection(r) => shared.update(bytes(r.range())),
                Payload::MemorySection(r) => shared.update(bytes(r.range())),
                Payload::TableSection(r) => shared.update(bytes(r.range())),
                Payload::CodeSectionEntry(body) => {
                    let ty = types.get(*defined_types.get(body_at)? as usize)?;
                    body_at += 1;
                    funcs.push(Self::read(body, ty, &types)?);
                }
                _ => {}
            }
        }
        Some(Fingerprints {
            funcs,
            exports,
            table,
            subtypes,
            start,
            shared: shared.finalize().into(),
        })
    }

    fn read(body: wasmparser::FunctionBody<'_>, ty: &str, types: &[String]) -> Option<Func> {
        let mut h = Sha256::new();
        h.update(ty);
        for local in body.get_locals_reader().ok()? {
            h.update(format!("{:?};", local.ok()?));
        }
        let mut calls = Vec::new();
        let mut indirect = Vec::new();
        let type_of = |i: u32| types.get(i as usize).map_or("?", String::as_str);
        for op in body.get_operators_reader().ok()? {
            let op = op.ok()?;
            // A function named by its place in the walk, a type by what it
            // is: both by what does not move when other code changes.
            let text = match &op {
                Operator::Call { function_index }
                | Operator::ReturnCall { function_index }
                | Operator::RefFunc { function_index } => {
                    calls.push(*function_index);
                    let kind = match op {
                        Operator::Call { .. } => "call",
                        Operator::ReturnCall { .. } => "return_call",
                        _ => "ref.func",
                    };
                    kind.to_string()
                }
                Operator::CallIndirect {
                    type_index,
                    table_index,
                } => {
                    indirect.push(type_of(*type_index).to_string());
                    format!("call_indirect {table_index} {}", type_of(*type_index))
                }
                Operator::ReturnCallIndirect {
                    type_index,
                    table_index,
                } => {
                    indirect.push(type_of(*type_index).to_string());
                    format!(
                        "return_call_indirect {table_index} {}",
                        type_of(*type_index)
                    )
                }
                Operator::CallRef { type_index } | Operator::ReturnCallRef { type_index } => {
                    indirect.push(type_of(*type_index).to_string());
                    format!("call_ref {}", type_of(*type_index))
                }
                Operator::Block {
                    blockty: BlockType::FuncType(t),
                } => format!("block {}", type_of(*t)),
                Operator::Loop {
                    blockty: BlockType::FuncType(t),
                } => format!("loop {}", type_of(*t)),
                Operator::If {
                    blockty: BlockType::FuncType(t),
                } => format!("if {}", type_of(*t)),
                op => format!("{op:?}"),
            };
            h.update(text);
            h.update(b";");
        }
        Some(Func {
            own: h.finalize().into(),
            ty: ty.to_string(),
            calls,
            indirect,
            steady: true,
        })
    }

    /// The fingerprint of what `roots` (exports) can reach, or `None` if
    /// it reaches an import a kept test may not, or a root is not there.
    pub fn of(&self, roots: &[&str]) -> Option<[u8; 32]> {
        let mut order: Vec<u32> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut visit = |f: u32, order: &mut Vec<u32>| {
            if seen.insert(f) {
                order.push(f);
            }
        };
        let mut from: Vec<u32> = Vec::new();
        for r in roots {
            from.push(*self.exports.get(*r)?);
        }
        // What the host may call while the test runs.
        from.extend(self.start);
        for name in [
            "wasi_thread_start",
            crate::codegen::READY_EXPORT,
            crate::codegen::READY_DROP_EXPORT,
        ] {
            from.extend(self.exports.get(name));
        }
        for f in from {
            visit(f, &mut order);
        }
        // Breadth first, in order: a function's number is where the walk
        // first meets it. A call through a table may reach the functions of
        // its type that an element segment puts there.
        let mut at = 0;
        let mut called: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let mut tabled = vec![false; self.table.len()];
        loop {
            if at == order.len() {
                let mut more = false;
                for (k, f) in self.table.iter().enumerate() {
                    let ty = self.funcs.get(*f as usize)?.ty.as_str();
                    let reached = if self.subtypes {
                        !called.is_empty()
                    } else {
                        called.contains(ty)
                    };
                    if reached && !tabled[k] {
                        tabled[k] = true;
                        visit(*f, &mut order);
                        more = true;
                    }
                }
                if !more {
                    break;
                }
                continue;
            }
            let f = self.funcs.get(order[at] as usize)?;
            if !f.steady {
                return None;
            }
            called.extend(f.indirect.iter().map(String::as_str));
            for c in &f.calls {
                visit(*c, &mut order);
            }
            at += 1;
        }
        let number: HashMap<u32, u32> = order
            .iter()
            .enumerate()
            .map(|(i, f)| (*f, i as u32))
            .collect();
        let mut h = Sha256::new();
        h.update(self.shared);
        for f in &order {
            let func = &self.funcs[*f as usize];
            h.update(func.own);
            for c in &func.calls {
                h.update(number[c].to_le_bytes());
            }
            h.update(b"/");
        }
        for (k, f) in self.table.iter().enumerate() {
            if tabled[k] {
                h.update(number[f].to_le_bytes());
            }
        }
        Some(h.finalize().into())
    }
}

/// How many passes are kept at most.
const MOST: usize = 50_000;

/// Where the tests seen passing are kept, and what else a run of one
/// depends on: the compiler (and so the host), and how `ayu test` runs it.
#[derive(Debug)]
pub struct Kept {
    dir: std::path::PathBuf,
    context: String,
}

/// What a kept pass says, as `ayu test` shows it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pass {
    pub schedules: u64,
    pub complete: Option<bool>,
    /// For a `for` test: how many inputs it ran.
    pub runs: Option<u64>,
}

impl Kept {
    /// `compiler` names the executable; `how` the options a run depends on.
    pub fn new(dir: std::path::PathBuf, compiler: &str, how: &str) -> Kept {
        Kept {
            dir,
            context: format!("{compiler}\n{how}"),
        }
    }

    fn path(&self, name: &str, fingerprint: &[u8; 32]) -> std::path::PathBuf {
        let key = sha(&[self.context.as_bytes(), name.as_bytes(), fingerprint]);
        let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
        self.dir.join(hex)
    }

    /// Removes the oldest passes past [`MOST`], and what a write cut short
    /// left over an hour ago.
    pub fn prune(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return;
        };
        let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        let mut passes = Vec::new();
        for e in entries.filter_map(Result::ok) {
            let Ok(time) = e.metadata().and_then(|m| m.modified()) else {
                continue;
            };
            if e.path().extension().is_some_and(|x| x == "tmp") {
                if time < hour_ago {
                    let _ = std::fs::remove_file(e.path());
                }
                continue;
            }
            passes.push((time, e.path()));
        }
        if passes.len() > MOST {
            passes.sort();
            for (_, path) in &passes[..passes.len() - MOST] {
                let _ = std::fs::remove_file(path);
            }
        }
    }

    /// The pass kept for the test `name` with this fingerprint.
    pub fn get(&self, name: &str, fingerprint: &[u8; 32]) -> Option<Pass> {
        let text = std::fs::read_to_string(self.path(name, fingerprint)).ok()?;
        let mut f = text.split(' ');
        let schedules = f.next()?.parse().ok()?;
        let complete = match f.next()? {
            "-" => None,
            c => Some(c == "1"),
        };
        let runs = match f.next()? {
            "-" => None,
            n => Some(n.parse().ok()?),
        };
        Some(Pass {
            schedules,
            complete,
            runs,
        })
    }

    /// Keeps a pass. A failure to only means the test runs next time.
    pub fn put(&self, name: &str, fingerprint: &[u8; 32], pass: Pass) {
        let _ = std::fs::create_dir_all(&self.dir);
        let show = |o: Option<u64>| o.map_or("-".to_string(), |n| n.to_string());
        let text = format!(
            "{} {} {}",
            pass.schedules,
            show(pass.complete.map(u64::from)),
            show(pass.runs)
        );
        let path = self.path(name, fingerprint);
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Fingerprints;
    use wasm_encoder::{
        CodeSection, ConstExpr, ElementSection, Elements, ExportKind, ExportSection, Function,
        FunctionSection, Module, RefType, TableSection, TableType, TypeSection, ValType,
    };

    /// A module of two functions in a table, one of each type, and two
    /// tests each calling through the table at one type. `one` is what the
    /// second function adds.
    fn module(one: i32) -> Vec<u8> {
        let mut types = TypeSection::new();
        types.ty().function([], [ValType::I32]);
        types.ty().function([ValType::I32], [ValType::I32]);
        let mut funcs = FunctionSection::new();
        for t in [0, 1, 0, 0] {
            funcs.function(t);
        }
        let mut tables = TableSection::new();
        tables.table(TableType {
            element_type: RefType::FUNCREF,
            table64: false,
            minimum: 2,
            maximum: Some(2),
            shared: false,
        });
        let mut exports = ExportSection::new();
        exports.export("a", ExportKind::Func, 2);
        exports.export("b", ExportKind::Func, 3);
        let mut elements = ElementSection::new();
        elements.active(
            Some(0),
            &ConstExpr::i32_const(0),
            Elements::Functions([0u32, 1].as_slice().into()),
        );
        let mut code = CodeSection::new();
        let mut f = Function::new([]);
        f.instructions().i32_const(1).end();
        code.function(&f);
        let mut f = Function::new([]);
        f.instructions().local_get(0).i32_const(one).i32_add().end();
        code.function(&f);
        // `a` calls a function of no parameters through the table.
        let mut f = Function::new([]);
        f.instructions().i32_const(0).call_indirect(0, 0).end();
        code.function(&f);
        // `b` one of one.
        let mut f = Function::new([]);
        f.instructions()
            .i32_const(7)
            .i32_const(1)
            .call_indirect(0, 1)
            .end();
        code.function(&f);
        let mut m = Module::new();
        m.section(&types)
            .section(&funcs)
            .section(&tables)
            .section(&exports)
            .section(&elements)
            .section(&code);
        m.finish()
    }

    #[test]
    fn a_call_through_a_table_reaches_the_functions_of_its_type() {
        let before = Fingerprints::new(&module(1)).unwrap();
        let after = Fingerprints::new(&module(2)).unwrap();
        assert_eq!(before.of(&["a"]), after.of(&["a"]));
        assert_ne!(before.of(&["b"]), after.of(&["b"]));
    }
}
