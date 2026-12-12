//! `coalesce_locals`: locals never live at once share a local, and those
//! live at once (also around a loop) do not.

use wasm_encoder::{
    BlockType, CodeSection, Function, FunctionSection, Instruction as I, Module, TypeSection,
    ValType,
};

/// A module of one function `() -> i32` with `locals` i32 locals and `body`.
fn module(locals: u32, body: &[I<'_>]) -> Vec<u8> {
    let mut types = TypeSection::new();
    types.ty().function([], [ValType::I32]);
    let mut funcs = FunctionSection::new();
    funcs.function(0);
    let mut f = Function::new([(locals, ValType::I32)]);
    for i in body {
        f.instruction(i);
    }
    let mut code = CodeSection::new();
    code.function(&f);
    let mut m = Module::new();
    m.section(&types).section(&funcs).section(&code);
    m.finish()
}

/// The number of locals of the module's function, after the pass; the
/// module is valid.
fn locals_after(wasm: &[u8]) -> u32 {
    let out = ayu::coalesce::coalesce_locals(wasm);
    wasmparser::Validator::new()
        .validate_all(&out)
        .expect("a valid module");
    for p in wasmparser::Parser::new(0).parse_all(&out) {
        if let wasmparser::Payload::CodeSectionEntry(body) = p.unwrap() {
            return body
                .get_locals_reader()
                .unwrap()
                .into_iter()
                .map(|l| l.unwrap().0)
                .sum();
        }
    }
    panic!("no function")
}

#[test]
fn locals_live_one_after_another_share_one() {
    // a = 1; drop(a); b = 2; drop(b); c = 3; c
    let wasm = module(
        3,
        &[
            I::I32Const(1),
            I::LocalSet(0),
            I::LocalGet(0),
            I::Drop,
            I::I32Const(2),
            I::LocalSet(1),
            I::LocalGet(1),
            I::Drop,
            I::I32Const(3),
            I::LocalSet(2),
            I::LocalGet(2),
            I::End,
        ],
    );
    assert_eq!(locals_after(&wasm), 1);
}

#[test]
fn locals_live_at_once_do_not() {
    // a = 1; b = 2; a + b
    let wasm = module(
        2,
        &[
            I::I32Const(1),
            I::LocalSet(0),
            I::I32Const(2),
            I::LocalSet(1),
            I::LocalGet(0),
            I::LocalGet(1),
            I::I32Add,
            I::End,
        ],
    );
    assert_eq!(locals_after(&wasm), 2);
}

#[test]
fn a_local_read_around_a_loop_is_live_in_all_of_it() {
    // a = 5; loop { drop(a); a = 1; b = 0; br_if (b) }
    // `a` is written at the bottom of the loop and read at its top on the
    // next time round: it is live where `b` is written, though nothing
    // after `a = 1` reads it in the order of the code.
    let wasm = module(
        2,
        &[
            I::I32Const(5),
            I::LocalSet(0),
            I::Loop(BlockType::Empty),
            I::LocalGet(0),
            I::Drop,
            I::I32Const(1),
            I::LocalSet(0),
            I::I32Const(0),
            I::LocalSet(1),
            I::LocalGet(1),
            I::BrIf(0),
            I::End,
            I::I32Const(0),
            I::End,
        ],
    );
    assert_eq!(locals_after(&wasm), 2);
}

#[test]
fn a_local_still_zero_is_not_given_to_one_written_before_it_is_read() {
    // b = 7; if (b) { drop(a) } — `a` is read never written, so it holds
    // zero, live from the start to the read; `b` is written in that time.
    let wasm = module(
        2,
        &[
            I::I32Const(7),
            I::LocalSet(1),
            I::LocalGet(1),
            I::If(BlockType::Empty),
            I::LocalGet(0),
            I::Drop,
            I::End,
            I::I32Const(0),
            I::End,
        ],
    );
    assert_eq!(locals_after(&wasm), 2);
}

#[test]
fn a_copy_shares_the_local_it_copies_and_the_copy_is_gone() {
    // a = 1; b = a; a + b: `b` holds what `a` does, so they share a local
    // and `b = a` is left out.
    let wasm = module(
        2,
        &[
            I::I32Const(1),
            I::LocalSet(0),
            I::LocalGet(0),
            I::LocalSet(1),
            I::LocalGet(0),
            I::LocalGet(1),
            I::I32Add,
            I::End,
        ],
    );
    assert_eq!(locals_after(&wasm), 1);
    let out = ayu::coalesce::coalesce_locals(&wasm);
    let sets = wasmparser::Parser::new(0)
        .parse_all(&out)
        .filter_map(|p| match p.unwrap() {
            wasmparser::Payload::CodeSectionEntry(body) => Some(
                body.get_operators_reader()
                    .unwrap()
                    .into_iter()
                    .filter(|o| matches!(o, Ok(wasmparser::Operator::LocalSet { .. })))
                    .count(),
            ),
            _ => None,
        })
        .sum::<usize>();
    assert_eq!(sets, 1);
}

#[test]
fn a_copy_written_again_while_the_first_is_live_does_not() {
    // a = 1; b = a; b = 2; a + b: after `b = 2` they differ.
    let wasm = module(
        2,
        &[
            I::I32Const(1),
            I::LocalSet(0),
            I::LocalGet(0),
            I::LocalSet(1),
            I::I32Const(2),
            I::LocalSet(1),
            I::LocalGet(0),
            I::LocalGet(1),
            I::I32Add,
            I::End,
        ],
    );
    assert_eq!(locals_after(&wasm), 2);
}
