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
    // a = 1; a; a; b = 2; b; b; c = 3; c + c (each is read twice: a value
    // read once, at once, needs no local).
    let wasm = module(
        3,
        &[
            I::I32Const(1),
            I::LocalSet(0),
            I::LocalGet(0),
            I::Drop,
            I::LocalGet(0),
            I::Drop,
            I::I32Const(2),
            I::LocalSet(1),
            I::LocalGet(1),
            I::Drop,
            I::LocalGet(1),
            I::Drop,
            I::I32Const(3),
            I::LocalSet(2),
            I::LocalGet(2),
            I::LocalGet(2),
            I::I32Add,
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
    // a = 5; loop { drop(a); a = 1; b = 0; drop(b); br_if (b) }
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
            I::Drop,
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
    // b = 7; if (b) { drop(a); drop(b) } — `a` is read never written, so it holds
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
            I::LocalGet(1),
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
                    .filter(|o| {
                        matches!(
                            o,
                            Ok(wasmparser::Operator::LocalSet { .. }
                                | wasmparser::Operator::LocalTee { .. })
                        )
                    })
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

/// How many `if`s the module's function has after the pass; the module is
/// valid.
fn ifs_after(wasm: &[u8]) -> usize {
    let out = ayu::coalesce::coalesce_locals(wasm);
    wasmparser::Validator::new()
        .validate_all(&out)
        .expect("a valid module");
    for p in wasmparser::Parser::new(0).parse_all(&out) {
        if let wasmparser::Payload::CodeSectionEntry(body) = p.unwrap() {
            return body
                .get_operators_reader()
                .unwrap()
                .into_iter()
                .filter(|o| matches!(o, Ok(wasmparser::Operator::If { .. })))
                .count();
        }
    }
    panic!("no function")
}

/// `if (local x) { drop(x) }`, the test the code makes before it drops
/// what a local owns.
fn drop_if_held(x: u32) -> [I<'static>; 5] {
    [
        I::LocalGet(x),
        I::If(BlockType::Empty),
        I::LocalGet(x),
        I::Drop,
        I::End,
    ]
}

#[test]
fn a_test_of_a_local_never_written_is_left_out() {
    // b = 5; [drop a if held]; [drop b if held]; b + 0
    let mut body = vec![I::I32Const(5), I::LocalSet(1)];
    body.extend(drop_if_held(0));
    body.extend(drop_if_held(1));
    body.extend([I::LocalGet(1), I::End]);
    assert_eq!(ifs_after(&module(2, &body)), 1);
}

#[test]
fn a_test_of_a_local_zeroed_on_every_way_is_left_out() {
    // a = 7; if (a) { a = 0 } else { a = 0 }; [drop a if held]; 1
    let mut body = vec![
        I::I32Const(7),
        I::LocalSet(0),
        I::LocalGet(0),
        I::If(BlockType::Empty),
        I::I32Const(0),
        I::LocalSet(0),
        I::Else,
        I::LocalGet(1),
        I::LocalSet(0),
        I::End,
    ];
    body.extend(drop_if_held(0));
    body.extend([I::I32Const(1), I::End]);
    assert_eq!(ifs_after(&module(2, &body)), 1);
}

#[test]
fn a_test_of_a_local_written_on_one_way_stays() {
    // a = 1; if (a) { b = 3 }; [drop b if held]; 1
    let mut body = vec![
        I::I32Const(1),
        I::LocalSet(0),
        I::LocalGet(0),
        I::If(BlockType::Empty),
        I::I32Const(3),
        I::LocalSet(1),
        I::End,
    ];
    body.extend(drop_if_held(1));
    body.extend([I::I32Const(1), I::End]);
    assert_eq!(ifs_after(&module(2, &body)), 2);
}

#[test]
fn a_test_in_a_loop_that_writes_the_local_later_stays() {
    // loop { [drop a if held]; a = 9; br_if 0 (b) }; 1
    // The first time round `a` is zero, but not when the loop comes back.
    let mut body = vec![I::Loop(BlockType::Empty)];
    body.extend(drop_if_held(0));
    body.extend([
        I::I32Const(9),
        I::LocalSet(0),
        I::LocalGet(1),
        I::BrIf(0),
        I::End,
        I::I32Const(1),
        I::End,
    ]);
    assert_eq!(ifs_after(&module(2, &body)), 1);
}

/// The instructions of the module's function after the pass, without the
/// last `end`; the module is valid.
fn code_after(wasm: &[u8]) -> Vec<String> {
    let out = ayu::coalesce::coalesce_locals(wasm);
    wasmparser::Validator::new()
        .validate_all(&out)
        .expect("a valid module");
    for p in wasmparser::Parser::new(0).parse_all(&out) {
        if let wasmparser::Payload::CodeSectionEntry(body) = p.unwrap() {
            let mut ops: Vec<String> = body
                .get_operators_reader()
                .unwrap()
                .into_iter()
                .map(|op| format!("{:?}", op.unwrap()))
                .collect();
            ops.pop();
            return ops;
        }
    }
    panic!("no function")
}

#[test]
fn a_write_nothing_reads_is_left_out_with_its_constant() {
    let code = code_after(&module(
        2,
        &[
            I::I32Const(7),
            I::LocalSet(0),
            I::LocalGet(0),
            I::LocalGet(0),
            I::I32Add,
            // The zero a move leaves.
            I::I32Const(0),
            I::LocalSet(0),
            I::End,
        ],
    ));
    assert_eq!(
        code,
        [
            "I32Const { value: 7 }",
            "LocalTee { local_index: 0 }",
            "LocalGet { local_index: 0 }",
            "I32Add",
        ]
    );
}

/// The zero is read when the loop comes around, so it stays.
#[test]
fn a_write_read_around_a_loop_stays() {
    let code = code_after(&module(
        2,
        &[
            I::I32Const(5),
            I::LocalSet(0),
            I::Loop(BlockType::Empty),
            I::LocalGet(0),
            I::LocalSet(1),
            I::I32Const(0),
            I::LocalSet(0),
            I::LocalGet(1),
            I::BrIf(0),
            I::End,
            I::LocalGet(0),
            I::End,
        ],
    ));
    let zero = code.iter().position(|op| op == "I32Const { value: 0 }");
    assert!(
        zero.is_some_and(|i| code[i + 1].starts_with("LocalSet")),
        "{code:?}"
    );
}

/// What follows a `return` goes, with the blocks in it, but not what
/// follows the end of the block the `return` is in.
#[test]
fn what_cannot_run_is_left_out() {
    let code = code_after(&module(
        2,
        &[
            I::I32Const(1),
            I::LocalTee(0),
            I::If(BlockType::Empty),
            I::LocalGet(0),
            I::Return,
            I::Block(BlockType::Empty),
            I::I32Const(9),
            I::LocalSet(1),
            I::End,
            I::Else,
            I::Unreachable,
            I::Nop,
            I::End,
            I::I32Const(3),
            I::End,
        ],
    ));
    assert_eq!(
        code[code.len() - 6..],
        [
            "LocalGet { local_index: 0 }",
            "Return",
            "Else",
            "Unreachable",
            "End",
            "I32Const { value: 3 }"
        ]
    );
}

/// The opposite of `<` is `>=` for integers only: of a float that is not a
/// number neither holds.
#[test]
fn a_comparison_is_turned_around_for_integers_and_not_for_floats() {
    let ints = code_after(&module(
        2,
        &[I::I32Const(1), I::I32Const(2), I::I32LtS, I::I32Eqz, I::End],
    ));
    assert_eq!(ints.last().unwrap(), "I32GeS");
    let floats = code_after(&module(
        2,
        &[
            I::F64Const(f64::NAN.into()),
            I::F64Const(1.0.into()),
            I::F64Lt,
            I::I32Eqz,
            I::End,
        ],
    ));
    assert_eq!(floats[2..], ["F64Lt", "I32Eqz"]);
}

/// `!!x` is `x` where it is tested, and not where it is a value: there it
/// is 0 or 1.
#[test]
fn a_double_negation_goes_only_before_a_test() {
    let value = code_after(&module(2, &[I::I32Const(6), I::I32Eqz, I::I32Eqz, I::End]));
    assert_eq!(value.len(), 3, "{value:?}");
    let test = code_after(&module(
        2,
        &[
            I::I32Const(6),
            I::I32Eqz,
            I::I32Eqz,
            I::If(BlockType::Result(ValType::I32)),
            I::I32Const(1),
            I::Else,
            I::I32Const(2),
            I::End,
            I::End,
        ],
    ));
    assert_eq!(
        test[..2],
        ["I32Const { value: 6 }", "If { blockty: Type(I32) }"]
    );
}

/// [`code_after`], for a page.
fn page_code_after(wasm: &[u8]) -> Vec<String> {
    code_after(&ayu::coalesce::page_code_shortened(wasm))
}

#[test]
fn an_if_on_a_known_value_is_the_branch_taken() {
    // x = 0 - 1; if (x < 0) { 5 } else { 6 }
    let code = page_code_after(&module(
        2,
        &[
            I::I32Const(0),
            I::I32Const(1),
            I::I32Sub,
            I::LocalSet(0),
            I::LocalGet(0),
            I::I32Const(0),
            I::I32LtS,
            I::If(BlockType::Result(ValType::I32)),
            I::I32Const(5),
            I::Else,
            I::I32Const(6),
            I::End,
            I::End,
        ],
    ));
    assert_eq!(
        code,
        [
            "Block { blockty: Type(I32) }",
            "I32Const { value: 5 }",
            "End"
        ]
    );
}

/// What traps when it runs still does.
#[test]
fn a_division_of_constants_is_left_to_trap() {
    let code = page_code_after(&module(
        2,
        &[I::I32Const(1), I::I32Const(0), I::I32DivS, I::End],
    ));
    assert_eq!(code.len(), 3, "{code:?}");
}

/// Programs made at random give the same before the pass and after: blocks,
/// loops and `if`s in each other, left early, writing the same few locals
/// with constants, copies and sums.
#[test]
fn programs_made_at_random_do_the_same_after_it() {
    const LOCALS: u32 = 4;
    const FUNCTIONS: usize = 3000;
    struct Made {
        seed: u64,
        code: Vec<I<'static>>,
        /// Locals that count the rounds of the loops, one each.
        rounds: u32,
    }
    impl Made {
        fn below(&mut self, n: u64) -> u64 {
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 7;
            self.seed ^= self.seed << 17;
            (self.seed >> 11) % n
        }
        fn local(&mut self) -> u32 {
            // The first is the parameter, whose value is not known.
            self.below(u64::from(LOCALS) + 1) as u32
        }
        fn value(&mut self, depth: u32) {
            match self.below(if depth == 0 { 2 } else { 5 }) {
                0 => {
                    let c = [0, 1, -1, 7, 100_000][self.below(5) as usize];
                    self.code.push(I::I32Const(c));
                }
                1 => {
                    let x = self.local();
                    self.code.push(I::LocalGet(x));
                }
                2 => {
                    self.value(depth - 1);
                    self.code.push(I::I32Eqz);
                }
                _ => {
                    self.value(depth - 1);
                    self.value(depth - 1);
                    let op = match self.below(8) {
                        0 => I::I32Add,
                        1 => I::I32Sub,
                        2 => I::I32Mul,
                        3 => I::I32Eq,
                        4 => I::I32LtS,
                        5 => I::I32GeU,
                        6 => I::I32ShrU,
                        _ => I::I32Xor,
                    };
                    self.code.push(op);
                }
            }
        }
        /// Some statements, inside `open` blocks that may be left early.
        fn body(&mut self, depth: u32, open: &mut Vec<bool>) {
            for _ in 0..1 + self.below(4) {
                match self.below(if depth == 0 { 4 } else { 9 }) {
                    0..=2 => {
                        self.value(2);
                        let x = self.local();
                        self.code.push(I::LocalSet(x));
                    }
                    3 => {
                        // Leaves a block or an `if`, never back to a loop.
                        let out = self.below(open.len() as u64 + 1) as usize;
                        if out < open.len() && open[open.len() - 1 - out] {
                            self.value(1);
                            self.code.push(I::BrIf(out as u32));
                        }
                    }
                    4 | 5 => {
                        self.value(1);
                        self.code.push(I::If(BlockType::Empty));
                        open.push(true);
                        self.body(depth - 1, open);
                        if self.below(2) == 0 {
                            self.code.push(I::Else);
                            self.body(depth - 1, open);
                        }
                        open.pop();
                        self.code.push(I::End);
                    }
                    6 => {
                        self.code.push(I::Block(BlockType::Empty));
                        open.push(true);
                        self.body(depth - 1, open);
                        open.pop();
                        self.code.push(I::End);
                    }
                    _ => {
                        // Up to three rounds.
                        let n = LOCALS + 1 + self.rounds;
                        self.rounds += 1;
                        self.code.extend([
                            I::I32Const(0),
                            I::LocalSet(n),
                            I::Loop(BlockType::Empty),
                        ]);
                        open.push(false);
                        self.body(depth - 1, open);
                        self.code.extend([
                            I::LocalGet(n),
                            I::I32Const(1),
                            I::I32Add,
                            I::LocalTee(n),
                            I::I32Const(3),
                            I::I32LtS,
                            I::BrIf(0),
                            I::End,
                        ]);
                        open.pop();
                    }
                }
            }
        }
    }

    let mut types = TypeSection::new();
    types.ty().function([ValType::I32], [ValType::I32]);
    let (mut funcs, mut exports, mut code) = (
        FunctionSection::new(),
        wasm_encoder::ExportSection::new(),
        CodeSection::new(),
    );
    for k in 0..FUNCTIONS {
        let mut made = Made {
            seed: 0x9e37_79b9_7f4a_7c15 ^ (k as u64 + 1).wrapping_mul(0x2545_f491_4f6c_dd1d),
            code: Vec::new(),
            rounds: 0,
        };
        made.body(3, &mut Vec::new());
        // Every local counts in the result.
        made.code.push(I::LocalGet(0));
        for x in 1..=LOCALS {
            made.code
                .extend([I::I32Const(31), I::I32Mul, I::LocalGet(x), I::I32Add]);
        }
        made.code.push(I::End);
        let mut f = Function::new([(LOCALS + made.rounds, ValType::I32)]);
        for i in &made.code {
            f.instruction(i);
        }
        funcs.function(0);
        exports.export(&format!("f{k}"), wasm_encoder::ExportKind::Func, k as u32);
        code.function(&f);
    }
    let mut m = Module::new();
    m.section(&types)
        .section(&funcs)
        .section(&exports)
        .section(&code);
    let before = m.finish();
    let after = ayu::coalesce::coalesce_locals(&before);
    // A page's code goes through both, one after the other.
    let page = ayu::coalesce::page_code_shortened(&after);
    assert!(after.len() < before.len() && page.len() < after.len());

    use greent_wasmtime::wasmtime;
    // Without Cranelift's optimizer, which fails on about one in 8,000 of
    // these programs, before the pass as after it.
    let mut config = wasmtime::Config::new();
    config.cranelift_opt_level(wasmtime::OptLevel::None);
    let engine = wasmtime::Engine::new(&config).unwrap();
    let run = |wasm: &[u8]| -> Vec<i32> {
        let module = wasmtime::Module::new(&engine, wasm).expect("a valid module");
        let mut store = wasmtime::Store::new(&engine, ());
        let instance = wasmtime::Instance::new(&mut store, &module, &[]).unwrap();
        (0..FUNCTIONS)
            .flat_map(|k| {
                let f = instance
                    .get_typed_func::<i32, i32>(&mut store, &format!("f{k}"))
                    .unwrap();
                [0, 1, -5].map(|x| f.call(&mut store, x).unwrap())
            })
            .collect()
    };
    let want = run(&before);
    for (pass, wasm) in [("every module", &after), ("a page", &page)] {
        for (i, (want, got)) in want.iter().zip(run(wasm)).enumerate() {
            let x = [0, 1, -5][i % 3];
            assert_eq!(
                *want,
                got,
                "f{} given {x}, after the pass for {pass}",
                i / 3
            );
        }
    }
}
