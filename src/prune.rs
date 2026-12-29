//! After code generation: the functions nothing reaches are left out.
//!
//! Code generation writes a function for each one the program may call, and
//! some it then never does: a copy of a generic function made for a closure
//! whose every call was expanded in place, or a helper of the runtime that
//! only such a call used. A function is reached from an export, the start
//! function, an element segment (what `call_indirect` may call) or a
//! global's `ref.func`, and from a `call`, `return_call` or `ref.func` in a
//! function reached. The others are left out and the rest renumbered:
//! calls, exports, elements and the name section. Imports stay, as they are
//! what the module asks of its host.
//!
//! A page's module also has each function once ([`same_functions_merged`]):
//! a generic function is compiled for each type it is used with, and for
//! many of them comes out the same, as every type held by a pointer is
//! handled alike.

use std::collections::HashMap;

use wasm_encoder::reencode::{Error, Reencode, utils};
use wasmparser::{ElementItems, ExternalKind, Operator, Parser, Payload};

/// `module` without the functions nothing reaches, or `module` itself when
/// every function is reached or it holds something this does not read.
pub fn unused_functions_removed(module: &[u8]) -> Vec<u8> {
    match prune(module) {
        Some(out) => out,
        None => module.to_vec(),
    }
}

fn prune(module: &[u8]) -> Option<Vec<u8>> {
    let mut imported = 0u32;
    let mut roots: Vec<u32> = Vec::new();
    let mut bodies: Vec<wasmparser::FunctionBody<'_>> = Vec::new();
    for payload in Parser::new(0).parse_all(module) {
        match payload.ok()? {
            Payload::ImportSection(r) => {
                for import in r.into_imports() {
                    if matches!(import.ok()?.ty, wasmparser::TypeRef::Func(_)) {
                        imported += 1;
                    }
                }
            }
            Payload::ExportSection(r) => {
                for e in r {
                    let e = e.ok()?;
                    if e.kind == ExternalKind::Func {
                        roots.push(e.index);
                    }
                }
            }
            Payload::StartSection { func, .. } => roots.push(func),
            Payload::ElementSection(r) => {
                for e in r {
                    match e.ok()?.items {
                        ElementItems::Functions(fs) => {
                            for f in fs {
                                roots.push(f.ok()?);
                            }
                        }
                        ElementItems::Expressions(_, es) => {
                            for ex in es {
                                refs_in(ex.ok()?.get_operators_reader(), &mut roots)?;
                            }
                        }
                    }
                }
            }
            Payload::GlobalSection(r) => {
                for g in r {
                    refs_in(g.ok()?.init_expr.get_operators_reader(), &mut roots)?;
                }
            }
            Payload::CodeSectionEntry(body) => bodies.push(body),
            // A module of components, or of tables of functions made at run
            // time by other means, is not one this reads.
            Payload::ModuleSection { .. } | Payload::ComponentSection { .. } => return None,
            _ => {}
        }
    }
    let total = imported as usize + bodies.len();
    let mut reached = vec![false; total];
    reached[..imported as usize].fill(true);
    let mut work = roots;
    // What each function names, though some are not reached: they are read
    // on several threads.
    let named = crate::threads::each(&bodies, module.len(), |b| {
        let mut out = Vec::new();
        refs_in(b.get_operators_reader().ok()?, &mut out)?;
        Some(out)
    });
    while let Some(f) = work.pop() {
        let f = f as usize;
        if f >= total || reached[f] {
            if f >= total {
                return None;
            }
            continue;
        }
        reached[f] = true;
        work.extend(named[f - imported as usize].as_ref()?);
    }
    if reached.iter().all(|r| *r) {
        return None;
    }
    let mut map = vec![None; total];
    let mut next = 0;
    for (i, r) in reached.iter().enumerate() {
        if *r {
            map[i] = Some(next);
            next += 1;
        }
    }
    renumbered(module, map, reached, imported)
}

/// `module` with the functions of `kept`, and each function `f` named where
/// it is called, exported or in a table as `map[f]`.
fn renumbered(
    module: &[u8],
    map: Vec<Option<u32>>,
    kept: Vec<bool>,
    imported: u32,
) -> Option<Vec<u8>> {
    let mut p = Prune {
        map,
        kept,
        imported,
        defined: 0,
        bodies: 0,
    };
    let mut out = wasm_encoder::Module::new();
    utils::parse_core_module(&mut p, &mut out, Parser::new(0), module).ok()?;
    Some(out.finish())
}

/// `module` with one function in place of those that are the same: of one
/// type, with the same instructions, calling the same functions. Merging
/// some makes those that call them the same, so it goes on until none are.
/// `module` itself if none are, or it holds something this does not read.
///
/// What runs is unchanged, and no slower: a call goes to the same code at
/// another index. But a stack trace would name one function where another
/// was called, so this is for a module without names (a page's, unless it
/// is built with `--debug`).
pub fn same_functions_merged(module: &[u8]) -> Vec<u8> {
    merge(module).unwrap_or_else(|| module.to_vec())
}

/// A function's type and code: the bytes between the functions it names,
/// and those functions.
struct Code {
    ty: u32,
    bytes: Vec<u8>,
    /// Each function named, with where in `bytes`, and by which of the
    /// three instructions that name one.
    names: Vec<(usize, u8, u32)>,
}

fn merge(module: &[u8]) -> Option<Vec<u8>> {
    let mut imported = 0u32;
    let mut types: Vec<u32> = Vec::new();
    let mut codes: Vec<Code> = Vec::new();
    for payload in Parser::new(0).parse_all(module) {
        match payload.ok()? {
            Payload::ImportSection(r) => {
                for import in r.into_imports() {
                    if matches!(import.ok()?.ty, wasmparser::TypeRef::Func(_)) {
                        imported += 1;
                    }
                }
            }
            Payload::FunctionSection(r) => {
                for t in r {
                    types.push(t.ok()?);
                }
            }
            Payload::CodeSectionEntry(body) => {
                let range = body.range();
                let (mut from, end) = (range.start as usize, range.end as usize);
                let mut code = Code {
                    ty: *types.get(codes.len())?,
                    bytes: Vec::with_capacity(end - from),
                    names: Vec::new(),
                };
                let mut ops = body.get_operators_reader().ok()?;
                while !ops.eof() {
                    let at = ops.original_position() as usize;
                    let (by, f) = match ops.read().ok()? {
                        Operator::Call { function_index } => (0, function_index),
                        Operator::ReturnCall { function_index } => (1, function_index),
                        Operator::RefFunc { function_index } => (2, function_index),
                        _ => continue,
                    };
                    code.bytes.extend_from_slice(&module[from..at]);
                    code.names.push((code.bytes.len(), by, f));
                    from = ops.original_position() as usize;
                }
                code.bytes.extend_from_slice(&module[from..end]);
                codes.push(code);
            }
            Payload::ModuleSection { .. } | Payload::ComponentSection { .. } => return None,
            _ => {}
        }
    }
    // For each function, the one that stands for it: the first of those that
    // are the same, which stands for itself.
    let total = imported + codes.len() as u32;
    let mut stands: Vec<u32> = (0..total).collect();
    loop {
        let mut first = HashMap::new();
        let mut merged: Vec<(u32, u32)> = Vec::new();
        for (f, code) in (imported..).zip(&codes) {
            if stands[f as usize] != f {
                continue;
            }
            // A function that calls itself is the same as another that does.
            let names: Vec<(usize, u8, Option<u32>)> = code
                .names
                .iter()
                .map(|&(at, by, g)| {
                    let g = *stands.get(g as usize)?;
                    Some((at, by, (g != f).then_some(g)))
                })
                .collect::<Option<_>>()?;
            let one = *first.entry((code.ty, &code.bytes, names)).or_insert(f);
            if one != f {
                merged.push((f, one));
            }
        }
        if merged.is_empty() {
            break;
        }
        for (f, one) in merged {
            for s in stands.iter_mut().filter(|s| **s == f) {
                *s = one;
            }
        }
    }
    let kept: Vec<bool> = (0..).zip(&stands).map(|(f, s)| f == *s).collect();
    if kept.iter().all(|k| *k) {
        return None;
    }
    let mut index = vec![0u32; kept.len()];
    let mut next = 0;
    for (i, k) in index.iter_mut().zip(&kept) {
        *i = next;
        next += u32::from(*k);
    }
    let map = stands.iter().map(|s| Some(index[*s as usize])).collect();
    renumbered(module, map, kept, imported)
}

/// The functions `ops` calls or refers to.
fn refs_in(ops: wasmparser::OperatorsReader<'_>, out: &mut Vec<u32>) -> Option<()> {
    for op in ops {
        match op.ok()? {
            Operator::Call { function_index }
            | Operator::ReturnCall { function_index }
            | Operator::RefFunc { function_index } => out.push(function_index),
            _ => {}
        }
    }
    Some(())
}

struct Prune {
    /// For each function, the index of what is called in its place: itself,
    /// or the one that stands for it. `None` if nothing reaches it.
    map: Vec<Option<u32>>,
    /// Whether the function itself stays.
    kept: Vec<bool>,
    imported: u32,
    /// How many entries of the function and code sections have been read.
    defined: u32,
    bodies: u32,
}

impl Prune {
    fn kept(&self, f: u32) -> bool {
        self.kept.get(f as usize).is_some_and(|k| *k)
    }
}

/// What renumbers the functions a body names.
struct Calls<'a> {
    map: &'a [Option<u32>],
}

impl Reencode for Calls<'_> {
    type Error = ();

    fn function_index(&mut self, func: u32) -> Result<u32, Error<()>> {
        self.map
            .get(func as usize)
            .copied()
            .flatten()
            .ok_or(Error::UserError(()))
    }
}

impl Reencode for Prune {
    type Error = ();

    fn function_index(&mut self, func: u32) -> Result<u32, Error<()>> {
        Calls { map: &self.map }.function_index(func)
    }

    fn parse_function_section(
        &mut self,
        functions: &mut wasm_encoder::FunctionSection,
        section: wasmparser::FunctionSectionReader<'_>,
    ) -> Result<(), Error<()>> {
        for ty in section {
            let f = self.imported + self.defined;
            self.defined += 1;
            let ty = ty?;
            if self.kept(f) {
                functions.function(self.type_index(ty)?);
            }
        }
        Ok(())
    }

    fn parse_code_section(
        &mut self,
        code: &mut wasm_encoder::CodeSection,
        section: wasmparser::CodeSectionReader<'_>,
    ) -> Result<(), Error<()>> {
        let mut bodies = Vec::new();
        for body in section {
            let f = self.imported + self.bodies;
            self.bodies += 1;
            let body = body?;
            if self.kept(f) {
                bodies.push(body);
            }
        }
        let bytes = bodies.iter().map(|b| b.as_bytes().len()).sum();
        for f in crate::threads::each(&bodies, bytes, |b| {
            let mut p = Calls { map: &self.map };
            let mut f = p.new_function_with_parsed_locals(b)?;
            let mut ops = b.get_operators_reader()?;
            while !ops.eof() {
                f.instruction(&p.parse_instruction(&mut ops)?);
            }
            Ok::<_, Error<()>>(f)
        }) {
            code.function(&f?);
        }
        Ok(())
    }

    fn parse_custom_name_subsection(
        &mut self,
        names: &mut wasm_encoder::NameSection,
        section: wasmparser::Name<'_>,
    ) -> Result<(), Error<()>> {
        match section {
            wasmparser::Name::Function(map) => {
                let mut kept = wasm_encoder::NameMap::new();
                for n in map {
                    let n = n?;
                    if self.kept(n.index)
                        && let Some(Some(i)) = self.map.get(n.index as usize)
                    {
                        kept.append(*i, n.name);
                    }
                }
                names.functions(&kept);
                Ok(())
            }
            wasmparser::Name::Local(map) => {
                let mut kept = wasm_encoder::IndirectNameMap::new();
                for n in map {
                    let n = n?;
                    if self.kept(n.index)
                        && let Some(Some(i)) = self.map.get(n.index as usize)
                    {
                        kept.append(*i, &utils::name_map(n.names, Ok)?);
                    }
                }
                names.locals(&kept);
                Ok(())
            }
            other => utils::parse_custom_name_subsection(self, names, other),
        }
    }
}
