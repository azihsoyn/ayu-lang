//! `obj.method(args)` on the built-in types: one table of the methods the
//! compiler implements, then the prelude's, found by name.
//!
//! A method is looked up in this order:
//!
//! 1. an `impl` of the type, or a trait bound of a type parameter;
//! 2. [`METHODS`], the methods the compiler implements;
//! 3. the prelude's function `<prefix>_<method>`, where the prefix is the
//!    receiver's ([`Receiver::prefix`]): `string_split(s, sep)` is
//!    `s.split(sep)`. The prelude's helpers that are not methods have other
//!    names.
//!
//! What an error says a type has is made from the same two sources, so it
//! lists every method there is.

use super::*;

/// A built-in type that has methods.
/// A built-in type that has methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Receiver {
    Int,
    Float,
    Float32,
    Char,
    Bool,
    String,
    Array,
    Bytes,
    List,
    Option,
    Result,
    Listener,
    Conn,
    Task,
    Chan,
}

impl Receiver {
    /// The prefix of its methods in the prelude, if it has any there.
    pub fn prefix(self) -> Option<&'static str> {
        Some(match self {
            Receiver::Int => "int",
            Receiver::Float => "float",
            Receiver::Float32 => "float32",
            Receiver::Char => "char",
            Receiver::String => "string",
            Receiver::Array => "array",
            Receiver::Bytes => "bytes",
            Receiver::List => "list",
            Receiver::Option => "option",
            Receiver::Result => "result",
            _ => return None,
        })
    }

    /// Whether `x.to_string()` is the compiler's (`Show` has it elsewhere).
    fn primitive(self) -> bool {
        matches!(
            self,
            Receiver::Int
                | Receiver::Float
                | Receiver::Float32
                | Receiver::Char
                | Receiver::Bool
                | Receiver::String
        )
    }
}

/// Who may call a method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Access {
    /// Any program.
    Public,
    /// The prelude, which checks what the method assumes.
    Prelude,
    /// The prelude and the standard packages (`std/json`), for a method
    /// that is safe with any arguments and is kept out of programs only so
    /// that it is no part of the language.
    Std,
    /// Code the type checker writes (`?get` in a `for` loop).
    Compiler,
}

/// How the compiler implements a method.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    /// A numeric conversion or operation with these arguments after the
    /// receiver.
    Num(NumOp, &'static [Ty], Ty),
    /// `s.len()`.
    StrLen,
    /// `s.byte_at(i)`.
    StrByte,
    /// `s.find_from(p, from)`.
    StrFindFrom,
    /// `s.raw_compare(other)`.
    StrCompare,
    /// `s.raw_case(low)`.
    StrCase,
    /// `s.raw_split(byte)`.
    StrSplit,
    /// `s.raw_word(i, n)`.
    StrWord,
    /// `s.to_bytes()`.
    ToBytes,
    /// One of the string methods of `string_method`.
    Str,
    /// An array primitive (see `array_primitive`): `len`, `at`, `?get`, ...
    Array(&'static str),
    /// A network call: the builtin of the same name with this receiver.
    Net,
    /// `task.join()`.
    Join,
    TryJoin,
    /// `task.cancel()`.
    Cancel,
    /// `ch.send(x)`, `ch.recv()` and `ch.close()`.
    Chan,
    /// `r.note(t"...")`: adds a note to an `Err`'s provenance (SPEC §5).
    Note,
}

/// A method the compiler implements.
struct Method {
    on: Receiver,
    name: &'static str,
    /// How errors list it: `find(s)`.
    shown: &'static str,
    access: Access,
    op: Op,
}

const fn m(on: Receiver, name: &'static str, shown: &'static str, op: Op) -> Method {
    Method {
        on,
        name,
        shown,
        access: Access::Public,
        op,
    }
}

const fn private(on: Receiver, name: &'static str, access: Access, op: Op) -> Method {
    Method {
        on,
        name,
        shown: "",
        access,
        op,
    }
}

const INT: &[Ty] = &[Types::INT];
const FLOAT: &[Ty] = &[Types::FLOAT];
const FLOAT32: &[Ty] = &[Types::FLOAT32];

use Receiver as R;

/// The methods the compiler implements, in the order errors list them.
/// (`to_string()` on a primitive is listed last, after the prelude's.)
const METHODS: &[Method] = &[
    m(
        R::Int,
        "to_float",
        "to_float()",
        Op::Num(NumOp::IntToFloat, &[], Types::FLOAT),
    ),
    m(
        R::Int,
        "to_float32",
        "to_float32()",
        Op::Num(NumOp::IntToFloat32, &[], Types::FLOAT32),
    ),
    // `+`, `-` and `*` fail on overflow; these wrap around on purpose
    // (hashes, checksums, random number generators).
    m(
        R::Int,
        "wrapping_add",
        "wrapping_add(b)",
        Op::Num(NumOp::WrappingAdd, INT, Types::INT),
    ),
    m(
        R::Int,
        "wrapping_sub",
        "wrapping_sub(b)",
        Op::Num(NumOp::WrappingSub, INT, Types::INT),
    ),
    m(
        R::Int,
        "wrapping_mul",
        "wrapping_mul(b)",
        Op::Num(NumOp::WrappingMul, INT, Types::INT),
    ),
    m(
        R::Int,
        "wrapping_neg",
        "wrapping_neg()",
        Op::Num(NumOp::WrappingNeg, &[], Types::INT),
    ),
    // Bits of the two's complement (hashes, encodings, flags): methods, not
    // operators (SPEC §4). A shift by an amount outside 0 to 63 fails.
    m(
        R::Int,
        "bit_and",
        "bit_and(b)",
        Op::Num(NumOp::BitAnd, INT, Types::INT),
    ),
    m(
        R::Int,
        "bit_or",
        "bit_or(b)",
        Op::Num(NumOp::BitOr, INT, Types::INT),
    ),
    m(
        R::Int,
        "bit_xor",
        "bit_xor(b)",
        Op::Num(NumOp::BitXor, INT, Types::INT),
    ),
    m(
        R::Int,
        "bit_not",
        "bit_not()",
        Op::Num(NumOp::BitNot, &[], Types::INT),
    ),
    m(
        R::Int,
        "shift_left",
        "shift_left(n)",
        Op::Num(NumOp::ShiftLeft, INT, Types::INT),
    ),
    m(
        R::Int,
        "shift_right",
        "shift_right(n)",
        Op::Num(NumOp::ShiftRight, INT, Types::INT),
    ),
    m(
        R::Int,
        "shift_right_unsigned",
        "shift_right_unsigned(n)",
        Op::Num(NumOp::ShiftRightUnsigned, INT, Types::INT),
    ),
    m(
        R::Int,
        "rotate_right32",
        "rotate_right32(n)",
        Op::Num(NumOp::RotateRight32, INT, Types::INT),
    ),
    m(
        R::Int,
        "rotate_left32",
        "rotate_left32(n)",
        Op::Num(NumOp::RotateLeft32, INT, Types::INT),
    ),
    m(
        R::Int,
        "count_ones",
        "count_ones()",
        Op::Num(NumOp::CountOnes, &[], Types::INT),
    ),
    m(
        R::Int,
        "leading_zeros",
        "leading_zeros()",
        Op::Num(NumOp::LeadingZeros, &[], Types::INT),
    ),
    m(
        R::Int,
        "trailing_zeros",
        "trailing_zeros()",
        Op::Num(NumOp::TrailingZeros, &[], Types::INT),
    ),
    private(
        R::Int,
        "to_char_unchecked",
        Access::Prelude,
        Op::Num(NumOp::IntToChar, &[], Types::CHAR),
    ),
    m(
        R::Float,
        "to_int",
        "to_int()",
        Op::Num(NumOp::FloatToInt, &[], Types::INT),
    ),
    m(
        R::Float,
        "floor",
        "floor()",
        Op::Num(NumOp::Floor, &[], Types::FLOAT),
    ),
    m(
        R::Float,
        "ceil",
        "ceil()",
        Op::Num(NumOp::Ceil, &[], Types::FLOAT),
    ),
    m(
        R::Float,
        "trunc",
        "trunc()",
        Op::Num(NumOp::Trunc, &[], Types::FLOAT),
    ),
    private(
        R::Float,
        "raw_bits",
        Access::Std,
        Op::Num(NumOp::FloatToBits, &[], Types::INT),
    ),
    private(
        R::Int,
        "raw_float",
        Access::Prelude,
        Op::Num(NumOp::FloatFromBits, &[], Types::FLOAT),
    ),
    m(
        R::Float,
        "sqrt",
        "sqrt()",
        Op::Num(NumOp::Sqrt, &[], Types::FLOAT),
    ),
    m(
        R::Float,
        "abs",
        "abs()",
        Op::Num(NumOp::Abs, &[], Types::FLOAT),
    ),
    // `Float`'s `Ord` calls it, so `min` is Wasm's (and IEEE 754's) for a
    // generic caller too: a NaN gives NaN, and -0.0 is less than 0.0.
    private(
        R::Float,
        "raw_min",
        Access::Prelude,
        Op::Num(NumOp::Min, FLOAT, Types::FLOAT),
    ),
    // `Float`'s `Ord` calls it, so `max` is Wasm's (and IEEE 754's) for a
    // generic caller too: a NaN gives NaN, and -0.0 is less than 0.0.
    private(
        R::Float,
        "raw_max",
        Access::Prelude,
        Op::Num(NumOp::Max, FLOAT, Types::FLOAT),
    ),
    // `Float32`: what is one instruction with one result. The rest of
    // `Float`'s (`sin`, `pow`, ...) is reached by `to_float()`.
    m(
        R::Float,
        "to_float32",
        "to_float32()",
        Op::Num(NumOp::FloatToFloat32, &[], Types::FLOAT32),
    ),
    m(
        R::Float32,
        "to_float",
        "to_float()",
        Op::Num(NumOp::Float32ToFloat, &[], Types::FLOAT),
    ),
    m(
        R::Float32,
        "to_int",
        "to_int()",
        Op::Num(NumOp::FloatToInt, &[], Types::INT),
    ),
    m(
        R::Float32,
        "floor",
        "floor()",
        Op::Num(NumOp::Floor, &[], Types::FLOAT32),
    ),
    m(
        R::Float32,
        "ceil",
        "ceil()",
        Op::Num(NumOp::Ceil, &[], Types::FLOAT32),
    ),
    m(
        R::Float32,
        "trunc",
        "trunc()",
        Op::Num(NumOp::Trunc, &[], Types::FLOAT32),
    ),
    m(
        R::Float32,
        "sqrt",
        "sqrt()",
        Op::Num(NumOp::Sqrt, &[], Types::FLOAT32),
    ),
    m(
        R::Float32,
        "abs",
        "abs()",
        Op::Num(NumOp::Abs, &[], Types::FLOAT32),
    ),
    private(
        R::Float32,
        "raw_min",
        Access::Prelude,
        Op::Num(NumOp::Min, FLOAT32, Types::FLOAT32),
    ),
    private(
        R::Float32,
        "raw_max",
        Access::Prelude,
        Op::Num(NumOp::Max, FLOAT32, Types::FLOAT32),
    ),
    m(
        R::Char,
        "to_int",
        "to_int()",
        Op::Num(NumOp::CharToInt, &[], Types::INT),
    ),
    m(R::String, "len", "len()", Op::StrLen),
    m(R::String, "find", "find(s)", Op::Str),
    m(R::String, "contains", "contains(s)", Op::Str),
    m(R::String, "starts_with", "starts_with(s)", Op::Str),
    m(R::String, "ends_with", "ends_with(s)", Op::Str),
    m(R::String, "substring", "substring(from, to)", Op::Str),
    m(R::String, "trim", "trim()", Op::Str),
    m(R::String, "to_bytes", "to_bytes()", Op::ToBytes),
    private(R::String, "byte_at", Access::Std, Op::StrByte),
    private(R::String, "find_from", Access::Prelude, Op::StrFindFrom),
    private(R::String, "raw_compare", Access::Prelude, Op::StrCompare),
    private(R::String, "raw_case", Access::Prelude, Op::StrCase),
    private(R::String, "raw_split", Access::Prelude, Op::StrSplit),
    private(R::String, "raw_word", Access::Std, Op::StrWord),
    // Arrays: the primitives. The prelude's `raw_` forms trap instead of
    // failing a contract; `?get` and `?set` are what `for` loops use.
    m(R::Array, "len", "len()", Op::Array("len")),
    m(R::Array, "at", "at(i)", Op::Array("at")),
    m(R::Array, "set", "set(i, x)", Op::Array("set")),
    m(R::Array, "push", "push(x)", Op::Array("push")),
    m(R::Array, "pop", "pop()", Op::Array("pop")),
    private(R::Array, "raw_get", Access::Prelude, Op::Array("?get")),
    private(R::Array, "raw_take", Access::Prelude, Op::Array("?take")),
    private(R::Array, "raw_set", Access::Prelude, Op::Array("?set")),
    private(R::Array, "raw_push", Access::Prelude, Op::Array("?push")),
    private(R::Array, "raw_fill", Access::Prelude, Op::Array("fill")),
    private(R::Array, "raw_pop", Access::Prelude, Op::Array("?pop")),
    private(R::Array, "?get", Access::Compiler, Op::Array("?get")),
    private(R::Array, "?set", Access::Compiler, Op::Array("?set")),
    m(R::Bytes, "len", "len()", Op::Array("len")),
    m(R::Bytes, "at", "at(i)", Op::Array("at")),
    m(R::Bytes, "word_at", "word_at(i)", Op::Array("word_at")),
    m(R::Bytes, "set", "set(i, b)", Op::Array("set")),
    m(R::Bytes, "push", "push(b)", Op::Array("push")),
    m(R::Bytes, "pop", "pop()", Op::Array("pop")),
    private(R::Bytes, "raw_get", Access::Std, Op::Array("?get")),
    private(R::Bytes, "raw_set", Access::Prelude, Op::Array("?set")),
    private(R::Bytes, "raw_push", Access::Prelude, Op::Array("?push")),
    private(R::Bytes, "raw_pop", Access::Prelude, Op::Array("?pop")),
    private(R::Bytes, "raw_string", Access::Prelude, Op::Array("string")),
    private(
        R::Bytes,
        "raw_string_range",
        Access::Std,
        Op::Array("string_range"),
    ),
    private(R::Bytes, "raw_scan", Access::Std, Op::Array("scan")),
    private(R::Bytes, "raw_mask", Access::Std, Op::Array("mask")),
    private(
        R::Bytes,
        "raw_json_unescape",
        Access::Std,
        Op::Array("json_unescape"),
    ),
    private(
        R::Bytes,
        "raw_skip_space",
        Access::Std,
        Op::Array("skip_space"),
    ),
    private(R::Bytes, "raw_utf8", Access::Std, Op::Array("utf8")),
    private(
        R::Bytes,
        "raw_json_places",
        Access::Std,
        Op::Array("json_places"),
    ),
    private(
        R::Bytes,
        "raw_json_tape",
        Access::Std,
        Op::Array("json_tape"),
    ),
    private(R::Bytes, "raw_append", Access::Std, Op::Array("append")),
    private(
        R::Bytes,
        "raw_append_str",
        Access::Std,
        Op::Array("append_str"),
    ),
    private(R::Bytes, "raw_word", Access::Std, Op::Array("word")),
    private(
        R::Bytes,
        "raw_append_word",
        Access::Std,
        Op::Array("append_word"),
    ),
    private(R::Bytes, "raw_fill", Access::Prelude, Op::Array("fill")),
    private(R::Bytes, "?get", Access::Compiler, Op::Array("?get")),
    private(R::Bytes, "?set", Access::Compiler, Op::Array("?set")),
    m(R::Listener, "accept", "accept()", Op::Net),
    m(R::Listener, "port", "port()", Op::Net),
    m(R::Listener, "is_open", "is_open()", Op::Net),
    m(R::Listener, "close", "close()", Op::Net),
    m(R::Conn, "read", "read()", Op::Net),
    m(R::Conn, "write", "write(text)", Op::Net),
    m(R::Conn, "read_bytes", "read_bytes()", Op::Net),
    m(R::Conn, "write_bytes", "write_bytes(bytes)", Op::Net),
    m(R::Conn, "set_deadline", "set_deadline(d)", Op::Net),
    m(R::Conn, "close", "close()", Op::Net),
    m(R::Task, "join", "join()", Op::Join),
    m(R::Task, "try_join", "try_join()", Op::TryJoin),
    m(R::Task, "cancel", "cancel()", Op::Cancel),
    m(R::Chan, "send", "send(value)", Op::Chan),
    m(R::Chan, "recv", "recv()", Op::Chan),
    m(R::Chan, "close", "close()", Op::Chan),
    m(R::Result, "note", "note(t\"...\")", Op::Note),
];

impl<'g, 'a> FnChecker<'g, 'a> {
    /// The built-in type `ty` is, if it has methods.
    /// Whether `ty` is the prelude's `Secret[T]`, which is never shown: an
    /// error about showing one says how to take the value out instead.
    pub(crate) fn secret_hint(&self, ty: Ty) -> Option<String> {
        let TyKind::Adt(a, _) = self.types.kind(ty) else {
            return None;
        };
        let name = &self.g.adts[*a].name;
        let renamed = format!("{}Secret", crate::PRELUDE_PREFIX);
        let prelude =
            *name == renamed || (name == "Secret" && !self.g.type_names.contains_key(&renamed));
        prelude.then(|| {
            "a Secret is never shown, printed or written as JSON; take the value out with `.expose()` where it is needed".to_string()
        })
    }

    /// Whether the ADT `a` is the prelude's `List`, not a program's own.
    fn is_prelude_list(&self, a: usize) -> bool {
        let name = &self.g.adts[a].name;
        let renamed = format!("{}List", crate::PRELUDE_PREFIX);
        *name == renamed || (name == "List" && !self.g.type_names.contains_key(&renamed))
    }

    fn receiver(&self, ty: Ty) -> Option<Receiver> {
        Some(match ty {
            Types::INT => R::Int,
            Types::FLOAT => R::Float,
            Types::FLOAT32 => R::Float32,
            Types::CHAR => R::Char,
            Types::BOOL => R::Bool,
            Types::STRING => R::String,
            Types::LISTENER => R::Listener,
            Types::CONN => R::Conn,
            _ => match self.types.kind(ty) {
                TyKind::Adt(a, _) if *a == ARRAY => R::Array,
                TyKind::Adt(a, _) if *a == BYTES => R::Bytes,
                TyKind::Adt(a, _) if *a == TASK => R::Task,
                TyKind::Adt(a, _) if *a == CHAN => R::Chan,
                TyKind::Adt(a, _) if *a == OPTION => R::Option,
                TyKind::Adt(a, _) if *a == RESULT => R::Result,
                // The prelude's `List` (`prelude:List` where the program has a
                // `List` of its own), while the prelude has its methods: a
                // program may define functions with their names.
                TyKind::Adt(a, _)
                    if self.is_prelude_list(*a)
                        && self.g.sigs.iter().any(|sig| {
                            sig.decl.name.starts_with("list_")
                                && self.prelude_fn(&sig.decl.name).is_some()
                        }) =>
                {
                    R::List
                }
                _ => return None,
            },
        })
    }

    /// `obj.method(args)`, with `obj` checked.
    pub(super) fn method(
        &mut self,
        obj: TExpr,
        method: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let oty = self.known(obj.ty, span)?;
        if self.is_js_value(oty) && !crate::js::OWN_METHODS.contains(&method) {
            return self.js_call(obj, method, args, span);
        }
        if let Some(fi) = self.find_method(oty, method) {
            self.check_method_visible(fi, span)?;
            return self.call_method(fi, obj, method, args, span);
        }
        let Some(on) = self.receiver(oty) else {
            return self.no_method(oty, method, span);
        };
        let allowed = |a: Access| match a {
            Access::Public => true,
            Access::Prelude => self.decl.prelude,
            Access::Std => self.decl.prelude || self.decl.package.starts_with("std/"),
            Access::Compiler => method.starts_with('?'),
        };
        if let Some(found) = METHODS
            .iter()
            .find(|m| m.on == on && m.name == method && allowed(m.access))
        {
            return self.builtin_method(found.op, obj, oty, method, args, span);
        }
        if on.primitive() && method == "to_string" {
            self.args(method, &[], args, span)?;
            return self.stringify(obj, span);
        }
        if let Some(prefix) = on.prefix() {
            let name = format!("{prefix}_{method}");
            if self.prelude_fn(&name).is_some_and(|fi| self.visible(fi)) {
                return self.prelude_method(&name, obj, method, args, span);
            }
        }
        // Ways of reading a provenance it does not have, and the old name
        // of `note`.
        if on == Receiver::Result {
            match method {
                "trace" | "notes" => {
                    return self.err(
                        span,
                        super::provenance::only_in_logs(&format!("r.{method}()")),
                    );
                }
                "context" => {
                    return self.err(span, "type Result has no method 'context'; a note on an error is `r.note(t\"...\")`");
                }
                _ => {}
            }
        }
        if let Some(why) = self.no_with(oty, method) {
            return self.err(span, why);
        }
        let n = self.name(oty);
        // The old name of `substring` and of `subbytes`: `slice` is kept
        // for a part of an array that is not copied.
        if method == "slice" {
            let now = match on {
                Receiver::String => Some("substring"),
                Receiver::Bytes => Some("subbytes"),
                _ => None,
            };
            if let Some(now) = now {
                return self.err(
                    span,
                    format!("type {n} has no method 'slice'; it is `{now}(from, to)` now"),
                );
            }
        }
        let has = self.methods_of(on);
        self.err(
            span,
            format!("type {n} has no method '{method}'; it has {has}"),
        )
    }

    /// A method of a type's own `impl` block is its package's unless it is
    /// `pub`, as a function is (SPEC §13.1); a trait's methods are as public as
    /// the trait. The prelude is a package of its own here.
    pub(super) fn method_hidden(&self, fi: usize) -> bool {
        let d = self.g.sigs[fi].decl;
        if hidden_to(d).is_none() {
            return false;
        }
        if d.prelude || self.decl.prelude {
            d.prelude != self.decl.prelude
        } else {
            d.package != self.decl.package
        }
    }

    /// The error for calling a method of another package that is not `pub`.
    pub(super) fn check_method_visible(&self, fi: usize, span: Span) -> Result<(), CompileError> {
        if !self.method_hidden(fi) {
            return Ok(());
        }
        let d = self.g.sigs[fi].decl;
        let o = d.owner.as_ref().expect("a method");
        let whose = if d.prelude {
            "the prelude".to_string()
        } else if d.package.is_empty() {
            "the main package".to_string()
        } else {
            format!("the package {:?}", d.package)
        };
        // `x.with(f: ...)` is as public as the fields it copies.
        if let Some(f) = o.method.strip_prefix("?with_")
            && let Some(TyKind::Adt(adt, _)) =
                self.g.sigs[fi].params.first().map(|t| self.types.kind(*t))
        {
            let why = match self.foreign_insides(*adt) {
                Some(ins) if ins.opaque => "it is opaque".to_string(),
                Some(ins) => format!("its field '{}' is private", ins.private[0]),
                None => "it is not `pub`".to_string(),
            };
            // (A type that is not `pub` is `geometry:Shape` to the compiler.)
            let of = self.g.adts[*adt].name.replacen(':', ".", 1);
            return Err(CompileError::new(
                span,
                format!(
                    "'{of}' cannot be changed by `with({f}: ...)` outside {whose}: {why}; use a function of the package that gives a changed one"
                ),
            ));
        }
        Err(CompileError::new(
            span,
            format!(
                "'{}' is not `pub` in {whose}, so only its own code calls it",
                o.method
            ),
        ))
    }

    /// Why `x.with(f: ...)` changes nothing of a value of type `oty`, where
    /// `method` is what that calls: `?with_f`. Or why there is no
    /// `x.with_f(...)`, if `f` is a field that `with` would change.
    fn no_with(&mut self, oty: Ty, method: &str) -> Option<String> {
        let n = self.name(oty);
        let fields: Vec<String> = match self.types.kind(oty) {
            TyKind::Adt(a, _) => match &self.g.adts[*a].kind {
                AdtKind::Struct { fields } => fields.iter().map(|(f, _)| f.clone()).collect(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        if let Some(f) = method.strip_prefix("with_") {
            return fields
                .iter()
                .any(|x| x == f)
                .then(|| format!("type {n} has no method '{method}'; write `x.with({f}: ...)`"));
        }
        let f = method.strip_prefix("?with_")?;
        Some(if fields.is_empty() {
            format!("`with({f}: ...)` changes a field of a struct, and {n} has none")
        } else if fields.iter().any(|x| x == f) {
            format!("`with({f}: ...)` needs `struct {n} derives With`")
        } else {
            format!(
                "{n} has no field '{f}'; its fields are {}",
                fields.join(", ")
            )
        })
    }

    /// What a type has, for an error: `len(), find(s) and to_string()`.
    fn methods_of(&self, on: Receiver) -> String {
        let has: Vec<String> = method_list(self.g, self.types, on)
            .into_iter()
            .map(|m| m.call)
            .collect();
        match has.split_last() {
            Some((last, [])) => last.clone(),
            Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
            None => "no methods".into(),
        }
    }

    /// The error for a type without methods of its own, with a hint.
    fn no_method(&mut self, oty: Ty, method: &str, span: Span) -> Result<TExpr, CompileError> {
        if let Some(why) = self.no_with(oty, method) {
            return self.err(span, why);
        }
        let n = self.name(oty);
        // A `Secret` has no `Show` on purpose: a derived `Show` that calls a
        // field's `shown()` says why, as `"${secret}"` does.
        if method == "shown" || method == "to_string" && self.secret_hint(oty).is_some() {
            if matches!(self.types.kind(oty), TyKind::Fn(..)) {
                return self.err(span, format!("cannot turn a function ({n}) into text"));
            }
            if let Some(h) = self.secret_hint(oty) {
                return self.err(span, format!("cannot turn a {n} into text: {h}"));
            }
            if !matches!(self.types.kind(oty), TyKind::Param(_)) {
                return self.err(
                    span,
                    format!("cannot turn a {n} into text: it does not implement trait 'Show'; add `impl Show for {n} {{ fn to_string(self) -> String = ... }}`"),
                );
            }
        }
        // A trait that has the method, to suggest.
        let has = self
            .g
            .traits
            .iter()
            .find(|t| t.methods.iter().any(|(m, _)| m == method))
            .map(|t| t.shown());
        let hint = match (self.types.kind(oty), has) {
            // No `impl` is written for a function type.
            (TyKind::Fn(..), _) => {
                "; a function has no methods: it is called, as `f(...)`".to_string()
            }
            (TyKind::Param(_), Some(t)) => {
                format!("; to call it, bound the type parameter: `[{n}: {t}]`")
            }
            (TyKind::Param(_), None) => String::new(),
            (_, Some(t)) => format!("; trait '{t}' has it: add `impl {t} for {n} {{ ... }}`"),
            (_, None) => format!("; methods are defined in `impl {n} {{ ... }}`"),
        };
        self.err(span, format!("type {n} has no method '{method}'{hint}"))
    }

    /// A method of [`METHODS`].
    fn builtin_method(
        &mut self,
        op: Op,
        obj: TExpr,
        oty: Ty,
        method: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        let e = |kind, ty| Ok(TExpr { kind, ty, span });
        match op {
            Op::Num(op, params, ret) => {
                let mut all = vec![obj];
                all.extend(self.args(method, params, args, span)?);
                if op.is_shift() {
                    // A shift by a number written in the code is checked
                    // here; any other amount at run time.
                    match all[1].kind {
                        TExprKind::Int(n) if (0..64).contains(&n) => {}
                        TExprKind::Int(n) => {
                            return self.err(
                                all[1].span,
                                format!("shift by {n} is out of range in `{method}`: the amount must be 0 to 63"),
                            );
                        }
                        _ => {
                            self.sites
                                .id(SiteKind::Shift, &self.decl.name, method, span);
                        }
                    }
                }
                e(TExprKind::Num(op, all), ret)
            }
            Op::StrLen => {
                self.args(method, &[], args, span)?;
                e(TExprKind::StrLen(Box::new(obj)), Types::INT)
            }
            Op::StrByte => {
                let mut all = vec![obj];
                all.extend(self.args(method, INT, args, span)?);
                e(TExprKind::StrOp(StrOp::Byte, all), Types::INT)
            }
            Op::StrWord => {
                let mut all = vec![obj];
                all.extend(self.args(method, &[Types::INT, Types::INT], args, span)?);
                e(TExprKind::StrOp(StrOp::Word, all), Types::INT)
            }
            Op::StrCompare => {
                let mut all = vec![obj];
                all.extend(self.args(method, &[Types::STRING], args, span)?);
                e(TExprKind::StrOp(StrOp::Compare, all), Types::INT)
            }
            Op::StrCase => {
                let mut all = vec![obj];
                all.extend(self.args(method, INT, args, span)?);
                e(TExprKind::StrOp(StrOp::Case, all), Types::STRING)
            }
            Op::StrSplit => {
                let mut all = vec![obj];
                all.extend(self.args(method, INT, args, span)?);
                let parts = self.types.intern(TyKind::Adt(ARRAY, vec![Types::STRING]));
                e(TExprKind::StrOp(StrOp::Split, all), parts)
            }
            Op::StrFindFrom => {
                let mut all = vec![obj];
                all.extend(self.args(method, &[Types::STRING, Types::INT], args, span)?);
                e(TExprKind::StrOp(StrOp::FindFrom, all), Types::INT)
            }
            Op::ToBytes => {
                self.args(method, &[], args, span)?;
                let bytes = self.types.intern(TyKind::Adt(BYTES, Vec::new()));
                let tmps = vec![
                    self.new_local(Types::STRING, None, span),
                    self.new_local(bytes, None, span),
                ];
                e(
                    TExprKind::ArrayOp(ArrayOp::FromString, vec![obj], tmps),
                    bytes,
                )
            }
            Op::Str => self.string_method(obj, method, args, span),
            Op::Array(primitive) => {
                let elem = match self.types.kind(oty) {
                    TyKind::Adt(a, xs) if *a == ARRAY => xs[0],
                    _ => Types::INT,
                };
                self.array_primitive(obj, oty, elem, primitive, args, span)
            }
            Op::Net => {
                let b = Builtin::ALL
                    .into_iter()
                    .find(|b| b.receiver() == Some(oty) && b.source_name() == method)
                    .expect("a network method is a builtin");
                if self.in_contract {
                    return self.err(span, "network calls are not allowed in contracts");
                }
                let params = self.builtin_params(b);
                let mut all = vec![obj];
                all.extend(self.args(method, &params[1..], args, span)?);
                self.require(b.effect().map_or(Effects::NONE, Effects::one), method, span)?;
                let call = TExpr {
                    kind: TExprKind::Call(Callee::Builtin(b), all),
                    ty: b.ret(),
                    span,
                };
                Ok(self.net_result(b, call, span))
            }
            Op::Join => {
                self.args(method, &[], args, span)?;
                let tmp = self.new_local(oty, None, span);
                let ret = match self.types.kind(oty) {
                    TyKind::Adt(_, xs) => xs[0],
                    _ => unreachable!("a task"),
                };
                let (cancel, ty) = self.cancellable(ret, span);
                let joined = TExpr {
                    kind: TExprKind::Join {
                        task: Box::new(obj),
                        tmp,
                        cancel: Some(cancel),
                    },
                    ty,
                    span,
                };
                self.mark_join(joined, ret, span)
            }
            Op::Cancel => {
                self.args(method, &[], args, span)?;
                if self.in_contract {
                    return self.err(span, "tasks cannot be cancelled in contracts");
                }
                self.require(Effects::one(Effect::Spawn), method, span)?;
                let tmp = self.new_local(oty, None, span);
                e(
                    TExprKind::Cancel {
                        task: Box::new(obj),
                        tmp,
                    },
                    Types::UNIT,
                )
            }
            // `{ let t = task; let s = settle(t); if s == 2 { Err("cancelled") }
            // else if s == 1 { Err(failure(t)) } else { Ok(t.join()) } }`
            Op::TryJoin => {
                self.args(method, &[], args, span)?;
                let ret = match self.types.kind(oty) {
                    TyKind::Adt(_, xs) => xs[0],
                    _ => unreachable!("a task"),
                };
                let ty = self
                    .types
                    .intern(TyKind::Adt(RESULT, vec![ret, Types::STRING]));
                let t = self.new_local(oty, None, span);
                let settled = self.new_local(Types::INT, None, span);
                let tmp = self.new_local(oty, None, span);
                let x = |kind, ty| TExpr { kind, ty, span };
                let task = || x(TExprKind::Local(t), oty);
                let alloc = |this: &mut Self, tag: i32, field: TExpr| {
                    if tag == 1 {
                        return this.make_err(ty, field, None, span);
                    }
                    let tmp = this.new_local(ty, None, span);
                    TExpr {
                        kind: TExprKind::Alloc {
                            tmp,
                            tag: Some(tag),
                            fields: vec![field],
                        },
                        ty,
                        span,
                    }
                };
                let failure = alloc(
                    self,
                    1,
                    x(TExprKind::TaskFailure(Box::new(task())), Types::STRING),
                );
                let cancelled = alloc(
                    self,
                    1,
                    x(TExprKind::Str("cancelled".into()), Types::STRING),
                );
                let joined = x(
                    TExprKind::Join {
                        task: Box::new(task()),
                        tmp,
                        cancel: None,
                    },
                    ret,
                );
                let ok = alloc(self, 0, joined);
                let is = |n: i64| {
                    x(
                        TExprKind::Binary(
                            crate::ast::BinOp::Eq,
                            Box::new(x(TExprKind::Local(settled), Types::INT)),
                            Box::new(x(TExprKind::Int(n), Types::INT)),
                        ),
                        Types::BOOL,
                    )
                };
                let set = x(TExprKind::SetLocal(t, Box::new(obj)), Types::UNIT);
                let settle = x(
                    TExprKind::SetLocal(
                        settled,
                        Box::new(x(TExprKind::TaskSettle(Box::new(task())), Types::INT)),
                    ),
                    Types::UNIT,
                );
                let failed_or_ok = x(
                    TExprKind::If(Box::new(is(1)), Box::new(failure), Some(Box::new(ok))),
                    ty,
                );
                let choose = x(
                    TExprKind::If(
                        Box::new(is(2)),
                        Box::new(cancelled),
                        Some(Box::new(failed_or_ok)),
                    ),
                    ty,
                );
                let joined = TExpr {
                    kind: TExprKind::Block(vec![set, settle], Some(Box::new(choose))),
                    ty,
                    span,
                };
                self.mark_join(joined, ret, span)
            }
            Op::Chan => self.chan_method(obj, oty, method, args, span),
            Op::Note => self.note(obj, args, span),
        }
    }

    /// `ch.send(x)`, `ch.recv()` and `ch.close()`, each with a `requires`
    /// site of its own.
    fn chan_method(
        &mut self,
        obj: TExpr,
        oty: Ty,
        method: &str,
        args: &[Expr],
        span: Span,
    ) -> Result<TExpr, CompileError> {
        if self.in_contract {
            return self.err(span, "channels are not allowed in contracts");
        }
        self.require(Effects::one(Effect::Spawn), method, span)?;
        let elem = match self.types.kind(oty) {
            TyKind::Adt(_, xs) => xs[0],
            _ => unreachable!("a channel"),
        };
        let chan = Box::new(obj);
        let e = |kind, ty| Ok(TExpr { kind, ty, span });
        if method == "close" {
            self.args(method, &[], args, span)?;
            let site = self
                .sites
                .id(SiteKind::Requires, "close", "the channel is open", span);
            let tmp = self.new_local(oty, None, span);
            return e(TExprKind::Close { chan, site, tmp }, Types::UNIT);
        }
        let text = if method == "send" {
            "the channel is open"
        } else {
            "the channel is open or has values"
        };
        let site = self.sites.id(SiteKind::Requires, method, text, span);
        let tmps = [
            self.new_local(oty, None, span),
            self.new_local(elem, None, span),
            self.new_local(Types::INT, None, span),
        ];
        if method == "send" {
            let mut args = self.args(method, &[elem], args, span)?;
            let value = Box::new(args.remove(0));
            let (cancel, ty) = self.cancellable(Types::UNIT, span);
            e(
                TExprKind::Send {
                    chan,
                    value,
                    tmps,
                    site,
                    cancel,
                },
                ty,
            )
        } else {
            self.args(method, &[], args, span)?;
            let (cancel, ty) = self.cancellable(elem, span);
            e(
                TExprKind::Recv {
                    chan,
                    tmps,
                    site,
                    cancel,
                },
                ty,
            )
        }
    }

    /// For a call that waits and gives a `plain` value: what it needs to
    /// give `Result[plain, String]` instead, and that type.
    pub(crate) fn cancellable(&mut self, plain: Ty, span: Span) -> (Cancellable, Ty) {
        let ty = self
            .types
            .intern(TyKind::Adt(RESULT, vec![plain, Types::STRING]));
        let cancelled = TExpr {
            kind: TExprKind::Str("cancelled".into()),
            ty: Types::STRING,
            span,
        };
        let err = self.make_err(ty, cancelled, None, span);
        let cancel = Cancellable {
            err: Box::new(err),
            value: self.new_local(plain, None, span),
            result: self.new_local(ty, None, span),
        };
        (cancel, ty)
    }
}

/// A method that values of a type have: for `ayu lsp`'s completion, the
/// prelude's reference, and the error that lists a type's methods.
#[derive(Debug, Clone, PartialEq)]
pub struct MethodInfo {
    pub name: String,
    /// The package that alone may call it ("prelude", or its path, "" for
    /// the main package), for a method of a type's own `impl` that is not
    /// `pub`; None when any code may.
    pub hidden: Option<String>,
    /// As a call writes it: `split(sep)`, `round(scale: ..., round: ...)`.
    pub call: String,
    /// The whole signature, with `self` first: `fn split(self, sep: String)
    /// -> Array[String]`. `None` for a method the compiler builds in, whose
    /// types it checks by hand.
    pub signature: Option<String>,
    pub effects: Effects,
}

/// The functions the compiler builds in that a program calls itself, as a
/// call writes them, with the capability each needs (`None` for one it
/// checks by hand: `assert` and `assert_eq` need none, `cancelled` and
/// `chan` are a task's). The other builtins are the host's, called beneath
/// the prelude and the standard packages (`fs_read` beneath `read_file`).
const PROGRAM_BUILTINS: [(&str, &str, Option<Effect>); 9] = [
    ("print", "print(text)", Some(Effect::Stdio)),
    ("eprint", "eprint(text)", Some(Effect::Stdio)),
    ("assert", "assert(cond)", None),
    ("assert_eq", "assert_eq(got, want)", None),
    ("chan", "chan(capacity)", None),
    ("cancelled", "cancelled()", None),
    ("sleep", "sleep(d)", Some(Effect::Clock)),
    ("listen", "listen(port)", Some(Effect::Net)),
    ("listen_on", "listen_on(host, port)", Some(Effect::Net)),
];

/// The functions the compiler builds in that a program calls (`print`,
/// `assert`, `chan`), for an editor's completion: each as `methods_of`
/// gives a method the compiler builds in, with no signature.
pub fn builtin_functions() -> Vec<MethodInfo> {
    PROGRAM_BUILTINS
        .iter()
        .map(|&(name, call, effect)| MethodInfo {
            name: name.to_string(),
            call: call.to_string(),
            signature: None,
            hidden: None,
            effects: effect.map_or(Effects::NONE, Effects::one),
        })
        .collect()
}

/// Every built-in type with methods.
pub(super) const RECEIVERS: [Receiver; 15] = [
    R::Int,
    R::Float,
    R::Float32,
    R::Char,
    R::Bool,
    R::String,
    R::Array,
    R::Bytes,
    R::List,
    R::Option,
    R::Result,
    R::Listener,
    R::Conn,
    R::Task,
    R::Chan,
];

/// The public methods of the built-in type `on`, in the order the error
/// lists them: the compiler's own, the prelude's `<prefix>_<name>`
/// functions, and `to_string` for a primitive.
pub(super) fn method_list(g: &Globals, types: &Types, on: Receiver) -> Vec<MethodInfo> {
    let mut has: Vec<MethodInfo> = METHODS
        .iter()
        .filter(|m| m.on == on && m.access == Access::Public)
        .map(|m| MethodInfo {
            name: m.name.to_string(),
            call: m.shown.to_string(),
            signature: None,
            hidden: None,
            effects: match m.op {
                Op::Net => Effects::one(crate::effects::Effect::Net),
                Op::Join | Op::TryJoin | Op::Cancel | Op::Chan => {
                    Effects::one(crate::effects::Effect::Spawn)
                }
                _ => Effects::NONE,
            },
        })
        .collect();
    if let Some(prefix) = on.prefix() {
        let prefix = format!("{prefix}_");
        for sig in &g.sigs {
            let Some(name) = sig.decl.name.strip_prefix(&prefix) else {
                continue;
            };
            if !sig.decl.prelude || !sig.decl.public || name == "to_string" {
                continue;
            }
            // As a call writes them: `round(scale: ..., round: ...)`.
            let params: Vec<String> = sig
                .decl
                .params
                .iter()
                .skip(1)
                .map(|p| {
                    if p.labelled {
                        format!("{}: ...", p.name)
                    } else {
                        p.name.clone()
                    }
                })
                .collect();
            has.push(MethodInfo {
                name: name.to_string(),
                call: format!("{name}({})", params.join(", ")),
                signature: Some(method_text(types, &g.adts, &g.traits, sig, name)),
                hidden: None,
                effects: sig.effects,
            });
        }
    }
    if on.primitive() {
        has.push(MethodInfo {
            name: "to_string".into(),
            call: "to_string()".into(),
            signature: Some("fn to_string(self) -> String".into()),
            hidden: None,
            effects: Effects::NONE,
        });
    }
    has
}

/// Who alone may call the function `decl` declares: for a method or an
/// associated function of a type's own `impl` that is not `pub`, its package
/// ("prelude" for the prelude's, "" for the main package's); None for any
/// other, which any code that sees it may call (SPEC §13.1). A trait's
/// methods are as public as the trait.
pub(crate) fn hidden_to(decl: &FnDecl) -> Option<String> {
    let o = decl.owner.as_ref().filter(|o| o.trait_name.is_none())?;
    if o.public {
        None
    } else if decl.prelude {
        Some("prelude".to_string())
    } else {
        Some(decl.package.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every network builtin called on a value is in the table, and the
    /// table's network methods are builtins.
    #[test]
    fn network_methods_are_builtins() {
        for b in Builtin::ALL {
            let on = match b.receiver() {
                Some(Types::LISTENER) => R::Listener,
                Some(Types::CONN) => R::Conn,
                _ => continue,
            };
            assert!(
                METHODS
                    .iter()
                    .any(|m| m.on == on && m.name == b.source_name() && m.op == Op::Net),
                "{b:?} is not in METHODS"
            );
        }
        for m in METHODS.iter().filter(|m| m.op == Op::Net) {
            let ty = if m.on == R::Listener {
                Types::LISTENER
            } else {
                Types::CONN
            };
            assert!(
                Builtin::ALL
                    .into_iter()
                    .any(|b| b.receiver() == Some(ty) && b.source_name() == m.name),
                "{} is not a builtin",
                m.name
            );
        }
    }

    /// Only public methods are shown, and they are shown with parentheses.
    #[test]
    fn shown_methods_are_public() {
        for m in METHODS {
            assert_eq!(
                m.access == Access::Public,
                !m.shown.is_empty(),
                "{}",
                m.name
            );
            assert!(m.shown.is_empty() || m.shown.ends_with(')'), "{}", m.shown);
        }
    }
}
