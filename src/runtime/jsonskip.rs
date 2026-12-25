//! `json_value_end(text, at, depth)` (`ayu:crypto`): where the object or
//! array at `at` of a JSON text ends, checked as std/json's `parse` checks
//! it. std/json calls it for a large value that a derived type skips (a
//! field the type does not have): the reader in Ayu checks such a value
//! byte by byte, and this does it with the processor's vectors.
//!
//! It is simdjson's first pass (Langdale and Lemire, "Parsing Gigabytes of
//! JSON per Second", VLDB Journal 2019, <https://arxiv.org/abs/1902.08318>:
//! finding the escaped bytes, the strings by a carry-less product, and the
//! structural bytes), 64 bytes at a time, followed by a check of the
//! grammar on the places it finds. The result is the place after the value,
//! -1 where `parse` refuses the text there, or -2 where this does not decide
//! (a number with an exponent or of 19 digits or more, a name with an
//! escape): the reader in Ayu checks the value then. std/json takes only an
//! end from here, and checks the value itself on -1 too, so what a program
//! reads and the errors it gets are those of `parse` either way.

use super::Data;
use super::memory::with_object;
use greent_wasmtime::wasmtime;
use wasmtime::{Caller, Linker};

pub(super) fn link<T: Data>(linker: &mut Linker<T>) -> anyhow::Result<()> {
    linker
        .func_wrap(
            crate::typeck::CRYPTO_MODULE,
            "json_value_end",
            |mut caller: Caller<'_, T>, text: i32, at: i64, depth: i64| -> i64 {
                let memory = caller.get_export("memory");
                with_object(&mut caller, memory, text as u32 as i64, 8, |t| {
                    value_end(t, at, depth)
                })
                .unwrap_or(UNSURE)
            },
        )
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(())
}

/// `parse` refuses the text.
const REFUSED: i64 = -1;
/// Not decided here.
const UNSURE: i64 = -2;
/// How deep `parse` nests (std/json's `max_depth`).
const MAX_DEPTH: i64 = 200;

/// The bytes of one block of 64, each a bit.
struct Masks {
    quote: u64,
    backslash: u64,
    space: u64,
    structural: u64,
    control: u64,
    /// Whether a byte is not ASCII.
    high: bool,
}

#[cfg(target_arch = "aarch64")]
fn masks(block: &[u8; 64]) -> Masks {
    use std::arch::aarch64::*;
    // SAFETY: NEON is always there on aarch64, and the loads read the 64
    // bytes of `block`.
    unsafe {
        let bits: [u8; 16] = [1, 2, 4, 8, 16, 32, 64, 128, 1, 2, 4, 8, 16, 32, 64, 128];
        let bit = vld1q_u8(bits.as_ptr());
        let v = [
            vld1q_u8(block.as_ptr()),
            vld1q_u8(block.as_ptr().add(16)),
            vld1q_u8(block.as_ptr().add(32)),
            vld1q_u8(block.as_ptr().add(48)),
        ];
        // The lanes where `f` is all ones, a bit each.
        let mask = |f: &dyn Fn(uint8x16_t) -> uint8x16_t| -> u64 {
            let t0 = vandq_u8(f(v[0]), bit);
            let t1 = vandq_u8(f(v[1]), bit);
            let t2 = vandq_u8(f(v[2]), bit);
            let t3 = vandq_u8(f(v[3]), bit);
            let s = vpaddq_u8(vpaddq_u8(t0, t1), vpaddq_u8(t2, t3));
            let s = vpaddq_u8(s, s);
            vgetq_lane_u64(vreinterpretq_u64_u8(s), 0)
        };
        let eq = |x: uint8x16_t, c: u8| vceqq_u8(x, vdupq_n_u8(c));
        Masks {
            quote: mask(&|x| eq(x, b'"')),
            backslash: mask(&|x| eq(x, b'\\')),
            space: mask(&|x| {
                vorrq_u8(
                    vorrq_u8(eq(x, b' '), eq(x, b'\n')),
                    vorrq_u8(eq(x, b'\t'), eq(x, b'\r')),
                )
            }),
            structural: mask(&|x| {
                let a = vorrq_u8(eq(x, b'{'), eq(x, b'}'));
                let b = vorrq_u8(eq(x, b'['), eq(x, b']'));
                vorrq_u8(vorrq_u8(a, b), vorrq_u8(eq(x, b':'), eq(x, b',')))
            }),
            control: mask(&|x| vcltq_u8(x, vdupq_n_u8(0x20))),
            high: vmaxvq_u8(vorrq_u8(vorrq_u8(v[0], v[1]), vorrq_u8(v[2], v[3]))) >= 0x80,
        }
    }
}

#[cfg(target_arch = "x86_64")]
fn masks(block: &[u8; 64]) -> Masks {
    use std::arch::x86_64::*;
    // SAFETY: SSE2 is always there on x86_64, and the loads read the 64
    // bytes of `block`.
    unsafe {
        let v = [
            _mm_loadu_si128(block.as_ptr().cast()),
            _mm_loadu_si128(block.as_ptr().add(16).cast()),
            _mm_loadu_si128(block.as_ptr().add(32).cast()),
            _mm_loadu_si128(block.as_ptr().add(48).cast()),
        ];
        // The lanes where `f` is all ones, a bit each.
        let mask = |f: &dyn Fn(__m128i) -> __m128i| -> u64 {
            let m = |k: usize| u64::from(_mm_movemask_epi8(f(v[k])) as u16);
            m(0) | m(1) << 16 | m(2) << 32 | m(3) << 48
        };
        let eq = |x: __m128i, c: u8| _mm_cmpeq_epi8(x, _mm_set1_epi8(c as i8));
        Masks {
            quote: mask(&|x| eq(x, b'"')),
            backslash: mask(&|x| eq(x, b'\\')),
            space: mask(&|x| {
                _mm_or_si128(
                    _mm_or_si128(eq(x, b' '), eq(x, b'\n')),
                    _mm_or_si128(eq(x, b'\t'), eq(x, b'\r')),
                )
            }),
            structural: mask(&|x| {
                let a = _mm_or_si128(eq(x, b'{'), eq(x, b'}'));
                let b = _mm_or_si128(eq(x, b'['), eq(x, b']'));
                _mm_or_si128(_mm_or_si128(a, b), _mm_or_si128(eq(x, b':'), eq(x, b',')))
            }),
            // Unsigned `x <= 0x1f`: the larger of the two is 0x1f.
            control: mask(&|x| {
                let top = _mm_set1_epi8(0x1f);
                _mm_cmpeq_epi8(_mm_max_epu8(x, top), top)
            }),
            high: _mm_movemask_epi8(_mm_or_si128(
                _mm_or_si128(v[0], v[1]),
                _mm_or_si128(v[2], v[3]),
            )) != 0,
        }
    }
}

#[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
fn masks(block: &[u8; 64]) -> Masks {
    let mut m = Masks {
        quote: 0,
        backslash: 0,
        space: 0,
        structural: 0,
        control: 0,
        high: false,
    };
    for (i, &c) in block.iter().enumerate() {
        let b = 1u64 << i;
        match c {
            b'"' => m.quote |= b,
            b'\\' => m.backslash |= b,
            b' ' | b'\n' | b'\t' | b'\r' => m.space |= b,
            b'{' | b'}' | b'[' | b']' | b':' | b',' => m.structural |= b,
            _ => {}
        }
        if c < 0x20 {
            m.control |= b;
        }
        m.high |= c >= 0x80;
    }
    m
}

/// Each bit the parity of the bits up to it: where a string is, from the
/// quotes.
#[cfg(target_arch = "aarch64")]
fn prefix_xor(x: u64) -> u64 {
    // SAFETY: the carry-less product of the `aes` feature, which the
    // aarch64 processors Rust's targets for them assume have it.
    unsafe { std::arch::aarch64::vmull_p64(x, u64::MAX) as u64 }
}

#[cfg(not(target_arch = "aarch64"))]
fn prefix_xor(mut x: u64) -> u64 {
    x ^= x << 1;
    x ^= x << 2;
    x ^= x << 4;
    x ^= x << 8;
    x ^= x << 16;
    x ^= x << 32;
    x
}

/// The first pass, a block at a time from a place outside any string: the
/// places of the structural bytes outside strings (`{ } [ ] : ,`), of both
/// quotes of every string (the closing one with bit 31 set when the string
/// has a backslash), and of the first byte of every other run outside
/// strings (a number, `true`, ...).
struct Places {
    /// What is carried from one block to the next.
    prev_escaped: u64,
    prev_in_string: u64,
    prev_other: u64,
    /// The last opening quote, and the last backslash.
    open: i64,
    last_backslash: i64,
    /// Whether a block so far had a byte that is not ASCII.
    high: bool,
}

/// How many blocks `grammar` finds the places of at once, at most: first
/// one, then twice as many each time, since most values are short.
const BLOCKS: usize = 4;
/// Room for their places: one a byte, and 3 more, which the unrolled loop
/// of `Places::block` writes past the last.
const ROOM: usize = 64 * BLOCKS + 3;

impl Places {
    fn new() -> Places {
        Places {
            prev_escaped: 0,
            prev_in_string: 0,
            prev_other: 0,
            open: -1,
            last_backslash: -1,
            high: false,
        }
    }

    /// The places of the block `b`, the bytes from `base`, written into
    /// `out` from `w`: where they end, or None if a string there has a
    /// control byte. `out` has room for 67 from `w`.
    fn block(&mut self, b: &[u8; 64], base: usize, out: &mut [u32], w: usize) -> Option<usize> {
        let m = masks(b);
        self.high |= m.high;
        // The bytes a backslash escapes (simdjson's `find_escaped`).
        let bs = m.backslash & !self.prev_escaped;
        let follows = (bs << 1) | self.prev_escaped;
        const EVEN: u64 = 0x5555_5555_5555_5555;
        let odd_starts = bs & !EVEN & !follows;
        let (seq, overflow) = odd_starts.overflowing_add(bs);
        self.prev_escaped = u64::from(overflow);
        let escaped = (EVEN ^ (seq << 1)) & follows;
        let quote = m.quote & !escaped;
        let was_in = self.prev_in_string;
        let in_string = prefix_xor(quote) ^ self.prev_in_string;
        self.prev_in_string = ((in_string as i64) >> 63) as u64;
        if m.control & in_string & !quote != 0 {
            return None;
        }
        let outside = !in_string;
        let structural = m.structural & outside;
        let other = !(m.space | m.structural | quote) & outside;
        let starts = other & !((other << 1) | self.prev_other);
        self.prev_other = other >> 63;
        let mut all = structural | quote | starts;
        let n = all.count_ones() as usize;
        let opens = quote & in_string;
        // The closing quotes of strings with a backslash: looked for only
        // where a backslash is, or was in an open string.
        let mut flagged = 0u64;
        if m.backslash != 0 || (was_in != 0 && self.last_backslash > self.open) {
            let mut closes = quote & !in_string;
            while closes != 0 {
                let k = closes.trailing_zeros();
                let below = (1u64 << k) - 1;
                let opened = opens & below;
                let has = if opened != 0 {
                    // Opened here: a backslash after the opening quote.
                    let after = u64::MAX
                        .checked_shl(64 - opened.leading_zeros())
                        .unwrap_or(0);
                    m.backslash & below & after != 0
                } else {
                    m.backslash & below != 0 || self.last_backslash > self.open
                };
                flagged |= u64::from(has) << k;
                closes &= closes - 1;
            }
        }
        if opens != 0 {
            self.open = (base + 63 - opens.leading_zeros() as usize) as i64;
        }
        if m.backslash != 0 {
            self.last_backslash = (base + 63 - m.backslash.leading_zeros() as usize) as i64;
        }
        // The places, four a round without a branch on each.
        let out = &mut out[w..w + n.next_multiple_of(4)];
        let mut k = 0;
        while all != 0 {
            for _ in 0..4 {
                let z = all.trailing_zeros();
                out[k] = (base as u32 + z) | ((flagged >> (z & 63)) as u32 & 1) << 31;
                all &= all.wrapping_sub(1);
                k += 1;
            }
        }
        Some(w + n)
    }
}

/// The place after the object or array at `at`, nested `depth` deep,
/// checked as `parse` checks it (nesting up to 200, numbers, escapes and
/// surrogate pairs, no name twice in an object, UTF-8); `REFUSED` or
/// `UNSURE` (see the top).
pub(super) fn value_end(text: &[u8], at: i64, depth: i64) -> i64 {
    // (A place is 31 bits.)
    if text.len() >= 1 << 31 || !(0..MAX_DEPTH).contains(&depth) {
        return UNSURE;
    }
    let Ok(at) = usize::try_from(at) else {
        return UNSURE;
    };
    if !matches!(text.get(at), Some(b'{' | b'[')) {
        return UNSURE;
    }
    let (end, high) = match grammar(text, at, depth) {
        Ok(found) => found,
        Err(e) => return e,
    };
    // Outside strings, `grammar` takes only ASCII bytes.
    if high && simdutf8::basic::from_utf8(&text[at..end]).is_err() {
        return REFUSED;
    }
    end as i64
}

/// What `grammar` expects next.
#[derive(Clone, Copy, PartialEq)]
enum Next {
    /// A value, or also `]` (the first of an array).
    Value {
        first: bool,
    },
    /// A name, or also `}` (the first of an object).
    Name {
        first: bool,
    },
    /// The closing quote of a string that opened at the place: a name or a
    /// value.
    Close {
        open: u32,
        name: bool,
    },
    Colon,
    /// `,` or the closing bracket.
    After,
}

/// An object or array being read.
struct Open {
    object: bool,
    /// Where its names start in `names`.
    names: usize,
    /// A bit of 128 for each of its names, chosen by its length and its
    /// first and last bytes: a name is compared only with those before it
    /// when its bit is set.
    seen: u128,
}

/// The grammar of the value at `at` (an object or array), on its places:
/// the place after it, and whether a byte of the blocks read is not ASCII.
fn grammar(text: &[u8], at: usize, depth: i64) -> Result<(usize, bool), i64> {
    let mut out = [0u32; ROOM];
    let mut places = Places::new();
    let mut blocks = 1;
    let mut stack: Vec<Open> = Vec::new();
    // The names of the open objects, each where it starts and ends.
    let mut names: Vec<(u32, u32)> = Vec::new();
    let mut next = Next::Value { first: false };
    // Whether the byte at `e` ends a number or a word.
    let ends = |e: usize| {
        e >= text.len()
            || matches!(
                text[e],
                b' ' | b'\n' | b'\r' | b'\t' | b'{' | b'}' | b'[' | b']' | b':' | b',' | b'"'
            )
    };
    let mut base = at;
    while base < text.len() {
        // The places of up to `BLOCKS` blocks, the last with spaces past
        // the end of the text.
        let mut n = 0;
        for _ in 0..blocks {
            if base >= text.len() {
                break;
            }
            n = match text.get(base..base + 64) {
                Some(b) => places.block(b.try_into().unwrap(), base, &mut out, n),
                None => {
                    let mut last = [b' '; 64];
                    last[..text.len() - base].copy_from_slice(&text[base..]);
                    places.block(&last, base, &mut out, n)
                }
            }
            .ok_or(REFUSED)?;
            base += 64;
        }
        blocks = (2 * blocks).min(BLOCKS);
        for &place in &out[..n] {
            let pos = (place & 0x7fff_ffff) as usize;
            let c = text[pos];
            match next {
                Next::Close { open, name } => {
                    // Inside a string, the only place is its closing quote.
                    let escaped = place >> 31 != 0;
                    if name {
                        if escaped {
                            return Err(UNSURE);
                        }
                        let (a, b) = (open + 1, pos as u32);
                        let Some(top) = stack.last_mut() else {
                            return Err(REFUSED);
                        };
                        let from = top.names;
                        // (Compared with each before it: many are left to
                        // the reader in Ayu, which keeps a filter.)
                        if names.len() - from >= 256 {
                            return Err(UNSURE);
                        }
                        let this = &text[a as usize..b as usize];
                        let h = (this.len() as u32).wrapping_mul(0x9e37_79b1)
                            ^ u32::from(this.first().copied().unwrap_or(0))
                                .wrapping_mul(0x85eb_ca6b)
                            ^ u32::from(this.last().copied().unwrap_or(0))
                                .wrapping_mul(0xc2b2_ae35);
                        let bit = 1u128 << (h >> 25);
                        if top.seen & bit != 0
                            && names[from..]
                                .iter()
                                .any(|&(x, y)| &text[x as usize..y as usize] == this)
                        {
                            return Err(REFUSED);
                        }
                        top.seen |= bit;
                        names.push((a, b));
                        next = Next::Colon;
                    } else {
                        if escaped && !escapes(&text[open as usize + 1..pos]) {
                            return Err(REFUSED);
                        }
                        next = Next::After;
                    }
                }
                Next::Value { first } => {
                    if first && c == b']' {
                        close(&mut stack, &mut names);
                        if stack.is_empty() {
                            return Ok((pos + 1, places.high));
                        }
                        next = Next::After;
                        continue;
                    }
                    next = match c {
                        b'{' | b'[' => {
                            if depth + stack.len() as i64 >= MAX_DEPTH {
                                return Err(REFUSED);
                            }
                            stack.push(Open {
                                object: c == b'{',
                                names: names.len(),
                                seen: 0,
                            });
                            if c == b'{' {
                                Next::Name { first: true }
                            } else {
                                Next::Value { first: true }
                            }
                        }
                        b'"' => Next::Close {
                            open: pos as u32,
                            name: false,
                        },
                        b'-' | b'0'..=b'9' => match number(text, pos) {
                            Some(Some(e)) if ends(e) => Next::After,
                            Some(None) => return Err(UNSURE),
                            _ => return Err(REFUSED),
                        },
                        _ => {
                            let word: &[u8] = match c {
                                b't' => b"true",
                                b'f' => b"false",
                                b'n' => b"null",
                                _ => return Err(REFUSED),
                            };
                            if !text[pos..].starts_with(word) || !ends(pos + word.len()) {
                                return Err(REFUSED);
                            }
                            Next::After
                        }
                    };
                }
                Next::Name { first } => {
                    if first && c == b'}' {
                        close(&mut stack, &mut names);
                        if stack.is_empty() {
                            return Ok((pos + 1, places.high));
                        }
                        next = Next::After;
                        continue;
                    }
                    if c != b'"' {
                        return Err(REFUSED);
                    }
                    next = Next::Close {
                        open: pos as u32,
                        name: true,
                    };
                }
                Next::Colon => {
                    if c != b':' {
                        return Err(REFUSED);
                    }
                    next = Next::Value { first: false };
                }
                Next::After => {
                    let Some(top) = stack.last() else {
                        return Err(REFUSED);
                    };
                    let object = top.object;
                    if c == b',' {
                        next = if object {
                            Next::Name { first: false }
                        } else {
                            Next::Value { first: false }
                        };
                        continue;
                    }
                    if c != if object { b'}' } else { b']' } {
                        return Err(REFUSED);
                    }
                    close(&mut stack, &mut names);
                    if stack.is_empty() {
                        return Ok((pos + 1, places.high));
                    }
                }
            }
        }
    }
    Err(REFUSED)
}

/// The innermost object or array closed.
fn close(stack: &mut Vec<Open>, names: &mut Vec<(u32, u32)>) {
    if let Some(o) = stack.pop() {
        names.truncate(o.names);
    }
}

/// A string's bytes between its quotes, which have a backslash: whether each
/// escape is one `parse` reads (a `\u` of a surrogate in a pair).
fn escapes(s: &[u8]) -> bool {
    let hex = |i: usize| -> Option<u32> {
        let d = s.get(i..i + 4)?;
        let mut v = 0;
        for &c in d {
            v = v * 16 + (c as char).to_digit(16)?;
        }
        Some(v)
    };
    let mut i = 0;
    while i < s.len() {
        if s[i] != b'\\' {
            i += 1;
            continue;
        }
        match s.get(i + 1) {
            Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => i += 2,
            Some(b'u') => {
                let Some(high) = hex(i + 2) else { return false };
                if (0xdc00..=0xdfff).contains(&high) {
                    return false;
                }
                if (0xd800..=0xdbff).contains(&high) {
                    if s.get(i + 6..i + 8) != Some(b"\\u") {
                        return false;
                    }
                    match hex(i + 8) {
                        Some(low) if (0xdc00..=0xdfff).contains(&low) => i += 12,
                        _ => return false,
                    }
                } else {
                    i += 6;
                }
            }
            _ => return false,
        }
    }
    true
}

/// The number at `at`: Some(Some(end)) where `parse` reads it, Some(None)
/// where this does not decide, None where `parse` refuses it.
fn number(t: &[u8], at: usize) -> Option<Option<usize>> {
    let digit = |i: usize| t.get(i).is_some_and(u8::is_ascii_digit);
    // After the digits from `i`, eight at a time where there are eight.
    let digits = |mut i: usize| {
        while let Some(w) = t.get(i..i + 8) {
            let w = u64::from_le_bytes(w.try_into().unwrap());
            // The top bit of each byte that is not `0`..`9`.
            let x = w ^ 0x3030_3030_3030_3030;
            let not = (x | x.wrapping_add(0x7676_7676_7676_7676)) & 0x8080_8080_8080_8080;
            if not != 0 {
                return i + (not.trailing_zeros() / 8) as usize;
            }
            i += 8;
        }
        while digit(i) {
            i += 1;
        }
        i
    };
    let mut i = at;
    if t[i] == b'-' {
        i += 1;
    }
    let first = i;
    if !digit(i) {
        return None;
    }
    i = if t[i] == b'0' { i + 1 } else { digits(i) };
    if i - first >= 19 {
        return Some(None);
    }
    if t.get(i) == Some(&b'.') {
        i += 1;
        if !digit(i) {
            return None;
        }
        i = digits(i);
    }
    if matches!(t.get(i), Some(b'e' | b'E')) {
        return Some(None);
    }
    Some(Some(i))
}

#[cfg(test)]
mod tests {
    use super::{REFUSED, UNSURE, value_end};

    fn end(t: &str) -> i64 {
        value_end(t.as_bytes(), 0, 0)
    }

    #[test]
    fn where_a_value_ends() {
        let t = r#"{"ab": [1, true,"c\\", "\"\ud83d\ude00"], "d":-2.5, "e": {}, "f": []} , 1"#;
        assert_eq!(end(t), t.find(" ,").unwrap() as i64);
        assert_eq!(value_end(b"[1,[2,3],4]", 3, 0), 8);
        // Across blocks of 64, with escapes on both sides of the edge.
        let long = format!(
            "[\"{}\\\\\", \"{}\\\"x\", 1]",
            "a".repeat(61),
            "b".repeat(70)
        );
        assert_eq!(end(&long), long.len() as i64);
    }

    #[test]
    fn what_parse_refuses() {
        for t in [
            r#"{"a":1,"a":2}"#,
            r#"[1,]"#,
            r#"[01]"#,
            r#"[1.]"#,
            r#"[-]"#,
            r#"[tru]"#,
            r#"[truex]"#,
            "[\"\u{1}\"]",
            r#"["\x"]"#,
            r#"["\ud800"]"#,
            r#"["\udc00\ud800"]"#,
            r#"{"a" 1}"#,
            r#"{1:1}"#,
            r#"[1 2]"#,
            r#"[1"#,
            r#"[}"#,
        ] {
            assert_eq!(end(t), REFUSED, "{t}");
        }
        assert_eq!(value_end(b"[\"\xff\"]", 0, 0), REFUSED);
        // 200 deep is read, as `parse` reads it, and 201 not.
        let deep = format!("{}{}", "[".repeat(201), "]".repeat(201));
        assert_eq!(end(&deep), REFUSED);
        let fits = format!("{}{}", "[".repeat(200), "]".repeat(200));
        assert_eq!(value_end(fits.as_bytes(), 0, 1), REFUSED);
        assert_eq!(end(&fits), fits.len() as i64);
    }

    #[test]
    fn what_is_left_to_the_reader_in_ayu() {
        for t in [r#"[1e5]"#, r#"[1234567890123456789]"#, r#"{"\u0061":1}"#] {
            assert_eq!(end(t), UNSURE, "{t}");
        }
        assert_eq!(value_end(b"1", 0, 0), UNSURE);
    }

    /// Whatever std/json passes, nothing outside the text is read.
    #[test]
    fn places_and_depths_out_of_range() {
        let t = b"[1,{\"a\":[]}]";
        for at in [
            -1,
            i64::MIN,
            t.len() as i64,
            t.len() as i64 + 1,
            i64::MAX,
            1,
        ] {
            assert_eq!(value_end(t, at, 0), UNSURE, "at {at}");
        }
        for depth in [-1, i64::MIN, 200, 201, i64::MAX] {
            assert_eq!(value_end(t, 0, depth), UNSURE, "depth {depth}");
        }
        // Three deep: from 198, the innermost is 200 deep, which `parse` refuses.
        assert_eq!(value_end(t, 0, 198), REFUSED);
        assert_eq!(value_end(t, 0, 197), t.len() as i64);
        assert_eq!(value_end(b"", 0, 0), UNSURE);
        // Cut anywhere, the text is refused or left, never read past.
        for cut in 0..t.len() {
            assert!(value_end(&t[..cut], 0, 0) < 0, "cut at {cut}");
        }
    }

    /// Where each object and array ends, by counting brackets outside
    /// strings: in JSON `parse` reads, those are its ends.
    fn counted(t: &[u8]) -> Vec<(usize, usize)> {
        let (mut ends, mut open, mut in_string, mut escaped) =
            (Vec::new(), Vec::new(), false, false);
        for (i, &c) in t.iter().enumerate() {
            if in_string {
                (in_string, escaped) = (escaped || c != b'"', !escaped && c == b'\\');
            } else if c == b'"' {
                in_string = true;
            } else if c == b'{' || c == b'[' {
                open.push(ends.len());
                ends.push((i, 0));
            } else if c == b'}' || c == b']' {
                let k = open.pop().unwrap();
                ends[k].1 = i + 1;
            }
        }
        ends
    }

    /// Every object and array of the texts JSONTestSuite says `parse` must
    /// read (https://github.com/nst/JSONTestSuite, MIT License, in
    /// `tests/json_test_suite/`), and of each put after 100 bytes of an
    /// array (other places of the blocks of 64): its end, or left to Ayu.
    #[test]
    fn the_ends_of_every_value_of_the_suite() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/json_test_suite");
        let mut seen = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap();
            // (`parse` refuses a name twice, on purpose: tests/json_test_suite.rs.)
            if !name.starts_with("y_") || name.starts_with("y_object_duplicated_key") {
                continue;
            }
            let one = std::fs::read(&path).unwrap();
            let mut far = format!("[\"{}\",", "p".repeat(100)).into_bytes();
            far.extend_from_slice(&one);
            far.push(b']');
            for t in [one, far] {
                for (at, e) in counted(&t) {
                    let got = value_end(&t, at as i64, 0);
                    assert!(
                        got == e as i64 || got == UNSURE,
                        "{} at {at}: {got}, not {e}",
                        path.display()
                    );
                    seen += usize::from(got >= 0);
                }
            }
        }
        assert!(seen > 100, "{seen} ends found");
    }
}
