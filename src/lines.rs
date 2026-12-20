//! Which line of Ayu each instruction of a module is from, for `ayu run`'s
//! sampling profile.
//!
//! The code generator, asked to ([`crate::codegen::Options::lines`]), marks
//! where the code of another line starts: a `nop`, then a constant that is
//! dropped, whose value is the line's number in the `ayu:lines` section. A
//! mark is no machine code: of `bench`'s `routes`, 4 of 350 functions are of
//! another size with the marks, by 28 bytes at most. No other code has a `nop`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use wasm_encoder::InstructionSink;

pub const SECTION: &str = "ayu:lines";

/// The file of a line of the prelude, whose lines are those of
/// [`crate::PRELUDE`].
pub const PRELUDE_FILE: u32 = u32::MAX;

/// A line of a source file ([`crate::error::Span::file`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Line {
    pub file: u32,
    pub line: u32,
}

/// The lines marked so far, and the one the code being written is from.
///
/// The body of a call that is expanded in place has lines of its own, each
/// with the line of the call, so that a profile can say both.
#[derive(Default)]
pub struct Marks {
    lines: RefCell<Vec<(Line, u32)>>,
    ids: RefCell<HashMap<(Line, u32), u32>>,
    /// The number of the line the code is from, from 1; 0 for none yet.
    at: Cell<u32>,
    /// The line of the call being expanded, or 0.
    call: Cell<u32>,
    /// Whether the function is the prelude's, whose spans do not say so.
    prelude: Cell<bool>,
}

impl Marks {
    /// A function's code starts: at its own line, which what it does before
    /// and after its body has too, such as freeing its variables.
    pub fn function(&self, s: &mut InstructionSink<'_>, prelude: bool, span: crate::error::Span) {
        self.at.set(0);
        self.call.set(0);
        self.prelude.set(prelude);
        self.enter(s, span);
    }

    /// Runs `body`, which writes the body of a call expanded here.
    pub fn expanded(&self, prelude: bool, body: impl FnOnce()) {
        let call = self.call.replace(self.at.get());
        let outer = self.prelude.replace(prelude);
        body();
        self.call.set(call);
        self.prelude.set(outer);
    }

    /// Code from `span` starts here. Gives what [`Marks::leave`] goes back to.
    pub fn enter(&self, s: &mut InstructionSink<'_>, span: crate::error::Span) -> u32 {
        let before = self.at.get();
        if span.line == 0 {
            return before;
        }
        let file = if self.prelude.get() {
            PRELUDE_FILE
        } else {
            span.file
        };
        let key = (
            Line {
                file,
                line: span.line as u32,
            },
            self.call.get(),
        );
        let id = *self.ids.borrow_mut().entry(key).or_insert_with(|| {
            let mut lines = self.lines.borrow_mut();
            lines.push(key);
            lines.len() as u32
        });
        self.go(s, id);
        before
    }

    /// The code around goes on.
    pub fn leave(&self, s: &mut InstructionSink<'_>, before: u32) {
        self.go(s, before);
    }

    fn go(&self, s: &mut InstructionSink<'_>, id: u32) {
        if self.at.replace(id) != id && id != 0 {
            s.nop().i32_const(id as i32).drop();
        }
    }

    /// A line for each number: the file, the line, and the number of the
    /// call it is expanded in.
    pub fn section(&self) -> Vec<u8> {
        self.lines
            .borrow()
            .iter()
            .map(|(l, call)| format!("{}\t{}\t{call}\n", l.file, l.line))
            .collect::<String>()
            .into_bytes()
    }
}

/// The lines of a module's code, by offset in the module.
pub struct Lines {
    /// Where each run of instructions starts, sorted, and its line's number.
    starts: Vec<(u32, u32)>,
    lines: Vec<(Line, u32)>,
}

impl Lines {
    pub fn of_module(wasm: &[u8]) -> Option<Lines> {
        let mut starts = Vec::new();
        let mut lines = None;
        for payload in wasmparser::Parser::new(0).parse_all(wasm) {
            match payload.ok()? {
                wasmparser::Payload::CodeSectionEntry(body) => {
                    // What is before a function's first mark has no line.
                    starts.push((body.range().start as u32, 0));
                    let mut ops = body.get_operators_reader().ok()?;
                    while !ops.eof() {
                        let (op, at) = ops.read_with_offset().ok()?;
                        if matches!(op, wasmparser::Operator::Nop)
                            && let wasmparser::Operator::I32Const { value } = ops.read().ok()?
                        {
                            starts.push((at as u32, value as u32));
                        }
                    }
                }
                wasmparser::Payload::CustomSection(c) if c.name() == SECTION => {
                    let line = |l: &str| {
                        let mut n = l.split('\t').map(|n| n.parse::<u32>().ok());
                        let (file, line, call) = (n.next()??, n.next()??, n.next()??);
                        Some((Line { file, line }, call))
                    };
                    let text = std::str::from_utf8(c.data()).ok()?;
                    lines = Some(text.lines().map(line).collect::<Option<_>>()?);
                }
                _ => {}
            }
        }
        Some(Lines {
            starts,
            lines: lines?,
        })
    }

    /// The lines of the instruction at `offset` in the module: its own, then
    /// those of the calls it is expanded in, the innermost first.
    pub fn at(&self, offset: u32) -> Vec<Line> {
        let i = self.starts.partition_point(|(at, _)| *at <= offset);
        let mut id = i.checked_sub(1).map_or(0, |i| self.starts[i].1);
        let mut found = Vec::new();
        // A call's number is smaller than those of the lines in it.
        while let Some(&(line, call)) = (id as usize).checked_sub(1).and_then(|i| self.lines.get(i))
        {
            found.push(line);
            id = if call < id { call } else { 0 };
        }
        found
    }
}
