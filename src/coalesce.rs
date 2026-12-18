//! Locals that are never live at once become one local, in each function of
//! a finished module.
//!
//! Code generation takes a new local for each value it keeps, so a large
//! function has hundreds, most of them live for a few instructions. Once
//! they share locals, the same sequences of instructions name the same
//! locals and repeat byte for byte, and the most used locals have indices
//! under 128, one byte each: a page's module compresses to two thirds of
//! what it did. What the code does is unchanged: a local is only given to
//! another whose value is no longer read.
//!
//! The pass works on each function's body as it is encoded: where each
//! local is live (read later before it is written) is worked out over the
//! body's control flow; two locals of one type that are not live where the
//! other is written share a local. A local not yet written holds zero, the
//! same for each local that shares it, so that needs nothing more. A
//! function with exception handling (where a branch may come from any call)
//! is left as it is, as is one too large to work out cheaply.
//!
//! First, the tests the code makes before it drops what a local owns
//! (`local.get x; if ... end`) are left out where the local holds zero for
//! certain, worked out over the same control flow: a function drops all it
//! may own at each `return`, and on most ways there most of its locals have
//! not been written yet, or were moved from and zeroed.
//!
//! For a page, whose size counts most ([`page_code_shortened`]), a local whose
//! value is known where it is read is also read as that constant, what is
//! worked out from constants alone is the result, and of an `if` on a constant
//! only the branch taken stays. Elsewhere that is left to the host's compiler.
//!
//! Last, what does nothing is left out, and short sequences become shorter
//! ones that do the same: what follows a `return` or a trap and cannot run,
//! a constant or a local written where nothing reads it (the zero left by a
//! move), a write read back at once (`local.tee`), and a test of a test
//! (`i32.lt_s; i32.eqz` is `i32.ge_s`).

use wasm_encoder::reencode::{Reencode, RoundtripReencoder};
use wasmparser::{FunctionBody, Operator, Parser, Payload, ValType};

/// Bits of liveness (instructions × locals) above which a function is
/// left as it is.
const MAX_BITS: usize = 1 << 27;

/// `module` with the locals of each function coalesced; `module` itself if
/// it cannot be read (the pass changes nothing it does not understand).
pub fn coalesce_locals(module: &[u8]) -> Vec<u8> {
    rewrite(module, false).unwrap_or_else(|| module.to_vec())
}

/// [`coalesce_locals`], with what is known before the program runs worked
/// out first ([`constants_known`]).
pub fn page_code_shortened(module: &[u8]) -> Vec<u8> {
    rewrite(module, true).unwrap_or_else(|| module.to_vec())
}

fn rewrite(module: &[u8], constants: bool) -> Option<Vec<u8>> {
    let mut out = wasm_encoder::Module::new();
    // The parameters of each function type, and the type of each function
    // defined here.
    let mut type_params: Vec<usize> = Vec::new();
    let mut func_types: Vec<u32> = Vec::new();
    let mut code: Option<wasm_encoder::CodeSection> = None;
    let mut body_at = 0usize;
    for payload in Parser::new(0).parse_all(module) {
        let payload = payload.ok()?;
        match &payload {
            Payload::TypeSection(r) => {
                for group in r.clone() {
                    for sub in group.ok()?.into_types() {
                        type_params.push(match &sub.composite_type.inner {
                            wasmparser::CompositeInnerType::Func(f) => f.params().len(),
                            _ => 0,
                        });
                    }
                }
            }
            Payload::FunctionSection(r) => {
                for t in r.clone() {
                    func_types.push(t.ok()?);
                }
            }
            Payload::CodeSectionStart { .. } => {
                code = Some(wasm_encoder::CodeSection::new());
                continue;
            }
            Payload::CodeSectionEntry(body) => {
                let params = *type_params.get(*func_types.get(body_at)? as usize)?;
                body_at += 1;
                let section = code.as_mut()?;
                match coalesce(body, params, constants) {
                    Some(f) => section.function(&f),
                    None => {
                        let r = body.range();
                        section.raw(&module[r.start as usize..r.end as usize])
                    }
                };
                // The last body ends the section.
                if body_at == func_types.len() {
                    out.section(code.as_ref()?);
                }
                continue;
            }
            Payload::End(_) | Payload::Version { .. } => continue,
            _ => {}
        }
        let (id, range) = payload.as_section()?;
        out.section(&wasm_encoder::RawSection {
            id,
            data: &module[range.start as usize..range.end as usize],
        });
    }
    Some(out.finish())
}

/// What an instruction does to the locals and where control goes after it.
struct Step {
    /// The local read (`local.get`), or written (`local.set`, `local.tee`),
    /// counted from the first local that is not a parameter.
    uses: Option<usize>,
    defs: Option<usize>,
    /// For a write of what was just read from a local, or written to it
    /// (`local.get y; local.set x`, `local.tee y; local.set x`), `y`: the two hold the same value there.
    copy_of: Option<usize>,
    next: Vec<usize>,
}

fn coalesce(
    body: &FunctionBody<'_>,
    params: usize,
    constants: bool,
) -> Option<wasm_encoder::Function> {
    let mut types: Vec<ValType> = Vec::new();
    for l in body.get_locals_reader().ok()? {
        let (n, t) = l.ok()?;
        for _ in 0..n {
            types.push(t);
        }
    }
    let n = types.len();
    if n < 2 {
        return None;
    }
    let mut ops: Vec<Operator<'_>> = Vec::with_capacity(64);
    for op in body.get_operators_reader().ok()? {
        ops.push(op.ok()?);
    }
    let mut ops = reachable(ops);
    if constants {
        ops = reachable(constants_known(ops, &types, params)?);
    }
    let len = ops.len();
    if len.saturating_mul(n) > MAX_BITS || n > 1 << 14 {
        return None;
    }
    let local = |i: u32| (i as usize).checked_sub(params);
    let mut steps = {
        let (steps, ends, elses) = flow(&ops, params)?;
        match known_empty_left_out(&ops, &steps, &ends, &elses, params, n) {
            Some(kept) => {
                ops = kept;
                flow(&ops, params)?.0
            }
            None => steps,
        }
    };
    let len = ops.len();
    // Liveness, backwards until nothing changes: what is live before each
    // instruction.
    let words = n.div_ceil(64);
    let mut live_in = vec![0u64; len * words];
    let mut out_buf = vec![0u64; words];
    let mut changed = true;
    while changed {
        changed = false;
        for i in (0..len).rev() {
            out_buf.iter_mut().for_each(|w| *w = 0);
            for &s in &steps[i].next {
                for w in 0..words {
                    out_buf[w] |= live_in[s * words + w];
                }
            }
            if let Some(d) = steps[i].defs {
                out_buf[d / 64] &= !(1 << (d % 64));
            }
            if let Some(u) = steps[i].uses {
                out_buf[u / 64] |= 1 << (u % 64);
            }
            let here = &mut live_in[i * words..(i + 1) * words];
            if here != out_buf.as_slice() {
                here.copy_from_slice(&out_buf);
                changed = true;
            }
        }
    }
    // Writes that nothing reads, with the constant or the local written; and
    // a write read back at once and never again, which leaves the value where
    // it is.
    let mut skip = vec![false; len];
    for i in 1..len {
        let Some(x) = steps[i].defs else { continue };
        let read_after = |at: usize| {
            steps[at]
                .next
                .iter()
                .any(|&s| live_in[s * words + x / 64] >> (x % 64) & 1 == 1)
        };
        if matches!(ops[i], Operator::LocalTee { .. }) {
            if !read_after(i) {
                steps[i].defs = None;
                skip[i] = true;
            }
        } else if !read_after(i) {
            if !skip[i - 1]
                && matches!(
                    ops[i - 1],
                    Operator::LocalGet { .. }
                        | Operator::I32Const { .. }
                        | Operator::I64Const { .. }
                        | Operator::F32Const { .. }
                        | Operator::F64Const { .. }
                )
            {
                steps[i - 1].uses = None;
                steps[i].defs = None;
                skip[i - 1] = true;
                skip[i] = true;
            }
        } else if i + 1 < len && steps[i + 1].uses == Some(x) && !read_after(i + 1) {
            steps[i].defs = None;
            steps[i + 1].uses = None;
            skip[i] = true;
            skip[i + 1] = true;
        }
    }
    // A local written interferes with every other live after the write.
    let mut adj = vec![0u64; n * words];
    let mut used = vec![0u32; n];
    for step in &steps {
        if let Some(u) = step.uses {
            used[u] += 1;
        }
        let Some(d) = step.defs else { continue };
        used[d] += 1;
        out_buf.iter_mut().for_each(|w| *w = 0);
        for &s in &step.next {
            for w in 0..words {
                out_buf[w] |= live_in[s * words + w];
            }
        }
        for (w, &word) in out_buf.iter().enumerate() {
            let mut bits = word;
            while bits != 0 {
                let b = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let y = w * 64 + b;
                // (A copy and what it copies hold the same value.)
                if y != d && y < n && step.copy_of != Some(y) {
                    adj[d * words + y / 64] |= 1 << (y % 64);
                    adj[y * words + d / 64] |= 1 << (d % 64);
                }
            }
        }
    }
    // Each local, in order of first use, takes the first shared local of
    // its type that none of those already in it interferes with.
    // A copy takes, if it can, the local of what it copies (or of a copy
    // of it), so that the copy is no longer there.
    let mut copies: Vec<Vec<usize>> = vec![Vec::new(); n];
    for s in &steps {
        if let (Some(x), Some(y)) = (s.defs, s.copy_of)
            && x != y
        {
            copies[x].push(y);
            copies[y].push(x);
        }
    }
    let mut colors: Vec<(ValType, Vec<u64>, u32)> = Vec::new();
    let mut color_of = vec![usize::MAX; n];
    for s in &steps {
        for x in s.uses.iter().chain(s.defs.iter()) {
            if color_of[*x] == usize::MAX {
                let row = &adj[*x * words..(*x + 1) * words];
                let fits = |c: usize| {
                    let (t, members, _) = &colors[c];
                    *t == types[*x] && members.iter().zip(row).all(|(m, a)| m & a == 0)
                };
                let found = copies[*x]
                    .iter()
                    .map(|y| color_of[*y])
                    .find(|c| *c != usize::MAX && fits(*c))
                    .or_else(|| (0..colors.len()).find(|c| fits(*c)));
                let c = match found {
                    Some(c) => c,
                    None => {
                        colors.push((types[*x], vec![0u64; words], 0));
                        colors.len() - 1
                    }
                };
                colors[c].1[*x / 64] |= 1 << (*x % 64);
                colors[c].2 += used[*x];
                color_of[*x] = c;
            }
        }
    }
    // The most used first, so that they have indices of one byte; when all
    // fit in one byte, by type, so that they are declared in few groups.
    let mut by: Vec<usize> = (0..colors.len()).collect();
    if params + colors.len() <= 128 {
        by.sort_by_key(|c| {
            (
                val_type_order(colors[*c].0),
                std::cmp::Reverse(colors[*c].2),
            )
        });
    } else {
        by.sort_by_key(|c| std::cmp::Reverse(colors[*c].2));
    }
    let mut index_of = vec![0u32; colors.len()];
    for (k, c) in by.iter().enumerate() {
        index_of[*c] = (params + k) as u32;
    }
    let mut decls: Vec<(u32, wasm_encoder::ValType)> = Vec::new();
    for c in &by {
        let t = RoundtripReencoder.val_type(colors[*c].0).ok()?;
        match decls.last_mut() {
            Some((k, last)) if *last == t => *k += 1,
            _ => decls.push((1, t)),
        }
    }
    let map = |i: u32| -> u32 {
        match local(i) {
            Some(x) => index_of[color_of[x]],
            None => i,
        }
    };
    let mut f = wasm_encoder::Function::new(decls);
    let mut kept: Vec<Operator<'_>> = Vec::with_capacity(ops.len());
    for (op, skipped) in ops.into_iter().zip(skip) {
        if skipped {
            continue;
        }
        let op = match op {
            Operator::LocalGet { local_index } => Operator::LocalGet {
                local_index: map(local_index),
            },
            Operator::LocalSet { local_index } => Operator::LocalSet {
                local_index: map(local_index),
            },
            Operator::LocalTee { local_index } => Operator::LocalTee {
                local_index: map(local_index),
            },
            op => op,
        };
        push(&mut kept, op);
    }
    for op in kept {
        f.instruction(&RoundtripReencoder.instruction(op).ok()?);
    }
    Some(f)
}

/// A constant a local holds.
#[derive(Clone, Copy, PartialEq)]
enum Const {
    I32(i32),
    I64(i64),
}

impl Const {
    fn of(op: &Operator<'_>) -> Option<Const> {
        match op {
            Operator::I32Const { value } => Some(Const::I32(*value)),
            Operator::I64Const { value } => Some(Const::I64(*value)),
            _ => None,
        }
    }

    fn op(self) -> Operator<'static> {
        match self {
            Const::I32(value) => Operator::I32Const { value },
            Const::I64(value) => Operator::I64Const { value },
        }
    }

    /// Whether it takes no more bytes to write than `local.get` does.
    fn short(self) -> bool {
        let value = match self {
            Const::I32(v) => i64::from(v),
            Const::I64(v) => v,
        };
        (-64..64).contains(&value)
    }
}

/// `ops` with each read of a local that holds a known, short constant there
/// as that constant, and what follows from it worked out: arithmetic on
/// constants, and an `if` or `br_if` on one. `None` if it has exception
/// handling.
///
/// It goes through the code once. Where ways meet, at the end of a block, a
/// local keeps what it held before the block if nothing in the block writes
/// it, and is unknown otherwise; the same at the start of a loop, for what
/// the loop writes.
fn constants_known<'a>(
    ops: Vec<Operator<'a>>,
    types: &[ValType],
    params: usize,
) -> Option<Vec<Operator<'a>>> {
    struct Frame {
        /// What each local written in the block held before it, in order.
        before: Vec<(usize, Option<Const>)>,
        /// Where an `if` on a constant goes on after its `then` branch: past
        /// the `else` branch, at the `end`.
        taken: bool,
    }
    let len = ops.len();
    let mut ends = vec![usize::MAX; len];
    let mut elses = vec![usize::MAX; len];
    let mut open: Vec<usize> = Vec::new();
    for (i, op) in ops.iter().enumerate() {
        match op {
            Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => open.push(i),
            Operator::Else => elses[*open.last()?] = i,
            Operator::End => {
                if let Some(start) = open.pop() {
                    ends[start] = i;
                }
            }
            Operator::Try { .. } | Operator::TryTable { .. } => return None,
            _ => {}
        }
    }
    // A local starts at zero; a parameter at what it is given.
    let mut known: Vec<Option<Const>> = vec![None; params];
    known.extend(types.iter().map(|t| match t {
        ValType::I32 => Some(Const::I32(0)),
        ValType::I64 => Some(Const::I64(0)),
        _ => None,
    }));
    let mut frames: Vec<Frame> = Vec::new();
    let mut out: Vec<Operator<'a>> = Vec::with_capacity(len);
    let write = |known: &mut Vec<Option<Const>>, frames: &mut Vec<Frame>, x: usize, to| {
        if let Some(f) = frames.last_mut() {
            f.before.push((x, known[x]));
        }
        known[x] = to;
    };
    let mut i = 0;
    while i < len {
        let op = ops[i].clone();
        match op {
            Operator::LocalGet { local_index } => match known[local_index as usize] {
                Some(c) if c.short() => push_worked_out(&mut out, c.op()),
                _ => push_worked_out(&mut out, op),
            },
            Operator::LocalSet { local_index } | Operator::LocalTee { local_index } => {
                let to = out.last().and_then(Const::of);
                write(&mut known, &mut frames, local_index as usize, to);
                // (Not `push_worked_out`: the constant stays where liveness looks for it.)
                out.push(op);
            }
            Operator::Block { .. } => {
                frames.push(Frame {
                    before: Vec::new(),
                    taken: false,
                });
                out.push(op);
            }
            Operator::Loop { .. } => {
                for inner in &ops[i..*ends.get(i).filter(|e| **e != usize::MAX)?] {
                    if let Operator::LocalSet { local_index } | Operator::LocalTee { local_index } =
                        inner
                    {
                        write(&mut known, &mut frames, *local_index as usize, None);
                    }
                }
                frames.push(Frame {
                    before: Vec::new(),
                    taken: false,
                });
                out.push(op);
            }
            Operator::If { blockty } => {
                let end = ends[i];
                if end == usize::MAX {
                    return None;
                }
                let on = match out.last() {
                    Some(Operator::I32Const { value }) => Some(*value != 0),
                    _ => None,
                };
                let Some(on) = on else {
                    frames.push(Frame {
                        before: Vec::new(),
                        taken: false,
                    });
                    push_worked_out(&mut out, op);
                    i += 1;
                    continue;
                };
                out.pop();
                if !on && elses[i] == usize::MAX {
                    // Nothing runs.
                    i = end + 1;
                    continue;
                }
                // The branch taken, in a block: what leaves the `if` from
                // within it still does.
                out.push(Operator::Block { blockty });
                frames.push(Frame {
                    before: Vec::new(),
                    taken: on,
                });
                if !on {
                    i = elses[i] + 1;
                    continue;
                }
            }
            Operator::Else => {
                let frame = frames.last_mut()?;
                if frame.taken {
                    let mut depth = 0;
                    while depth > 0 || !matches!(ops.get(i + 1)?, Operator::End) {
                        i += 1;
                        match ops[i] {
                            Operator::Block { .. }
                            | Operator::Loop { .. }
                            | Operator::If { .. } => depth += 1,
                            Operator::End => depth -= 1,
                            _ => {}
                        }
                    }
                } else {
                    // The other branch starts from what held before the `if`.
                    for (x, was) in frame.before.iter().rev() {
                        known[*x] = *was;
                    }
                    out.push(op);
                }
            }
            Operator::End => {
                if let Some(frame) = frames.pop() {
                    // (What it held before, for the block around this one.)
                    for (x, was) in frame.before.iter().rev() {
                        known[*x] = *was;
                    }
                    for (x, _) in &frame.before {
                        write(&mut known, &mut frames, *x, None);
                    }
                }
                out.push(op);
            }
            Operator::BrIf { relative_depth } => match out.last() {
                Some(Operator::I32Const { value }) => {
                    let goes = *value != 0;
                    out.pop();
                    if goes {
                        out.push(Operator::Br { relative_depth });
                    }
                }
                _ => push_worked_out(&mut out, op),
            },
            op => push_worked_out(&mut out, op),
        }
        i += 1;
    }
    Some(out)
}

/// What `op` makes of the constants `a` and `b`, if it is worked out here:
/// nothing that can trap.
fn worked_out(a: Const, b: Const, op: &Operator<'_>) -> Option<Const> {
    let test = |b: bool| Some(Const::I32(i32::from(b)));
    match (a, b) {
        (Const::I32(a), Const::I32(b)) => {
            let (ua, ub) = (a as u32, b as u32);
            let value = match op {
                Operator::I32Add => a.wrapping_add(b),
                Operator::I32Sub => a.wrapping_sub(b),
                Operator::I32Mul => a.wrapping_mul(b),
                Operator::I32And => a & b,
                Operator::I32Or => a | b,
                Operator::I32Xor => a ^ b,
                Operator::I32Shl => a.wrapping_shl(ub),
                Operator::I32ShrS => a.wrapping_shr(ub),
                Operator::I32ShrU => ua.wrapping_shr(ub) as i32,
                Operator::I32Eq => return test(a == b),
                Operator::I32Ne => return test(a != b),
                Operator::I32LtS => return test(a < b),
                Operator::I32LeS => return test(a <= b),
                Operator::I32GtS => return test(a > b),
                Operator::I32GeS => return test(a >= b),
                Operator::I32LtU => return test(ua < ub),
                Operator::I32LeU => return test(ua <= ub),
                Operator::I32GtU => return test(ua > ub),
                Operator::I32GeU => return test(ua >= ub),
                _ => return None,
            };
            Some(Const::I32(value))
        }
        (Const::I64(a), Const::I64(b)) => {
            let (ua, ub) = (a as u64, b as u64);
            let value = match op {
                Operator::I64Add => a.wrapping_add(b),
                Operator::I64Sub => a.wrapping_sub(b),
                Operator::I64Mul => a.wrapping_mul(b),
                Operator::I64And => a & b,
                Operator::I64Or => a | b,
                Operator::I64Xor => a ^ b,
                Operator::I64Shl => a.wrapping_shl(b as u32),
                Operator::I64ShrS => a.wrapping_shr(b as u32),
                Operator::I64ShrU => ua.wrapping_shr(b as u32) as i64,
                Operator::I64Eq => return test(a == b),
                Operator::I64Ne => return test(a != b),
                Operator::I64LtS => return test(a < b),
                Operator::I64LeS => return test(a <= b),
                Operator::I64GtS => return test(a > b),
                Operator::I64GeS => return test(a >= b),
                Operator::I64LtU => return test(ua < ub),
                Operator::I64LeU => return test(ua <= ub),
                Operator::I64GtU => return test(ua > ub),
                Operator::I64GeU => return test(ua >= ub),
                _ => return None,
            };
            Some(Const::I64(value))
        }
        _ => None,
    }
}

/// `ops` without what cannot run: after a branch that is always taken, a
/// `return` or a trap, up to the end of the block it is in.
fn reachable(ops: Vec<Operator<'_>>) -> Vec<Operator<'_>> {
    // How many blocks are open within what cannot run, if in it.
    let mut dead: Option<u32> = None;
    let mut out = Vec::with_capacity(ops.len());
    for op in ops {
        if let Some(depth) = &mut dead {
            match op {
                Operator::Block { .. }
                | Operator::Loop { .. }
                | Operator::If { .. }
                | Operator::Try { .. }
                | Operator::TryTable { .. } => *depth += 1,
                Operator::End if *depth > 0 => *depth -= 1,
                Operator::End | Operator::Else if *depth == 0 => {
                    dead = None;
                    out.push(op);
                }
                _ => {}
            }
            continue;
        }
        if matches!(
            op,
            Operator::Br { .. }
                | Operator::BrTable { .. }
                | Operator::Return
                | Operator::Unreachable
                | Operator::ReturnCall { .. }
                | Operator::ReturnCallIndirect { .. }
        ) {
            dead = Some(0);
        }
        out.push(op);
    }
    out
}

/// Adds `op` to `out`, or the constant it makes of those that `out` ends
/// with.
fn push_worked_out<'a>(out: &mut Vec<Operator<'a>>, op: Operator<'a>) {
    if let [.., a, b] = out.as_slice()
        && let (Some(a), Some(b)) = (Const::of(a), Const::of(b))
        && let Some(c) = worked_out(a, b, &op)
    {
        out.truncate(out.len() - 2);
        out.push(c.op());
        return;
    }
    let one = match (out.last().and_then(Const::of), &op) {
        (Some(Const::I32(a)), Operator::I32Eqz) => Some(Const::I32(i32::from(a == 0))),
        (Some(Const::I64(a)), Operator::I64Eqz) => Some(Const::I32(i32::from(a == 0))),
        (Some(Const::I64(a)), Operator::I32WrapI64) => Some(Const::I32(a as i32)),
        (Some(Const::I32(a)), Operator::I64ExtendI32S) => Some(Const::I64(i64::from(a))),
        (Some(Const::I32(a)), Operator::I64ExtendI32U) => Some(Const::I64(i64::from(a as u32))),
        _ => None,
    };
    if let Some(c) = one {
        out.pop();
        out.push(c.op());
        return;
    }
    push(out, op);
}

/// Adds `op` to `out`, or what does the same as the last of `out` and `op`
/// in fewer instructions. (Those two run one after the other: where control
/// may come in between there is an `end`, an `else` or a `loop`.)
fn push<'a>(out: &mut Vec<Operator<'a>>, op: Operator<'a>) {
    let op = match (out.last(), op) {
        // A copy of a local to itself.
        (Some(Operator::LocalGet { local_index: x }), Operator::LocalSet { local_index: y })
            if *x == y =>
        {
            out.pop();
            return;
        }
        (Some(Operator::LocalGet { local_index: x }), Operator::LocalTee { local_index: y })
            if *x == y =>
        {
            return;
        }
        // A value written twice to one local.
        (
            Some(Operator::LocalTee { local_index: x }),
            op @ (Operator::LocalSet { local_index: y } | Operator::LocalTee { local_index: y }),
        ) if *x == y => {
            out.pop();
            op
        }
        // A write read back.
        (Some(Operator::LocalSet { local_index: x }), Operator::LocalGet { local_index: y })
            if *x == y =>
        {
            out.pop();
            return push(out, Operator::LocalTee { local_index: y });
        }
        (Some(Operator::I32Const { value: 0 }), Operator::I32Eq) => {
            out.pop();
            return push(out, Operator::I32Eqz);
        }
        (Some(Operator::I64Const { value: 0 }), Operator::I64Eq) => {
            out.pop();
            Operator::I64Eqz
        }
        (Some(last), Operator::I32Eqz) => match opposite(last) {
            Some(op) => {
                out.pop();
                op
            }
            None => Operator::I32Eqz,
        },
        // A test asks only whether it is zero.
        (Some(Operator::I32Eqz), op @ (Operator::If { .. } | Operator::BrIf { .. }))
            if matches!(out.iter().rev().nth(1), Some(Operator::I32Eqz)) =>
        {
            out.truncate(out.len() - 2);
            op
        }
        (_, op) => op,
    };
    out.push(op);
}

/// The comparison that holds where `op` does not. (Not of floats: no
/// comparison holds of a NaN but `ne`, so only `eq` and `ne` have one.)
fn opposite(op: &Operator<'_>) -> Option<Operator<'static>> {
    Some(match op {
        Operator::I32Eq => Operator::I32Ne,
        Operator::I32Ne => Operator::I32Eq,
        Operator::I32LtS => Operator::I32GeS,
        Operator::I32GeS => Operator::I32LtS,
        Operator::I32GtS => Operator::I32LeS,
        Operator::I32LeS => Operator::I32GtS,
        Operator::I32LtU => Operator::I32GeU,
        Operator::I32GeU => Operator::I32LtU,
        Operator::I32GtU => Operator::I32LeU,
        Operator::I32LeU => Operator::I32GtU,
        Operator::I64Eq => Operator::I64Ne,
        Operator::I64Ne => Operator::I64Eq,
        Operator::I64LtS => Operator::I64GeS,
        Operator::I64GeS => Operator::I64LtS,
        Operator::I64GtS => Operator::I64LeS,
        Operator::I64LeS => Operator::I64GtS,
        Operator::I64LtU => Operator::I64GeU,
        Operator::I64GeU => Operator::I64LtU,
        Operator::I64GtU => Operator::I64LeU,
        Operator::I64LeU => Operator::I64GtU,
        Operator::F32Eq => Operator::F32Ne,
        Operator::F32Ne => Operator::F32Eq,
        Operator::F64Eq => Operator::F64Ne,
        Operator::F64Ne => Operator::F64Eq,
        _ => return None,
    })
}

/// Where control goes after each instruction of `ops`, what it reads and
/// writes; and where each `if` and block ends (`usize::MAX` for none) and
/// each `if`'s `else` is.
#[allow(clippy::type_complexity)]
fn flow(ops: &[Operator<'_>], params: usize) -> Option<(Vec<Step>, Vec<usize>, Vec<usize>)> {
    let len = ops.len();
    let local = |i: u32| (i as usize).checked_sub(params);
    // The control frames open at each instruction: where each starts, and
    // whether it is a loop; and where each `if`, `else` and block ends.
    let mut steps: Vec<Step> = Vec::with_capacity(len);
    let mut frames: Vec<(usize, bool)> = vec![(usize::MAX, false)];
    let mut ends: Vec<usize> = vec![usize::MAX; len];
    let mut elses: Vec<usize> = vec![usize::MAX; len];
    {
        let mut open: Vec<usize> = Vec::new();
        for (i, op) in ops.iter().enumerate() {
            match op {
                Operator::Block { .. } | Operator::Loop { .. } | Operator::If { .. } => {
                    open.push(i)
                }
                Operator::Else => elses[*open.last()?] = i,
                Operator::End => {
                    if let Some(s) = open.pop() {
                        ends[s] = i;
                    }
                }
                _ => {}
            }
        }
    }
    // Where a branch to the frame `depth` out goes: the start of a loop,
    // the end of anything else (the function's: nowhere).
    let target = |frames: &Vec<(usize, bool)>, depth: u32| -> Option<Option<usize>> {
        let (start, is_loop) = *frames.get(frames.len().checked_sub(1 + depth as usize)?)?;
        if start == usize::MAX {
            return Some(None);
        }
        Some(Some(if is_loop { start + 1 } else { ends[start] }))
    };
    for (i, op) in ops.iter().enumerate() {
        let mut next = Vec::new();
        let (mut uses, mut defs, mut copy_of) = (None, None, None);
        let fall = if i + 1 < len { Some(i + 1) } else { None };
        match op {
            Operator::LocalGet { local_index } => {
                uses = local(*local_index);
                next.extend(fall);
            }
            Operator::LocalSet { local_index } | Operator::LocalTee { local_index } => {
                defs = local(*local_index);
                if let Some(
                    Operator::LocalGet { local_index: from }
                    | Operator::LocalTee { local_index: from },
                ) = i.checked_sub(1).map(|p| &ops[p])
                {
                    copy_of = local(*from);
                }
                next.extend(fall);
            }
            Operator::Block { .. } => {
                frames.push((i, false));
                next.extend(fall);
            }
            Operator::Loop { .. } => {
                frames.push((i, true));
                next.extend(fall);
            }
            Operator::If { .. } => {
                frames.push((i, false));
                next.extend(fall);
                // Not taken: the `else` branch, or past the end.
                next.push(if elses[i] != usize::MAX {
                    elses[i] + 1
                } else {
                    ends[i]
                });
            }
            Operator::Else => {
                // The end of the `then` branch: past the end of the `if`.
                let (start, _) = *frames.last()?;
                next.push(ends.get(start).copied().filter(|e| *e != usize::MAX)?);
            }
            Operator::End => {
                frames.pop();
                next.extend(fall);
            }
            Operator::Br { relative_depth } => next.extend(target(&frames, *relative_depth)?),
            Operator::BrIf { relative_depth } => {
                next.extend(fall);
                next.extend(target(&frames, *relative_depth)?);
            }
            Operator::BrTable { targets } => {
                for d in targets.targets() {
                    next.extend(target(&frames, d.ok()?)?);
                }
                next.extend(target(&frames, targets.default())?);
            }
            Operator::Return
            | Operator::Unreachable
            | Operator::Throw { .. }
            | Operator::ReturnCall { .. }
            | Operator::ReturnCallIndirect { .. }
            | Operator::ReturnCallRef { .. } => {}
            // Exception handling, and branches on references: left as is.
            Operator::TryTable { .. }
            | Operator::Try { .. }
            | Operator::Catch { .. }
            | Operator::CatchAll
            | Operator::Delegate { .. }
            | Operator::Rethrow { .. }
            | Operator::ThrowRef
            | Operator::BrOnNull { .. }
            | Operator::BrOnNonNull { .. }
            | Operator::BrOnCast { .. }
            | Operator::BrOnCastFail { .. } => return None,
            _ => next.extend(fall),
        }
        steps.push(Step {
            uses,
            defs,
            copy_of,
            next,
        });
    }
    Some((steps, ends, elses))
}

/// `ops` without each `if` (with no `else`) on a local that holds zero there
/// for certain: the test the code makes before it drops what a local owns,
/// where on every way there the local has not been written, or was moved
/// from (and zeroed). `None` if there is none.
fn known_empty_left_out<'a>(
    ops: &[Operator<'a>],
    steps: &[Step],
    ends: &[usize],
    elses: &[usize],
    params: usize,
    n: usize,
) -> Option<Vec<Operator<'a>>> {
    let len = ops.len();
    let words = n.div_ceil(64);
    let local = |i: u32| (i as usize).checked_sub(params);
    let bit = |set: &[u64], x: usize| set[x / 64] >> (x % 64) & 1 == 1;
    // The locals that hold zero for certain before each instruction, forward
    // until nothing changes: every local starts at zero, and where ways meet
    // a local is zero if it is on each.
    let mut zero = vec![u64::MAX; len * words];
    let mut out = vec![0u64; words];
    let mut changed = true;
    while changed {
        changed = false;
        for i in 0..len {
            out.copy_from_slice(&zero[i * words..(i + 1) * words]);
            if let Some(d) = steps[i].defs {
                // What is written: a zero, or a local that holds one. (The
                // instruction before a write is the only way to it.)
                let zeroed = match i.checked_sub(1).map(|p| &ops[p]) {
                    Some(Operator::I32Const { value: 0 } | Operator::I64Const { value: 0 }) => true,
                    Some(Operator::LocalGet { local_index }) => {
                        local(*local_index).is_some_and(|y| bit(&out, y))
                    }
                    _ => false,
                };
                if zeroed {
                    out[d / 64] |= 1 << (d % 64);
                } else {
                    out[d / 64] &= !(1 << (d % 64));
                }
            }
            for &s in &steps[i].next {
                for w in 0..words {
                    let was = zero[s * words + w];
                    if was & out[w] != was {
                        zero[s * words + w] = was & out[w];
                        changed = true;
                    }
                }
            }
        }
    }
    let mut left_out = vec![false; len];
    let mut any = false;
    let mut i = 0;
    while i + 1 < len {
        if let (
            Operator::LocalGet { local_index },
            Operator::If {
                blockty: wasmparser::BlockType::Empty,
            },
        ) = (&ops[i], &ops[i + 1])
            && elses[i + 1] == usize::MAX
            && let Some(x) = local(*local_index)
            && bit(&zero[i * words..(i + 1) * words], x)
        {
            let end = ends[i + 1];
            if end == usize::MAX {
                return None;
            }
            left_out[i..=end].fill(true);
            any = true;
            i = end + 1;
            continue;
        }
        i += 1;
    }
    if !any {
        return None;
    }
    Some(
        ops.iter()
            .zip(left_out)
            .filter(|(_, out)| !out)
            .map(|(op, _)| op.clone())
            .collect(),
    )
}

fn val_type_order(t: ValType) -> u8 {
    match t {
        ValType::I32 => 0,
        ValType::I64 => 1,
        ValType::F32 => 2,
        ValType::F64 => 3,
        ValType::V128 => 4,
        ValType::Ref(_) => 5,
    }
}
