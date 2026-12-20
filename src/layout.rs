//! Where the fields of an object are in its memory.
//!
//! A struct's fields take eight bytes each, in the order they are declared.
//! A value of an enum (a tuple is one, with one variant) has its tag first,
//! in four bytes, and then its fields, eight bytes each from
//! [`ENUM_HEADER`] on. The first field that needs only four bytes (a
//! `String`, a `Char`, another object) is beside the tag instead, in the
//! four bytes that were empty there, and those after it move up: a cell of a
//! `List[Int]` takes 16 bytes and not 24, one of a `List[String]` too.
//!
//! The typed tree does not say any of it: the offset of a `Load` is the
//! field's number in slots ([`ENUM_HEADER`] added in a tuple), and the
//! functions here give the place in memory.

use crate::typeck::{AdtDef, AdtKind, ENUM_HEADER, OPTION, RESULT, SLOT};
use crate::types::{Ty, TyKind, Types};

/// Where the field beside the tag is.
pub const BESIDE_TAG: u32 = 4;

/// Which of these fields of a variant of `ty` is beside its tag. None in an
/// `Option` or a `Result`, which functions return without a cell, a slot for
/// each field, and which the host reads; and none in an enum held in one
/// word, whose cells hold the one eight-byte number that has no room in it.
pub fn beside_tag(types: &Types, ty: Ty, mut fields: impl Iterator<Item = Ty>) -> Option<usize> {
    let TyKind::Adt(adt, _) = types.kind(ty) else {
        return None;
    };
    if [OPTION, RESULT].contains(adt) || types.has_word(ty) {
        return None;
    }
    fields.position(|t| match types.kind(t) {
        TyKind::Char | TyKind::Bool | TyKind::Str | TyKind::Fn(..) => true,
        TyKind::Adt(..) => !types.has_word(t),
        _ => false,
    })
}

/// Where field `i` of an object of type `ty` is, if its fields are `fields`
/// and start at `base` (0 in a struct, [`ENUM_HEADER`] after a tag).
pub fn place(types: &Types, ty: Ty, base: u32, fields: impl Iterator<Item = Ty>, i: usize) -> u32 {
    let slot = base + SLOT * i as u32;
    if base == 0 {
        return slot;
    }
    match beside_tag(types, ty, fields) {
        Some(k) if k == i => BESIDE_TAG,
        Some(k) if k < i => slot - SLOT,
        _ => slot,
    }
}

/// How many bytes an object of type `ty` with these fields takes.
pub fn size(types: &Types, ty: Ty, base: u32, fields: impl Iterator<Item = Ty> + Clone) -> u32 {
    let beside = base != 0 && beside_tag(types, ty, fields.clone()).is_some();
    base + SLOT * (fields.count() - usize::from(beside)) as u32
}

/// Where the field that a `Load` reads out of a `ty` is, from the `offset`
/// the typed tree gives it.
pub fn load_place(types: &Types, adts: &[AdtDef], ty: Ty, offset: u32) -> u32 {
    let TyKind::Adt(adt, args) = types.kind(ty) else {
        // A closure's captured values.
        return offset;
    };
    let AdtKind::Enum { variants } = &adts[*adt].kind else {
        return offset;
    };
    // A tuple: each field is one of its type arguments.
    let fields = variants[0].fields.iter().map(|t| {
        types
            .find_subst(*t, args)
            .expect("a tuple's field is a type argument")
    });
    place(
        types,
        ty,
        ENUM_HEADER,
        fields,
        ((offset - ENUM_HEADER) / SLOT) as usize,
    )
}
