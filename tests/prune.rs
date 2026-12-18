//! The functions nothing reaches are left out of a module, and the rest
//! renumbered where they are named: calls, exports, elements and names.

use wasm_encoder::{
    CodeSection, ConstExpr, ElementSection, Elements, EntityType, ExportKind, ExportSection,
    Function, FunctionSection, ImportSection, Module, NameMap, NameSection, RefType, TableSection,
    TableType, TypeSection,
};
use wasmparser::{Operator, Parser, Payload};

/// An import, then: `dead` (calls the import), `main` (exported, calls
/// `helper`), `helper` (calls the import), `tabled` (in the table only).
fn module() -> Vec<u8> {
    let mut m = Module::new();
    let mut types = TypeSection::new();
    types.ty().function([], []);
    m.section(&types);
    let mut imports = ImportSection::new();
    imports.import("host", "f", EntityType::Function(0));
    m.section(&imports);
    let mut funcs = FunctionSection::new();
    for _ in 0..4 {
        funcs.function(0);
    }
    m.section(&funcs);
    let mut tables = TableSection::new();
    tables.table(TableType {
        element_type: RefType::FUNCREF,
        table64: false,
        minimum: 1,
        maximum: None,
        shared: false,
    });
    m.section(&tables);
    let mut exports = ExportSection::new();
    exports.export("main", ExportKind::Func, 2);
    m.section(&exports);
    let mut elems = ElementSection::new();
    elems.active(
        Some(0),
        &ConstExpr::i32_const(0),
        Elements::Functions(std::borrow::Cow::Borrowed(&[4])),
    );
    m.section(&elems);
    let mut code = CodeSection::new();
    for callee in [Some(0), Some(3), Some(0), None] {
        let mut f = Function::new([]);
        if let Some(c) = callee {
            f.instructions().call(c);
        }
        f.instructions().end();
        code.function(&f);
    }
    m.section(&code);
    let mut names = NameMap::new();
    for (i, n) in ["f", "dead", "main", "helper", "tabled"].iter().enumerate() {
        names.append(i as u32, n);
    }
    let mut section = NameSection::new();
    section.functions(&names);
    m.section(&section);
    m.finish()
}

#[test]
fn a_function_nothing_reaches_is_left_out_and_the_rest_renumbered() {
    let out = ayu::prune::unused_functions_removed(&module());
    wasmparser::validate(&out).unwrap();
    let (mut defined, mut calls, mut exports, mut elems, mut names) =
        (0, Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for p in Parser::new(0).parse_all(&out) {
        match p.unwrap() {
            Payload::FunctionSection(r) => defined = r.count(),
            Payload::CodeSectionEntry(body) => {
                for op in body.get_operators_reader().unwrap() {
                    if let Operator::Call { function_index } = op.unwrap() {
                        calls.push(function_index);
                    }
                }
            }
            Payload::ExportSection(r) => {
                for e in r {
                    let e = e.unwrap();
                    exports.push((e.name.to_string(), e.index));
                }
            }
            Payload::ElementSection(r) => {
                for e in r {
                    if let wasmparser::ElementItems::Functions(fs) = e.unwrap().items {
                        elems.extend(fs.into_iter().map(Result::unwrap));
                    }
                }
            }
            Payload::CustomSection(c) => {
                if let wasmparser::KnownCustom::Name(r) = c.as_known() {
                    for sub in r {
                        if let wasmparser::Name::Function(map) = sub.unwrap() {
                            for n in map {
                                let n = n.unwrap();
                                names.push((n.index, n.name.to_string()));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    assert_eq!(defined, 3, "main, helper and tabled stay");
    // main calls helper (now 2), helper calls the import (still 0).
    assert_eq!(calls, [2, 0]);
    assert_eq!(exports, [("main".to_string(), 1)]);
    assert_eq!(elems, [3]);
    let names: Vec<(u32, &str)> = names.iter().map(|(i, n)| (*i, n.as_str())).collect();
    assert_eq!(names, [(0, "f"), (1, "main"), (2, "helper"), (3, "tabled")]);
}

#[test]
fn a_module_whose_functions_are_all_reached_is_kept_as_it_is() {
    let m = module();
    let once = ayu::prune::unused_functions_removed(&m);
    assert_eq!(ayu::prune::unused_functions_removed(&once), once);
}

#[test]
fn a_page_keeps_few_of_the_functions_it_does_not_compile() {
    // A function the program never calls is written as a body of
    // `unreachable` that keeps the indices (914 of them in this page): only
    // those its table names stay.
    let src = std::fs::read_to_string("examples/todo/main.ayu").unwrap();
    let wasm = ayu::compile(&src).unwrap();
    let mut stubs = 0;
    for p in Parser::new(0).parse_all(&wasm) {
        if let Payload::CodeSectionEntry(body) = p.unwrap() {
            let ops: Vec<Operator> = body
                .get_operators_reader()
                .unwrap()
                .into_iter()
                .map(Result::unwrap)
                .collect();
            if matches!(ops[..], [Operator::Unreachable, Operator::End]) {
                stubs += 1;
            }
        }
    }
    assert!(stubs < 100, "{stubs} functions of `unreachable` alone");
}

/// A module of the functions `bodies`, each `(type, instructions)` with the
/// types `() -> i32` (0) and `() -> i64` (1); the last is exported as
/// `main`, and each of `tabled` is in the table.
fn functions(bodies: &[(u32, &[wasm_encoder::Instruction<'_>])], tabled: &[u32]) -> Vec<u8> {
    let mut m = Module::new();
    let mut types = TypeSection::new();
    types.ty().function([], [wasm_encoder::ValType::I32]);
    types.ty().function([], [wasm_encoder::ValType::I64]);
    m.section(&types);
    let mut funcs = FunctionSection::new();
    for (ty, _) in bodies {
        funcs.function(*ty);
    }
    m.section(&funcs);
    let mut tables = TableSection::new();
    tables.table(TableType {
        element_type: RefType::FUNCREF,
        table64: false,
        minimum: tabled.len() as u64,
        maximum: None,
        shared: false,
    });
    m.section(&tables);
    let mut exports = ExportSection::new();
    exports.export("main", ExportKind::Func, bodies.len() as u32 - 1);
    m.section(&exports);
    let mut elems = ElementSection::new();
    elems.active(
        Some(0),
        &ConstExpr::i32_const(0),
        Elements::Functions(tabled.into()),
    );
    m.section(&elems);
    let mut code = CodeSection::new();
    for (_, body) in bodies {
        let mut f = Function::new([]);
        for i in *body {
            f.instruction(i);
        }
        f.instructions().end();
        code.function(&f);
    }
    m.section(&code);
    m.finish()
}

/// After merging: how many functions are left, what the last one (`main`)
/// calls, and the functions in the table. The module is valid.
fn merged(wasm: &[u8]) -> (usize, Vec<u32>, Vec<u32>) {
    let out = ayu::prune::same_functions_merged(wasm);
    wasmparser::Validator::new()
        .validate_all(&out)
        .expect("a valid module");
    let (mut left, mut calls, mut table) = (0, Vec::new(), Vec::new());
    for p in Parser::new(0).parse_all(&out) {
        match p.unwrap() {
            Payload::CodeSectionEntry(body) => {
                left += 1;
                calls = body
                    .get_operators_reader()
                    .unwrap()
                    .into_iter()
                    .filter_map(|op| match op.unwrap() {
                        Operator::Call { function_index } => Some(function_index),
                        _ => None,
                    })
                    .collect();
            }
            Payload::ElementSection(r) => {
                for e in r {
                    if let wasmparser::ElementItems::Functions(fs) = e.unwrap().items {
                        table.extend(fs.into_iter().map(Result::unwrap));
                    }
                }
            }
            _ => {}
        }
    }
    (left, calls, table)
}

#[test]
fn functions_that_are_the_same_become_one_and_so_do_their_callers() {
    use wasm_encoder::Instruction as I;
    let wasm = functions(
        &[
            (0, &[I::I32Const(1)]),
            (0, &[I::I32Const(1)]),
            // The same once the two above are one.
            (0, &[I::Call(0), I::I32Eqz]),
            (0, &[I::Call(1), I::I32Eqz]),
            (0, &[I::Call(2), I::Call(3), I::I32Add]),
        ],
        // Each place in the table stays, whichever function is there.
        &[0, 1, 3],
    );
    assert_eq!(merged(&wasm), (3, vec![1, 1], vec![0, 0, 1]));
}

#[test]
fn functions_that_call_themselves_the_same_way_become_one() {
    use wasm_encoder::Instruction as I;
    let wasm = functions(
        &[
            (0, &[I::Call(0), I::I32Eqz]),
            (0, &[I::Call(1), I::I32Eqz]),
            // It calls the first, not itself, but does what that does not.
            (0, &[I::Call(0)]),
            (
                0,
                &[I::Call(0), I::Call(1), I::I32Add, I::Call(2), I::I32Add],
            ),
        ],
        &[],
    );
    assert_eq!(merged(&wasm), (3, vec![0, 0, 1], vec![]));
}

/// The same bytes with another type, another constant or another callee is
/// another function: nothing is merged, and the module is kept as it is.
#[test]
fn functions_that_differ_stay() {
    use wasm_encoder::Instruction as I;
    let wasm = functions(
        &[
            (0, &[I::Unreachable]),
            (1, &[I::Unreachable]),
            (0, &[I::I32Const(1)]),
            (0, &[I::I32Const(2)]),
            (0, &[I::Call(2), I::I32Eqz]),
            (0, &[I::Call(3), I::I32Eqz]),
            (0, &[I::Call(4), I::Call(5), I::I32Add]),
        ],
        &[0, 1],
    );
    assert_eq!(ayu::prune::same_functions_merged(&wasm), wasm);
}
