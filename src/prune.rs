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
    while let Some(f) = work.pop() {
        let f = f as usize;
        if f >= total || reached[f] {
            if f >= total {
                return None;
            }
            continue;
        }
        reached[f] = true;
        let mut out = Vec::new();
        refs_in(
            bodies[f - imported as usize].get_operators_reader().ok()?,
            &mut out,
        )?;
        work.extend(out);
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
    let mut p = Prune {
        map,
        imported,
        defined: 0,
        bodies: 0,
    };
    let mut out = wasm_encoder::Module::new();
    utils::parse_core_module(&mut p, &mut out, Parser::new(0), module).ok()?;
    Some(out.finish())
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
    /// For each function, its index once the unreached are left out.
    map: Vec<Option<u32>>,
    imported: u32,
    /// How many entries of the function and code sections have been read.
    defined: u32,
    bodies: u32,
}

impl Prune {
    fn kept(&self, f: u32) -> bool {
        self.map.get(f as usize).is_some_and(Option::is_some)
    }
}

impl Reencode for Prune {
    type Error = ();

    fn function_index(&mut self, func: u32) -> Result<u32, Error<()>> {
        self.map
            .get(func as usize)
            .copied()
            .flatten()
            .ok_or(Error::UserError(()))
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
        for body in section {
            let f = self.imported + self.bodies;
            self.bodies += 1;
            let body = body?;
            if self.kept(f) {
                self.parse_function_body(code, body)?;
            }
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
                    if let Some(Some(i)) = self.map.get(n.index as usize) {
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
                    if let Some(Some(i)) = self.map.get(n.index as usize) {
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
