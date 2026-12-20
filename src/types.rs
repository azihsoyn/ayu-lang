//! Interned types.
//!
//! Every distinct type is stored once and referred to by a small copyable
//! [`Ty`] handle, so types can be compared with `==` and hashed cheaply.

use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Ty(u32);

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TyKind {
    Int,
    /// A 64-bit IEEE 754 float.
    Float,
    /// A Unicode scalar value.
    Char,
    Bool,
    Unit,
    /// IEEE 754 single precision: half the memory of a `Float` in an
    /// array, and four to a vector instruction.
    Float32,
    /// Immutable UTF-8 text.
    Str,
    /// The type of expressions that never produce a value (`return`, ...).
    Never,
    /// A struct or enum (index into the ADT table) applied to type arguments.
    Adt(usize, Vec<Ty>),
    /// `fn(params) -> ret with effects`: a closure.
    Fn(Vec<Ty>, Ty, crate::effects::Effects),
    /// The `n`-th type parameter of the enclosing generic item.
    Param(u32),
    /// An inference variable, local to one function body.
    Var(u32),
    /// The capabilities a struct's capability variable stands for, as its
    /// last type argument: `Routes[Net]` is `Adt(routes, [Eff(Net)])`. The
    /// `with e` of its fields' function types is `Effects::var(0)`, which
    /// [`Types::subst`] replaces with these.
    Eff(crate::effects::Effects),
}

#[derive(Clone)]
pub struct Types {
    kinds: Vec<TyKind>,
    ids: HashMap<TyKind, Ty>,
    /// The enums held in one 64-bit word (see [`Word`]).
    pub words: Vec<Word>,
    /// The values of [`Self::words`] are in cells all the same, as `ayu why`
    /// reads them. Where the fields of other objects are stays as it was.
    pub in_cells: bool,
}

/// An enum of variants with at most one field, one an Int and one a Float,
/// that is held in one 64-bit word wherever it is: below 2^32, the address
/// of its cell; below 2^49, the variant's tag plus one in the high half and,
/// for a variant of one object, that object's address in the low one; from
/// [`WORD_INT`] on, an Int of 51 bits; between them, the bits of a Float plus
/// 2^49. An Int that does not fit has a cell. So a word below 2^49 has the
/// address of an object with a count in its low half, whichever it is.
#[derive(Clone, Copy, Debug)]
pub struct Word {
    pub adt: usize,
    pub int: i32,
    pub float: i32,
    /// The variants without a cell whose one field is an object, a bit for
    /// each tag.
    pub held: u64,
}

impl Word {
    /// The high half of the words of variant `tag`, if they are the address
    /// of its field.
    pub fn high(&self, tag: i32) -> Option<i32> {
        ((0..64).contains(&tag) && self.held >> tag & 1 == 1).then_some(tag + 1)
    }
}

/// Words from here on (unsigned) are Ints.
pub const WORD_INT: i64 = 0xFFF8_0000_0000_0000_u64 as i64;
/// What is added to a Float's bits; words below it are addresses.
pub const WORD_FLOAT: i64 = 1 << 49;
/// The one NaN a word holds: no program can read a NaN's other bits.
pub const WORD_NAN: i64 = 0x7FF8_0000_0000_0000;

impl Types {
    pub const INT: Ty = Ty(0);
    pub const BOOL: Ty = Ty(1);
    pub const UNIT: Ty = Ty(2);
    pub const NEVER: Ty = Ty(3);
    pub const STRING: Ty = Ty(4);
    /// The built-in `Listener` and `Conn` (ADTs 3 and 4 in the type checker).
    pub const LISTENER: Ty = Ty(5);
    pub const CONN: Ty = Ty(6);
    pub const FLOAT: Ty = Ty(7);
    pub const CHAR: Ty = Ty(8);
    /// The built-in `Bytes` (ADT 7 in the type checker).
    pub const BYTES: Ty = Ty(9);
    pub const FLOAT32: Ty = Ty(10);

    pub fn new() -> Self {
        let mut t = Types {
            kinds: Vec::new(),
            ids: HashMap::new(),
            words: Vec::new(),
            in_cells: false,
        };
        for k in [
            TyKind::Int,
            TyKind::Bool,
            TyKind::Unit,
            TyKind::Never,
            TyKind::Str,
            TyKind::Adt(3, Vec::new()),
            TyKind::Adt(4, Vec::new()),
            TyKind::Float,
            TyKind::Char,
            TyKind::Adt(7, Vec::new()),
            TyKind::Float32,
        ] {
            t.intern(k);
        }
        t
    }

    pub fn intern(&mut self, kind: TyKind) -> Ty {
        if let Some(&ty) = self.ids.get(&kind) {
            return ty;
        }
        let ty = Ty(self.kinds.len() as u32);
        self.kinds.push(kind.clone());
        self.ids.insert(kind, ty);
        ty
    }

    /// Whether values of `ty` are held in one word (see [`Word`]).
    pub fn is_word(&self, ty: Ty) -> bool {
        self.word(ty).is_some()
    }

    /// How values of `ty` are held in one word, if they are.
    pub fn word(&self, ty: Ty) -> Option<Word> {
        if self.in_cells {
            return None;
        }
        self.word_of(ty).copied()
    }

    /// Whether `ty` is an enum of [`Self::words`], be its values in cells or
    /// not.
    pub fn has_word(&self, ty: Ty) -> bool {
        self.word_of(ty).is_some()
    }

    /// Whether any value is held in one word.
    pub fn any_word(&self) -> bool {
        !self.in_cells && !self.words.is_empty()
    }

    fn word_of(&self, ty: Ty) -> Option<&Word> {
        if self.words.is_empty() {
            return None;
        }
        let TyKind::Adt(adt, _) = self.kind(ty) else {
            return None;
        };
        self.words.iter().find(|w| w.adt == *adt)
    }

    pub fn kind(&self, ty: Ty) -> &TyKind {
        &self.kinds[ty.0 as usize]
    }

    /// Applies `f` to the capabilities of every function type in `ty`.
    pub fn map_effects(
        &mut self,
        ty: Ty,
        f: &dyn Fn(crate::effects::Effects) -> crate::effects::Effects,
    ) -> Ty {
        match self.kind(ty).clone() {
            TyKind::Fn(ps, r, e) => {
                let ps = ps.iter().map(|p| self.map_effects(*p, f)).collect();
                let r = self.map_effects(r, f);
                self.intern(TyKind::Fn(ps, r, f(e)))
            }
            TyKind::Adt(a, xs) => {
                let xs = xs.iter().map(|x| self.map_effects(*x, f)).collect();
                self.intern(TyKind::Adt(a, xs))
            }
            TyKind::Eff(e) => self.intern(TyKind::Eff(f(e))),
            _ => ty,
        }
    }

    /// Replaces `Param(i)` with `args[i]` everywhere in `ty`. When `args`
    /// are a struct's, whose last is what its capability variable stands
    /// for ([`TyKind::Eff`]), the variable is replaced with that too.
    pub fn subst(&mut self, ty: Ty, args: &[Ty]) -> Ty {
        let eff = match args.last().map(|a| self.kind(*a)) {
            Some(TyKind::Eff(e)) => Some(*e),
            _ => None,
        };
        self.subst_with(ty, args, eff)
    }

    fn subst_with(&mut self, ty: Ty, args: &[Ty], eff: Option<crate::effects::Effects>) -> Ty {
        let effects = |e: crate::effects::Effects| match eff {
            Some(x) if e.vars().any(|v| v == 0) => {
                e.minus(crate::effects::Effects::var(0)).union(x)
            }
            _ => e,
        };
        match self.kind(ty).clone() {
            TyKind::Param(i) => args[i as usize],
            TyKind::Adt(a, xs) => {
                let xs = xs.iter().map(|x| self.subst_with(*x, args, eff)).collect();
                self.intern(TyKind::Adt(a, xs))
            }
            TyKind::Fn(ps, r, e) => {
                let ps = ps.iter().map(|x| self.subst_with(*x, args, eff)).collect();
                let r = self.subst_with(r, args, eff);
                self.intern(TyKind::Fn(ps, r, effects(e)))
            }
            TyKind::Eff(e) => self.intern(TyKind::Eff(effects(e))),
            _ => ty,
        }
    }

    /// [`Types::subst`] without interning: the type, if it is interned
    /// already (the type checker interns the field types of the structs a
    /// program uses), or `None`. For code generation, which has the types
    /// only to read.
    pub fn find_subst(&self, ty: Ty, args: &[Ty]) -> Option<Ty> {
        match self.kind(ty) {
            TyKind::Param(i) => args.get(*i as usize).copied(),
            TyKind::Adt(a, xs) => {
                let xs = xs
                    .iter()
                    .map(|x| self.find_subst(*x, args))
                    .collect::<Option<Vec<_>>>()?;
                self.ids.get(&TyKind::Adt(*a, xs)).copied()
            }
            // A function type may carry a capability variable, which
            // `subst` replaces: not looked for here.
            TyKind::Fn(..) | TyKind::Eff(_) => None,
            _ => Some(ty),
        }
    }

    /// How deeply type constructors are nested in `ty` (`Int` is 0, `List[Int]` is 1).
    pub fn depth(&self, ty: Ty) -> usize {
        match self.kind(ty) {
            TyKind::Adt(_, xs) => 1 + xs.iter().map(|x| self.depth(*x)).max().unwrap_or(0),
            TyKind::Fn(ps, r, _) => {
                1 + ps
                    .iter()
                    .chain([r])
                    .map(|x| self.depth(*x))
                    .max()
                    .unwrap_or(0)
            }
            _ => 0,
        }
    }

    /// True if `ty` mentions an inference variable or a type parameter.
    pub fn is_concrete(&self, ty: Ty) -> bool {
        match self.kind(ty) {
            TyKind::Param(_) | TyKind::Var(_) => false,
            TyKind::Adt(_, xs) => xs.iter().all(|x| self.is_concrete(*x)),
            TyKind::Fn(ps, r, _) => ps.iter().chain([r]).all(|x| self.is_concrete(*x)),
            _ => true,
        }
    }
}

impl Default for Types {
    fn default() -> Self {
        Self::new()
    }
}
