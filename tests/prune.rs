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
    let src = format!(
        "@experimental(markup)\n{}",
        std::fs::read_to_string("examples/todo/main.ayu").unwrap()
    );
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
