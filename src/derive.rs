//! `struct Card derives Eq, Ord, Show { ... }`: impls written for a type from
//! its fields (SPEC §4, "Deriving").
//!
//! Each impl is generated as Ayu source and parsed, with every span set to
//! the trait's name in the `derives` clause, so that an error in it (a field
//! whose type does not implement the trait) points there.
//!
//! `ToJson` and `FromJson` are the traits of the standard package `std/json`
//! (SPEC §13.6), which the file imports under any name: the impl names the
//! package by its path. `Json` derives both. `ToXml` and `FromXml` are those
//! of `std/xml` in the same way, and `Xml` derives both.

use crate::ast::{
    AttrArg, AttrValue, Attribute, EnumDecl, Field, FnDecl, Item, Program, StructDecl, TypeExpr,
    Variant,
};
use crate::error::{CompileError, Span};
use crate::parser::{OPAQUE_ATTR, PRIVATE_ATTR};
use std::collections::HashMap;

/// The traits that can be derived.
pub const DERIVABLE: [&str; 16] = [
    "Eq", "Ord", "Hash", "Show", "Json", "FromJson", "ToJson", "Xml", "FromXml", "ToXml", "Args",
    "Route", "Database", "Table", "Row", "With",
];

/// What `std/json` derives: `Json` is both of the others, which are its
/// traits (one to write a value, one to read it).
pub const JSON_DERIVES: [&str; 3] = ["Json", "ToJson", "FromJson"];

/// The package of the `Json` trait, and the name the derived impl has for it.
const JSON: (&str, &str) = ("json", "std/json");

/// What `std/xml` derives: `Xml` is both of the others.
pub const XML_DERIVES: [&str; 3] = ["Xml", "ToXml", "FromXml"];

/// The package of the `Xml` trait, and the name the derived impl has for it.
const XML: (&str, &str) = ("xml", "std/xml");

/// The package of the `Args` trait, and the name the derived impl has for it.
const ARGS: (&str, &str) = ("args", "std/args");

/// The package of the `Database` and `Row` traits and of what `derives Table`
/// writes, and the name they have for it.
const DB: (&str, &str) = ("db", "std/db");

/// A file's imported packages: the name the file uses -> the import path.
type Packages = HashMap<String, String>;

/// Whether a field's type is written `Option[...]`: such a field may be
/// missing from the JSON.
fn optional(ty: &TypeExpr) -> bool {
    matches!(ty, TypeExpr::Named(name, _, _) if name == "Option")
}

/// Reads the field `name` (the text of a string literal) of the JSON object `of`.
fn read_field(of: &str, name: &str, ty: &TypeExpr) -> String {
    let how = if optional(ty) { "maybe" } else { "field" };
    format!("{of}.{how}(\"{name}\")")
}

/// `read_json` for a struct (see `FromJson.read_json` in `std/json`): its
/// object read straight from the text, each field by the `read_json` of its
/// type, into a variable `f_<field>` that is `None` until it is read. Any
/// field missing or twice, any key a strict type does not have, and anything
/// else `parse` would refuse gives `None`, so that `from_json` says why.
fn json_direct(s: &StructDecl, keys: &[String], strict: bool, ty: &str) -> String {
    let mut out = format!(
        "\n  fn read_json(b: Bytes, at: Int, depth: Int) -> Option[json.Got[{ty}]] = json.read_by_bytes(b, at, depth)\n\n  fn read_json_in(b: Bytes, p: Bytes, at: Int, depth: Int) -> Option[json.Got[{ty}]] {{\n"
    );
    out += &json_by_places(s, keys, strict, ty);
    out += "    var i = json.open_object(b, at, depth)?\n";
    for f in &s.fields {
        // (With its type written out it is a constant. One that is not a name
        // and its arguments, or is another package's, whose name here is not
        // one to write, is found by `unread`, which is called for it.)
        out += &match written_type(&f.ty, f.span) {
            Ok(of) if !of.contains(['.', '/', ':']) => {
                format!("    var f_{}: Option[{of}] = None\n", f.name)
            }
            _ => format!(
                "    var f_{0} = json.unread(fn(x: {ty}) {{ x.{0} }})\n",
                f.name
            ),
        };
    }
    out += &json_in_order(s, keys);
    // (Made after that part, which most often returns: it has no use for it.)
    if !strict {
        out += "    var seen: Array[Int] = []\n    var heard = 0\n    var heard2 = 0\n";
    }
    // Each `Got` is taken apart where it is read, and so never made: what
    // `read_json` returns is its two fields (see SPEC §9).
    out += "    while i >= 0 {\n      let json.Got { value: k, next: k_end } = json.field_key(b, i)?\n      ";
    for (f, k) in s.fields.iter().zip(keys) {
        // A name of another length is passed over without a call; one with
        // an escape (`k` -1) is compared as text.
        out += &format!(
            "if (k - i == {end} || k < 0) && json.key_is(b, i, k, \"{k}\") {{\n        let json.Got {{ value: v, next: v_end }} = json.field_value(f_{0}, b, p, k_end, depth + 1)?\n        f_{0} = Some(v)\n        i = json.after_field(b, v_end)?\n      }} else ",
            f.name,
            end = k.len() + 1
        );
    }
    out += if strict {
        "{\n        return None\n      }\n"
    } else {
        "{\n        let h = json.key_hash(b, i, k)\n        let bit = 1.shift_left(h.bit_and(63))\n        let next = json.other_field(seen, (if h < 64 { heard } else { heard2 }).bit_and(bit) != 0, b, p, i, k, k_end, depth + 1)?\n        if h < 64 {\n          heard = heard.bit_or(bit)\n        } else {\n          heard2 = heard2.bit_or(bit)\n        }\n        seen = seen.push(json.seen_name(i, k))\n        i = json.after_field(b, next)?\n      }\n"
    };
    let made: Vec<String> = s
        .fields
        .iter()
        .map(|f| {
            if optional(&f.ty) {
                format!("{0}: json.none_if_unread(f_{0})", f.name)
            } else {
                format!("{0}: f_{0}?", f.name)
            }
        })
        .collect();
    out += &format!(
        "    }}\n    Some(json.Got {{ value: {} {{ {} }}, next: -i - 1 }})\n  }}",
        s.name,
        made.join(", ")
    );
    out
}

/// The part of `read_json_in` that reads by stage 1's places (`p`, where
/// `json.has_places` says there are): `at` and the index after are places, and
/// each name is where two of them are. It reads the fields in any order, as
/// the loop of `json_direct` does, and passes over a value the type does not
/// have by its places (`json.other_place`).
fn json_by_places(s: &StructDecl, keys: &[String], strict: bool, ty: &str) -> String {
    let mut out = String::from(
        "    if json.has_places(p) {\n      var j = json.place_object(b, p, at, depth)?\n",
    );
    for f in &s.fields {
        out += &match written_type(&f.ty, f.span) {
            Ok(of) if !of.contains(['.', '/', ':']) => {
                format!("      var f_{}: Option[{of}] = None\n", f.name)
            }
            _ => format!(
                "      var f_{0} = json.unread(fn(x: {ty}) {{ x.{0} }})\n",
                f.name
            ),
        };
    }
    out += &places_in_order(s, keys);
    if !strict {
        out += "      var seen: Array[Int] = []\n      var heard = 0\n      var heard2 = 0\n";
    }
    out += "      while j >= 0 {\n        let o = json.place_key(b, p, j)?\n        let e = json.place_offset(p, j + 1)\n        ";
    for (f, k) in s.fields.iter().zip(keys) {
        out += &format!(
            "if e - o == {end} && json.key_is(b, o, e, \"{k}\") {{\n          let json.Got {{ value: v, next: v_end }} = json.field_value(f_{0}, b, p, j + 3, depth + 1)?\n          f_{0} = Some(v)\n          j = json.place_after_field(b, p, v_end)?\n        }} else ",
            f.name,
            end = k.len() + 1
        );
    }
    out += if strict {
        "{\n          return None\n        }\n"
    } else {
        "{\n          let h = json.key_hash(b, o, e)\n          let bit = 1.shift_left(h.bit_and(63))\n          let next = json.other_place(seen, (if h < 64 { heard } else { heard2 }).bit_and(bit) != 0, b, p, o, e, j + 3, depth + 1)?\n          if h < 64 {\n            heard = heard.bit_or(bit)\n          } else {\n            heard2 = heard2.bit_or(bit)\n          }\n          seen = seen.push(json.seen_name(o, e))\n          j = json.place_after_field(b, p, next)?\n        }\n"
    };
    let made: Vec<String> = s
        .fields
        .iter()
        .map(|f| {
            if optional(&f.ty) {
                format!("{0}: json.none_if_unread(f_{0})", f.name)
            } else {
                format!("{0}: f_{0}?", f.name)
            }
        })
        .collect();
    out += &format!(
        "      }}\n      return Some(json.Got {{ value: {} {{ {} }}, next: -j - 1 }})\n    }}\n",
        s.name,
        made.join(", ")
    );
    out
}

/// `json_in_order` by the places: the fields in order, each name compared
/// where it is expected, and each value straight into a variable; from a name
/// that is not the next one, the loop of `json_by_places` reads on.
fn places_in_order(s: &StructDecl, keys: &[String]) -> String {
    let empty = "      if json.place_empty(b, p, j) {\n        j = -(j + 2)\n      }\n";
    if s.fields.is_empty()
        || keys
            .iter()
            .any(|k| k.bytes().any(|c| c == b'"' || c == b'\\' || c < 0x20))
    {
        return String::from(empty);
    }
    let made: Vec<String> = s
        .fields
        .iter()
        .enumerate()
        .map(|(n, f)| format!("{}: g_{n}", f.name))
        .collect();
    let mut out = String::new();
    for (n, (f, k)) in s.fields.iter().zip(keys).enumerate() {
        let at = if n == 0 {
            format!("json.place_key_at(b, p, j, \"{k}\")")
        } else {
            format!("json.place_next_key_at(b, p, e_{}, \"{k}\")", n - 1)
        };
        out += &format!(
            "      let k_{n} = {at}\n      if k_{n} >= 0 {{\n        let json.Got {{ value: g_{n}, next: e_{n} }} = json.field_value(f_{0}, b, p, k_{n}, depth + 1)?\n",
            f.name
        );
    }
    let last = s.fields.len() - 1;
    out += &format!(
        "        let end = json.place_object_end(b, p, e_{last})\n        if end >= 0 {{\n          return Some(json.Got {{ value: {} {{ {} }}, next: end }})\n        }}\n        j = json.place_after_field(b, p, e_{last})?\n",
        s.name,
        made.join(", ")
    );
    for (n, f) in s.fields.iter().enumerate().rev() {
        out += &format!("        f_{} = Some(g_{n})\n", f.name);
        out += &if n == 0 {
            String::from(
                "      } else if json.place_empty(b, p, j) {\n        j = -(j + 2)\n      }\n",
            )
        } else {
            format!(
                "      }} else {{\n        j = json.place_after_field(b, p, e_{})?\n      }}\n",
                n - 1
            )
        };
    }
    out
}

/// The part of `read_json` that reads the object as `write_json` writes it:
/// every field once, in order, each name as it is written, and nothing else.
/// That is what most text a program reads is, so it is tried first, as V8's
/// `JSON.parse` tries the names of the object before: the names are compared
/// byte by byte where they are expected, and each value goes straight into a
/// variable, with no `Option` for it. From a name that is not the next one (a
/// name elsewhere, an escape, one missing or another one), the loop after it
/// reads on, in any order, with the values read so far. No value is read a
/// second time: an object in an object in an object would be read twice as
/// often at each level. So a value that is not its field's is refused at
/// once. A struct with no fields, or a name that would have to be escaped,
/// has no such part.
fn json_in_order(s: &StructDecl, keys: &[String]) -> String {
    if s.fields.is_empty()
        || keys
            .iter()
            .any(|k| k.bytes().any(|c| c == b'"' || c == b'\\' || c < 0x20))
    {
        return String::from("    if json.empty_object(b, i) {\n      i = -(i + 2)\n    }\n");
    }
    let made: Vec<String> = s
        .fields
        .iter()
        .enumerate()
        .map(|(n, f)| format!("{}: g_{n}", f.name))
        .collect();
    // Each field's value is taken apart where it is read, `g_<n>` and `e_<n>`
    // (the index after it), and the fields after it are read inside its `if`:
    // what they leave to the loop, it adds its own value to.
    let mut out = String::new();
    for (n, (f, k)) in s.fields.iter().zip(keys).enumerate() {
        let at = if n == 0 {
            format!("json.key_at(b, i, \"{k}\")")
        } else {
            format!("json.next_key_at(b, e_{}, \"{k}\")", n - 1)
        };
        out += &format!(
            "    let k_{n} = {at}\n    if k_{n} >= 0 {{\n      let json.Got {{ value: g_{n}, next: e_{n} }} = json.field_value(f_{0}, b, p, k_{n}, depth + 1)?\n",
            f.name
        );
    }
    let last = s.fields.len() - 1;
    out += &format!(
        "      let end = json.object_end(b, e_{last})\n      if end >= 0 {{\n        return Some(json.Got {{ value: {} {{ {} }}, next: end }})\n      }}\n      i = json.after_field(b, e_{last})?\n",
        s.name,
        made.join(", ")
    );
    for (n, f) in s.fields.iter().enumerate().rev() {
        out += &format!("      f_{} = Some(g_{n})\n", f.name);
        out += &if n == 0 {
            String::from("    } else if json.empty_object(b, i) {\n      i = -(i + 2)\n    }\n")
        } else {
            format!(
                "    }} else {{\n      i = json.after_field(b, e_{})?\n    }}\n",
                n - 1
            )
        };
    }
    out
}

/// How a struct that derives `Json` is written: whether a key that is not a
/// field's is an error, and for each field its name in the JSON and whether
/// it is left out when `None`. (`ayu endpoints` writes it out.)
pub fn json_struct(s: &StructDecl) -> Result<(bool, Vec<(String, bool)>), CompileError> {
    let keys = json_names(
        s.fields
            .iter()
            .map(|f| (f.name.as_str(), f.attrs.as_slice())),
        "a field",
        "fields",
        json_rule(&s.attrs)?,
    )?;
    let (strict, omit_all) = json_of_type(&s.attrs, true)?;
    let mut fields = Vec::new();
    for (f, key) in s.fields.iter().zip(keys) {
        let omitted = json_omits(&f.attrs, &f.ty)? || (omit_all && optional(&f.ty));
        fields.push((key, omitted));
    }
    Ok((strict, fields))
}

/// The names in the JSON of the constructors of an enum that derives `Json`,
/// given their names in Ayu (which a package's loader has since qualified).
pub fn json_constructors(e: &EnumDecl, own: &[&str]) -> Result<Vec<String>, CompileError> {
    json_names(
        own.iter()
            .zip(&e.variants)
            .map(|(name, v)| (*name, v.attrs.as_slice())),
        "a constructor",
        "constructors",
        json_rule(&e.attrs)?,
    )
}

/// Whether a field's type is written `Option[...]`, so that it may be missing.
pub fn may_be_missing(ty: &TypeExpr) -> bool {
    optional(ty)
}

/// The arguments of a declaration's `@json` attributes, which may be several
/// lines: an argument given on two of them is an error, as on one.
fn json_args(attrs: &[Attribute]) -> Result<Vec<&AttrArg>, CompileError> {
    let mut args: Vec<&AttrArg> = Vec::new();
    for arg in attrs
        .iter()
        .filter(|a| a.name == "json")
        .flat_map(|a| &a.args)
    {
        if args.iter().any(|other| other.name == arg.name) {
            return Err(CompileError::new(
                arg.span,
                format!("'{}' is given twice", arg.name),
            ));
        }
        args.push(arg);
    }
    Ok(args)
}

/// An argument that takes no value, such as `strict`: whether `arg` is it.
fn flag(arg: &AttrArg, name: &str) -> Result<bool, CompileError> {
    if arg.name != name {
        return Ok(false);
    }
    if arg.value.is_some() {
        return Err(CompileError::new(
            arg.span,
            format!("`{name}` takes no value: `@json({name})`"),
        ));
    }
    Ok(true)
}

/// Whether a field's `@json` says `omit_none`, which one whose type is
/// written `Option[...]` may.
fn json_omits(attrs: &[Attribute], ty: &TypeExpr) -> Result<bool, CompileError> {
    for arg in json_args(attrs)? {
        if flag(arg, "omit_none")? {
            if !optional(ty) {
                return Err(CompileError::new(
                    arg.span,
                    "`omit_none` is for a field whose type is written `Option[...]`",
                ));
            }
            return Ok(true);
        }
    }
    Ok(false)
}

/// The rules for the names of a type's fields or constructors in the JSON.
const RULES: [&str; 5] = [
    "camelCase",
    "PascalCase",
    "snake_case",
    "kebab-case",
    "SCREAMING_SNAKE_CASE",
];

/// The rule a type's `@json(names: "...")` gives, with the argument.
fn json_rule(attrs: &[Attribute]) -> Result<Option<(&str, &AttrArg)>, CompileError> {
    for arg in json_args(attrs)? {
        if arg.name != "names" {
            continue;
        }
        return match &arg.value {
            Some(AttrValue::Str(rule)) if RULES.contains(&rule.as_str()) => {
                Ok(Some((rule.as_str(), arg)))
            }
            _ => Err(CompileError::new(
                arg.span,
                "`names` takes a rule: \"camelCase\", \"PascalCase\", \"snake_case\", \"kebab-case\" or \"SCREAMING_SNAKE_CASE\"",
            )),
        };
    }
    Ok(None)
}

/// A name of Ayu, `created_at` or `InProgress`, by a rule of `RULES`.
///
/// Its words are what `_` separates and what an upper-case letter starts,
/// after a lower-case letter or a digit, or before a lower-case letter
/// (`HTTPServer` is `HTTP` and `Server`). Only ASCII letters have a case
/// here; the rest of a name is kept as it is.
fn cased(own: &str, rule: &str) -> String {
    let bytes = own.as_bytes();
    let between: &[u8] = match rule {
        "snake_case" | "SCREAMING_SNAKE_CASE" => b"_",
        "kebab-case" => b"-",
        _ => b"",
    };
    let mut out: Vec<u8> = Vec::new();
    let mut words = 0;
    let mut pending = false;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'_' {
            pending = true;
            continue;
        }
        let before = if i > 0 { bytes[i - 1] } else { 0 };
        let after = bytes.get(i + 1).copied().unwrap_or(0);
        let starts = words == 0
            || pending
            || (b.is_ascii_uppercase()
                && (before.is_ascii_lowercase()
                    || before.is_ascii_digit()
                    || (before.is_ascii_uppercase() && after.is_ascii_lowercase())));
        pending = false;
        if starts {
            if words > 0 {
                out.extend_from_slice(between);
            }
            words += 1;
        }
        let upper = match rule {
            "SCREAMING_SNAKE_CASE" => true,
            "PascalCase" => starts,
            "camelCase" => starts && words > 1,
            _ => false,
        };
        out.push(if upper {
            b.to_ascii_uppercase()
        } else {
            b.to_ascii_lowercase()
        });
    }
    if out.is_empty() {
        return own.to_string();
    }
    // (Only ASCII bytes were changed, and added.)
    String::from_utf8(out).unwrap_or_else(|_| own.to_string())
}

/// The name in the JSON of a field or a constructor: the one its
/// `@json(name: "...")` gives, or its own, by the type's rule if it has one.
/// With the argument that gave it.
fn json_name<'a>(
    attrs: &'a [Attribute],
    own: &str,
    what: &str,
    rule: Option<(&str, &'a AttrArg)>,
) -> Result<(String, Option<&'a AttrArg>), CompileError> {
    let field = what == "a field";
    let mut name = match rule {
        Some((rule, arg)) => (cased(own, rule), Some(arg)),
        None => (own.to_string(), None),
    };
    for arg in json_args(attrs)? {
        if field && arg.name == "omit_none" {
            continue;
        }
        if arg.name != "name" {
            let takes = if field {
                "`name: \"...\"` and `omit_none`"
            } else {
                "`name: \"...\"`"
            };
            return Err(CompileError::new(
                arg.span,
                format!("`@json` before {what} takes {takes}, not '{}'", arg.name),
            ));
        }
        let Some(AttrValue::Str(text)) = &arg.value else {
            return Err(CompileError::new(
                arg.span,
                "`name` takes a string: `@json(name: \"created_at\")`",
            ));
        };
        if text.chars().any(|c| c < ' ') {
            return Err(CompileError::new(
                arg.span,
                "a name in the JSON cannot hold a control character",
            ));
        }
        name = (text.clone(), Some(arg));
    }
    Ok(name)
}

/// The names in the JSON of a type's fields or constructors, each once.
fn json_names<'a>(
    of: impl Iterator<Item = (&'a str, &'a [Attribute])>,
    what: &str,
    plural: &str,
    rule: Option<(&str, &'a AttrArg)>,
) -> Result<Vec<String>, CompileError> {
    let mut seen: Vec<(String, &str, Option<&AttrArg>)> = Vec::new();
    for (own, attrs) in of {
        let (name, arg) = json_name(attrs, own, what, rule)?;
        if let Some((_, other, first)) = seen.iter().find(|(n, _, _)| *n == name) {
            // The error is at the later of the two that was renamed, or at
            // the rule that renamed them. Two with the same name in Ayu are
            // the type checker's to report, whether or not the type derives
            // `Json`.
            if let Some(renamed) = arg.or(*first) {
                return Err(CompileError::new(
                    renamed.span,
                    format!("two {plural} are \"{name}\" in the JSON: '{other}' and '{own}'"),
                ));
            }
        }
        seen.push((name, own, arg));
    }
    Ok(seen.into_iter().map(|(name, _, _)| name).collect())
}

/// What the `@json` of a type says, but for `names` (see `json_rule`):
/// `strict`, and `omit_none` for all its fields. A struct's may say both,
/// an enum's `strict`: no keys but its own, in its object and in the named
/// values of a constructor.
fn json_of_type(attrs: &[Attribute], is_struct: bool) -> Result<(bool, bool), CompileError> {
    let (mut strict, mut omit) = (false, false);
    for arg in json_args(attrs)? {
        if arg.name == "names" {
            continue;
        }
        let message = if arg.name != "strict" && arg.name != "omit_none" {
            let (kind, takes) = if is_struct {
                ("a struct", "`strict`, `omit_none` and `names: \"...\"`")
            } else {
                ("an enum", "`strict` and `names: \"...\"`")
            };
            format!(
                "`@json` before {kind} takes {takes}, not '{}'; `name: \"...\"` goes before a field or a constructor",
                arg.name
            )
        } else if !is_struct && arg.name == "omit_none" {
            "`omit_none` is for a struct and its fields".to_string()
        } else {
            strict |= flag(arg, "strict")?;
            omit |= flag(arg, "omit_none")?;
            continue;
        };
        return Err(CompileError::new(arg.span, message));
    }
    Ok((strict, omit))
}

/// A name in the JSON as the text of an Ayu string literal.
fn literal(s: &str) -> String {
    escape(s).replace('$', "\\$")
}

/// `"A", "B" or "C"`, as the text of a string literal.
fn one_of(names: &[String]) -> String {
    // Each as a JSON string, inside an Ayu string.
    let quoted: Vec<String> = names
        .iter()
        .map(|n| format!("\\\"{}\\\"", literal(&escape(n))))
        .collect();
    match quoted.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => quoted.join(""),
    }
}

/// The impls a struct's `derives` clause asks for. `tables` is where its fields
/// come from, if all are columns of tables.
pub fn for_struct(
    s: &StructDecl,
    packages: &Packages,
    tables: Option<&RowTables>,
) -> Result<Vec<Item>, CompileError> {
    let mut items = struct_impls(s, packages)?;
    // Another package changes a field by `with` where it may assign it
    // (`p.x = v`): it sees every one (SPEC §13.1).
    let seen = s.public
        && !s.attrs.iter().any(|a| a.name == OPAQUE_ATTR)
        && !s
            .fields
            .iter()
            .any(|f| f.attrs.iter().any(|a| a.name == PRIVATE_ATTR));
    // `With`'s methods take the fields' types as the struct names them,
    // which a re-parsed text could not (it does not see the file's imports),
    // and have names that only `x.with(field: ...)` calls them by.
    for item in &mut items {
        if let Item::Fn(f) = item
            && let Some(o) = &mut f.owner
            && o.trait_name.is_none()
            && let Some(field) = o.method.strip_prefix("with_")
            && let Some(decl) = s.fields.iter().find(|d| d.name == field)
            && let Some(p) = f.params.get_mut(1)
        {
            p.ty = decl.ty.clone();
            f.name = format!("{}.?with_{}", s.name, decl.name);
            o.method = format!("?with_{}", decl.name);
            o.public = seen;
        }
    }
    if let Some((_, at)) = s.derives.iter().find(|(n, _)| n == "Database") {
        let (name, public) = (&s.name, if s.public { "pub " } else { "" });
        items.extend(written(
            &format!(
                "impl {name} {{\n  {public}fn pool(url: Secret[String]) -> db.Options[{name}] = db.pool_of(url)\n  {public}fn pool_with(driver: db.Driver, url: Secret[String]) -> db.Options[{name}] = db.pool_of_with(driver, url)\n}}\n"
            ),
            *at,
            &[DB],
        )?);
    }
    if let Some((_, at)) = s.derives.iter().find(|(n, _)| n == "Table") {
        items.push(columns_struct(s, Vec::new(), *at));
        items.extend(source_impl(s, *at)?);
        // A table's own struct is read from the table itself.
        let own = RowTables {
            parts: vec![columns_name(&s.name)],
            from: s.fields.iter().map(|f| (0, f.name.clone())).collect(),
        };
        items.extend(row_columns(s, Some(&own))?);
    } else {
        items.extend(row_columns(s, tables)?);
    }
    items.extend(row_table(s)?);
    Ok(items)
}

/// The impls a struct's `derives` clause asks for, `With`'s parameters
/// without their types.
fn struct_impls(s: &StructDecl, packages: &Packages) -> Result<Vec<Item>, CompileError> {
    if let Some((_, at)) = s.derives.iter().find(|(n, _)| n == "Route") {
        return Err(CompileError::new(
            *at,
            "`Route` is derived for an enum, each of whose constructors is a page".to_string(),
        ));
    }
    no_route(&s.attrs)?;
    for f in &s.fields {
        no_route(&f.attrs)?;
    }
    let (table, marker) = table_of(s)?.unwrap_or_default();
    let database = database_name(s)?.unwrap_or_default();
    let columns = match s.derives.iter().any(|(n, _)| n == "Table" || n == "Row") {
        true => column_names(s)?,
        false => Vec::new(),
    };
    let fields: Vec<&str> = s.fields.iter().map(|f| f.name.as_str()).collect();
    let command = args_command(s)?;
    // The fields' names in the JSON, as the text of string literals.
    let keys: Vec<String> = json_names(
        s.fields
            .iter()
            .map(|f| (f.name.as_str(), f.attrs.as_slice())),
        "a field",
        "fields",
        json_rule(&s.attrs)?,
    )?
    .iter()
    .map(|k| literal(k))
    .collect();
    let (strict, omit_all) = json_of_type(&s.attrs, true)?;
    let xml = if s
        .derives
        .iter()
        .any(|(d, _)| XML_DERIVES.contains(&d.as_str()))
    {
        xml_struct(s)?
    } else {
        String::new()
    };
    // The fields that are left out when they are `None`.
    let mut omitted: Vec<String> = Vec::new();
    for (f, k) in s.fields.iter().zip(&keys) {
        if json_omits(&f.attrs, &f.ty)? || (omit_all && optional(&f.ty)) {
            omitted.push(format!("\"{k}\""));
        }
    }
    expand(
        &s.name,
        (&s.generics, &s.effect_params),
        &s.derives,
        packages,
        &marker,
        |name, ty| match name {
            "Json" => {
                // An object with the fields' names.
                let written: Vec<String> = fields
                    .iter()
                    .zip(&keys)
                    .map(|(f, k)| format!("(\"{k}\", json.held_value(self.{f}))"))
                    .collect();
                let read: Vec<String> = s
                    .fields
                    .iter()
                    .zip(&keys)
                    .map(|(f, k)| format!("{}: {}?", f.name, read_field("v", k, &f.ty)))
                    .collect();
                let from = if read.is_empty() {
                    format!(
                        "match v {{\n    json.Object(_) => Ok({} {{}})\n    _ => json.error(\"expected an object\")\n  }}",
                        s.name
                    )
                } else {
                    format!("Ok({} {{ {} }})", s.name, read.join(", "))
                };
                // The fields left out when `None` are the ones written as null.
                let object = if omitted.is_empty() {
                    format!("json.Object([{}])", written.join(", "))
                } else {
                    format!(
                        "json.Object(json.omit_nulls([{}], [{}]))",
                        written.join(", "),
                        omitted.join(", ")
                    )
                };
                // What the type is made of, for what reads it from something
                // that is not JSON: each field's name, and the shape of its type
                // (which the function that reads the field names).
                let shapes: Vec<String> = fields
                    .iter()
                    .zip(&keys)
                    .map(|(f, k)| format!("(\"{k}\", json.field_shape(fn(x: {ty}) {{ x.{f} }}))"))
                    .collect();
                // The same object written straight after `out`, a field
                // left out when `None` only when it is null.
                let put: Vec<String> = fields
                    .iter()
                    .zip(&keys)
                    .map(|(f, k)| {
                        if omitted.contains(&format!("\"{k}\"")) {
                            format!("    o = json.put_unless_null(o, \"{k}\", json.held_value(self.{f}), depth)\n")
                        } else if !k.contains('\\') {
                            // A key that needs no escape, written with its
                            // quotes and colon as one text.
                            format!("    o = json.put_named(o, \"\\\"{k}\\\":\", self.{f}, depth)\n")
                        } else {
                            format!("    o = json.put_field(o, \"{k}\", self.{f}, depth)\n")
                        }
                    })
                    .collect();
                // Without spaces, where no field is left out and no key needs
                // an escape, the text between the values is known here: `{"a":`,
                // `,"b":`, `}`. It is written as it is, with no test for a comma.
                let compact = if !fields.is_empty()
                    && omitted.is_empty()
                    && keys.iter().all(|k| !k.contains('\\'))
                {
                    let mut c = String::from("    if depth < 0 {\n      var c = out\n");
                    for (n, (f, k)) in fields.iter().zip(&keys).enumerate() {
                        let before = if n == 0 { "{" } else { "," };
                        c += &format!(
                            "      c = self.{f}.write_json(json.put_text(c, \"{before}\\\"{k}\\\":\"), -1)\n"
                        );
                    }
                    c += "      return c.push(125)\n    }\n";
                    c
                } else {
                    String::new()
                };
                let object = format!(
                    "{object}\n  fn write_json(self, out: Bytes, depth: Int) -> Bytes {{\n{compact}    var o = json.open_write(out)\n{}    json.close_write(o, depth)\n  }}",
                    put.concat()
                );
                let fields_shape = format!(
                    "json.Fields(fn() -> Array[(String, json.Shape)] {{ {} }})",
                    if shapes.is_empty() {
                        "[]".to_string()
                    } else {
                        format!("[{}]", shapes.join(", "))
                    }
                );
                let shape = format!(
                    "\n  fn shape(of: Option[{ty}]) -> json.Shape = {}{}",
                    named_shape(&s.name, s.generics.is_empty(), &fields_shape),
                    json_direct(s, &keys, strict, ty)
                );
                if !strict {
                    return format!(
                        "fn to_json(self) -> json.Value = {object}\n  fn from_json(v: json.Value) -> Result[{ty}, json.Error] = {from}{shape}"
                    );
                }
                // A strict type first refuses the keys that are not its fields.
                let known: Vec<String> = keys.iter().map(|k| format!("\"{k}\"")).collect();
                format!(
                    "fn to_json(self) -> json.Value = {object}\n  fn from_json(v: json.Value) -> Result[{ty}, json.Error] {{\n    let v: json.Value = v.only([{}], of: \"{}\")?\n    {from}\n  }}{shape}",
                    known.join(", "),
                    s.name
                )
            }
            "Xml" => xml.replace("{TYPE}", ty),
            "Args" => command.clone().unwrap_or_default(),
            "Table" => table.clone(),
            "Database" => format!("fn name(_of: Option[{ty}]) -> String = \"{database}\""),
            "Row" => {
                let read: Vec<String> = fields
                    .iter()
                    .zip(&columns)
                    .map(|(f, c)| format!("{f}: row.get(\"{}\")?", literal(c)))
                    .collect();
                format!(
                    "fn read_row(row: db.Cells) -> Result[{ty}, db.Error] = Ok({} {{ {} }})",
                    s.name,
                    read.join(", ")
                )
            }
            // For each field, a copy with that field replaced.
            "With" => s
                .fields
                .iter()
                .map(|f| {
                    let built: Vec<String> = fields
                        .iter()
                        .map(|g| {
                            if *g == f.name {
                                format!("{g}: {g}")
                            } else {
                                format!("{g}: self.{g}")
                            }
                        })
                        .collect();
                    // The parameter's type is the field's, put in below.
                    format!(
                        "fn with_{}(self, {}: ()) -> {ty} = {} {{ {} }}",
                        f.name,
                        f.name,
                        s.name,
                        built.join(", ")
                    )
                })
                .collect::<Vec<_>>()
                .join("\n  "),
            "Eq" => {
                let same: Vec<String> = fields
                    .iter()
                    .map(|f| format!("self.{f} == other.{f}"))
                    .collect();
                let body = if same.is_empty() {
                    "true".to_string()
                } else {
                    same.join(" && ")
                };
                format!("fn eq(self, other: Self) -> Bool = {body}")
            }
            "Ord" => {
                let pairs: Vec<(String, String)> = fields
                    .iter()
                    .map(|f| (format!("self.{f}"), format!("other.{f}")))
                    .collect();
                format!(
                    "fn compare(self, other: Self) -> Int {{\n{}\n}}",
                    lexicographic(&pairs)
                )
            }
            // Each field into the state, in order.
            "Hash" => {
                let mixed = fields
                    .iter()
                    .fold("state".to_string(), |h, f| format!("self.{f}.hash({h})"));
                format!("fn hash(self, state: HashState) -> HashState = {mixed}")
            }
            _ => {
                let shown: Vec<String> = fields
                    .iter()
                    .map(|f| format!("{f}: ${{self.{f}.shown()}}"))
                    .collect();
                let text = if shown.is_empty() {
                    s.name.clone()
                } else {
                    format!("{} {{ {} }}", s.name, shown.join(", "))
                };
                format!("fn to_string(self) -> String = \"{}\"", escape(&text))
            }
        },
    )
}

/// The impls an enum's `derives` clause asks for.
pub fn for_enum(e: &EnumDecl, packages: &Packages) -> Result<Vec<Item>, CompileError> {
    if let Some((name, at)) = e
        .derives
        .iter()
        .find(|(n, _)| matches!(n.as_str(), "Database" | "Table" | "Row"))
    {
        return Err(CompileError::new(
            *at,
            match name.as_str() {
                "Database" => {
                    "`Database` is derived for a struct without fields, which marks a database"
                        .to_string()
                }
                _ => format!("`{name}` is derived for a struct, whose fields are the columns"),
            },
        ));
    }
    no_table(&e.attrs)?;
    for v in &e.variants {
        no_table(&v.attrs)?;
    }
    if let Some((_, at)) = e.derives.iter().find(|(n, _)| n == "With") {
        return Err(CompileError::new(
            *at,
            "`With` is derived for a struct, whose fields `x.with(field: value)` changes"
                .to_string(),
        ));
    }
    let command = args_enum(e)?;
    let route = route_enum(e)?;
    // Each variant with its fields' count.
    let variants: Vec<(&Variant, usize)> = e.variants.iter().map(|v| (v, v.fields.len())).collect();
    let pattern = |v: &Variant, n: usize, prefix: &str| {
        let vars: Vec<String> = (0..n).map(|i| format!("{prefix}{i}")).collect();
        ctor(v, &vars)
    };
    let several = variants.len() > 1;
    // The constructors' names in the JSON.
    let names = json_names(
        e.variants
            .iter()
            .map(|v| (v.name.as_str(), v.attrs.as_slice())),
        "a constructor",
        "constructors",
        json_rule(&e.attrs)?,
    )?;
    let (strict, _) = json_of_type(&e.attrs, false)?;
    let newtype = e
        .attrs
        .iter()
        .any(|a| a.name == crate::parser::NEWTYPE_ATTR);
    let xml = if e
        .derives
        .iter()
        .any(|(d, _)| XML_DERIVES.contains(&d.as_str()))
    {
        xml_enum(e, newtype)?
    } else {
        String::new()
    };
    expand(
        &e.name,
        (&e.generics, &[]),
        &e.derives,
        packages,
        "",
        |name, ty| match name {
            "Args" => command.clone().unwrap_or_default(),
            "Route" => route.clone().unwrap_or_default(),
            "Json" if newtype => newtype_json(&e.variants[0].name, ty),
            "Json" => enum_json(e, &names, ty, strict) + &enum_shape(e, &names, ty),
            "Xml" => xml.replace("{TYPE}", ty),
            "Eq" => {
                let mut arms = String::new();
                for &(v, n) in &variants {
                    let same: Vec<String> = (0..n).map(|i| format!("a{i} == b{i}")).collect();
                    let same = if same.is_empty() {
                        "true".to_string()
                    } else {
                        same.join(" && ")
                    };
                    let other = if several { ", _ => false" } else { "" };
                    arms += &format!(
                        "    {} => match other {{ {} => {same}{other} }}\n",
                        pattern(v, n, "a"),
                        pattern(v, n, "b")
                    );
                }
                format!("fn eq(self, other: Self) -> Bool = match self {{\n{arms}  }}")
            }
            "Ord" => {
                // By the variants' order, then by their fields.
                let index = |of: &str| {
                    let arms: Vec<String> = variants
                        .iter()
                        .enumerate()
                        .map(|(i, &(v, n))| format!("{} => {i}", pattern(v, n, "_")))
                        .collect();
                    format!("match {of} {{ {} }}", arms.join(", "))
                };
                let mut arms = String::new();
                for &(v, n) in &variants {
                    let pairs: Vec<(String, String)> =
                        (0..n).map(|i| (format!("a{i}"), format!("b{i}"))).collect();
                    let other = if several { ", _ => 0" } else { "" };
                    arms += &format!(
                        "    {} => match other {{ {} => {{\n{}\n}}{other} }}\n",
                        pattern(v, n, "a"),
                        pattern(v, n, "b"),
                        lexicographic(&pairs)
                    );
                }
                if several {
                    format!(
                        "fn compare(self, other: Self) -> Int {{\n  let i = {}\n  let j = {}\n  if i != j {{ i - j }} else {{ match self {{\n{arms}  }} }}\n}}",
                        wild(&index("self")),
                        wild(&index("other"))
                    )
                } else {
                    format!("fn compare(self, other: Self) -> Int = match self {{\n{arms}  }}")
                }
            }
            // Which variant it is, then its fields, in order.
            "Hash" => {
                let mut arms = String::new();
                for (i, &(v, n)) in variants.iter().enumerate() {
                    let mixed =
                        (0..n).fold(format!("{i}.hash(state)"), |h, k| format!("a{k}.hash({h})"));
                    arms += &format!("    {} => {mixed}\n", pattern(v, n, "a"));
                }
                format!("fn hash(self, state: HashState) -> HashState = match self {{\n{arms}  }}")
            }
            _ => {
                let mut arms = String::new();
                for &(v, n) in &variants {
                    let shown: Vec<String> = (0..n).map(|i| format!("${{a{i}.shown()}}")).collect();
                    let text = if n == 0 {
                        v.name.clone()
                    } else {
                        format!("{}({})", v.name, shown.join(", "))
                    };
                    arms += &format!("    {} => \"{}\"\n", pattern(v, n, "a"), escape(&text));
                }
                format!("fn to_string(self) -> String = match self {{\n{arms}  }}")
            }
        },
    )
}

/// `to_json` and `from_json` for an enum.
///
/// An enum none of whose constructors holds a value is a string, the
/// constructor's name. Any other is an object with the name in `"type"` and
/// what the constructor holds in `"value"`: the value itself if it holds
/// one, an object if its values are named, and an array otherwise.
/// A newtype's JSON is the JSON of the value it wraps, and so is its shape.
fn newtype_json(name: &str, ty: &str) -> String {
    format!(
        "fn to_json(self) -> json.Value = self.0.to_json()\n  fn from_json(v: json.Value) -> Result[{ty}, json.Error] = Ok({name}(json.from(v)?))\n  fn shape(of: Option[{ty}]) -> json.Shape = json.field_shape(fn(x: {ty}) {{ x.0 }})"
    )
}

fn enum_json(e: &EnumDecl, names: &[String], ty: &str, strict: bool) -> String {
    let plain = e.variants.iter().all(|v| v.fields.is_empty());
    let mut write = String::new();
    let mut read = String::new();
    for (v, key) in e.variants.iter().zip(names) {
        // The name in the JSON, as the text of a string literal.
        let key = literal(key);
        let name = &v.name;
        let n = v.fields.len();
        let vars: Vec<String> = (0..n).map(|i| format!("a{i}")).collect();
        let named: Option<Vec<&str>> = v.fields.iter().map(|(f, _)| f.as_deref()).collect();
        if n == 0 {
            let written = if plain {
                format!("json.String(\"{key}\")")
            } else {
                format!("json.Object([(\"type\", json.String(\"{key}\"))])")
            };
            write += &format!("    {name} => {written}\n");
            read += &format!("    if name == \"{key}\" {{ return Ok({name}) }}\n");
            continue;
        }
        // What the constructor holds, as JSON, and each of its values read
        // from `value`, the JSON of the object's field "value".
        let (held, before, values): (String, String, Vec<String>) = if let Some(fields) = named {
            let pairs: Vec<String> = fields
                .iter()
                .zip(&vars)
                .map(|(f, a)| format!("(\"{f}\", json.held_value({a}))"))
                .collect();
            let values = fields
                .iter()
                .zip(&v.fields)
                .map(|(f, (_, t))| {
                    format!("json.inside(\"value\", {})?", read_field("value", f, t))
                })
                .collect();
            // A strict enum refuses the keys that are not the constructor's.
            let only = if strict {
                let known: Vec<String> = fields.iter().map(|f| format!("\"{f}\"")).collect();
                format!(
                    "\n      let value: json.Value = json.inside(\"value\", value.only([{}], of: \"{name}\"))?",
                    known.join(", ")
                )
            } else {
                String::new()
            };
            (
                format!("json.Object([{}])", pairs.join(", ")),
                format!("let value: json.Value = v.field(\"value\")?{only}"),
                values,
            )
        } else if n == 1 {
            (
                "json.held_value(a0)".to_string(),
                String::new(),
                vec![format!("{}?", read_field("v", "value", &v.fields[0].1))],
            )
        } else {
            let items: Vec<String> = vars
                .iter()
                .map(|a| format!("json.held_value({a})"))
                .collect();
            let values = (0..n)
                .map(|i| format!("json.inside(\"value\", value.nth({i}))?"))
                .collect();
            (
                format!("json.Array([{}])", items.join(", ")),
                format!(
                    "let all: json.Value = v.field(\"value\")?\n      let value: json.Value = json.inside(\"value\", all.tuple({n}))?"
                ),
                values,
            )
        };
        write += &format!(
            "    {} => json.Object([(\"type\", json.String(\"{key}\")), (\"value\", {held})])\n",
            ctor(v, &vars)
        );
        read += &format!(
            "    if name == \"{key}\" {{\n      {before}\n      return Ok({})\n    }}\n",
            ctor(v, &values)
        );
    }
    let (name, unknown) = if plain {
        ("json.from(v)?", "json.other_name")
    } else {
        (
            "v.field(\"type\")?",
            "json.inside(\"type\", json.other_name",
        )
    };
    let close = if plain { "" } else { ")" };
    // A strict enum's object has no keys but `type` and `value`.
    let outer = if strict && !plain {
        format!(
            "    let v: json.Value = v.only([\"type\", \"value\"], of: \"{}\")?\n",
            e.name
        )
    } else {
        String::new()
    };
    format!(
        "fn to_json(self) -> json.Value = match self {{\n{write}  }}\n  fn from_json(v: json.Value) -> Result[{ty}, json.Error] {{\n{outer}    let name: String = {name}\n{read}    {unknown}(\"{}\", name: name){close}\n  }}",
        one_of(names)
    )
}

/// A type's shape in its name (`json.Named`), so that what is made of it
/// can say where it holds itself; a generic type's name is not one type's.
fn named_shape(name: &str, concrete: bool, shape: &str) -> String {
    if concrete {
        format!("json.Named(\"{name}\", {shape})")
    } else {
        shape.to_string()
    }
}

/// What an enum's JSON is made of: one of its names, or for one with values,
/// `{"type": name}` with what each variant holds as `"value"`. A value is
/// found by a `match`, whose type is what the variant holds.
fn enum_shape(e: &EnumDecl, names: &[String], ty: &str) -> String {
    let plain = e.variants.iter().all(|v| v.fields.is_empty());
    let all = if plain {
        let keys: Vec<String> = names
            .iter()
            .map(|k| format!("\"{}\"", literal(k)))
            .collect();
        format!("json.Choice([{}])", keys.join(", "))
    } else {
        let only = e.variants.len() == 1;
        let each: Vec<String> = e
            .variants
            .iter()
            .zip(names)
            .map(|(v, key)| {
                let key = literal(key);
                let n = v.fields.len();
                // The shape of the variant's `i`th value.
                let held = |i: usize| {
                    let pats: Vec<String> = (0..n)
                        .map(|j| if j == i { "a" } else { "_" }.to_string())
                        .collect();
                    let other = if only { "" } else { "\n _ => None" };
                    format!(
                        "json.held_shape(fn(x: {ty}) {{ match x {{\n {} => Some(a){other}\n }} }})",
                        ctor(v, &pats)
                    )
                };
                let named: Option<Vec<&str>> = v.fields.iter().map(|(f, _)| f.as_deref()).collect();
                let value = match named {
                    _ if n == 0 => "None".to_string(),
                    Some(fields) => {
                        let pairs: Vec<String> = fields
                            .iter()
                            .enumerate()
                            .map(|(i, f)| format!("(\"{f}\", {})", held(i)))
                            .collect();
                        format!(
                            "Some(json.Fields(fn() -> Array[(String, json.Shape)] {{ [{}] }}))",
                            pairs.join(", ")
                        )
                    }
                    None if n == 1 => format!("Some({})", held(0)),
                    None => "Some(json.Plain)".to_string(),
                };
                format!("(\"{key}\", {value})")
            })
            .collect();
        format!("json.Tagged([{}])", each.join(", "))
    };
    format!(
        "\n  fn shape(of: Option[{ty}]) -> json.Shape = {}",
        named_shape(&e.name, e.generics.is_empty(), &all)
    )
}

/// A pattern's numbered wildcards (`_0`) as plain `_`.
fn wild(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        out.push(c);
        if c == '_' {
            while chars.peek().is_some_and(|d| d.is_ascii_digit()) {
                chars.next();
            }
        }
    }
    out
}

/// Compares pairs in order: the first that differ decide.
fn lexicographic(pairs: &[(String, String)]) -> String {
    let mut out = String::from("  var c = 0\n");
    for (i, (a, b)) in pairs.iter().enumerate() {
        if i == 0 {
            out += &format!("  c = {a}.compare({b})\n");
        } else {
            out += &format!("  if c == 0 {{ c = {a}.compare({b}) }}\n");
        }
    }
    out + "  c"
}

/// A type's name in generated string literals: Ayu escapes `\` and `"`.
fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Checks a `derives` clause: each trait can be derived, none twice, and
/// `std/json` is imported for its traits.
pub fn check_clause(derives: &[(String, Span)], packages: &Packages) -> Result<(), CompileError> {
    for (i, (name, span)) in derives.iter().enumerate() {
        if !DERIVABLE.contains(&name.as_str()) {
            return Err(CompileError::new(
                *span,
                format!(
                    "cannot derive '{name}'; what can be derived is Eq, Ord, Hash, Show, Json, FromJson, ToJson, Xml, FromXml, ToXml, Args, Route, Database, Table, Row and With"
                ),
            ));
        }
        let json = JSON_DERIVES.contains(&name.as_str());
        let xml = XML_DERIVES.contains(&name.as_str());
        // (`Json` is `ToJson` and `FromJson`: with either, one is derived
        // twice; and so is `Xml`.)
        if derives[..i].iter().any(|(n, _)| {
            n == name
                || (json && JSON_DERIVES.contains(&n.as_str()) && (n == "Json" || name == "Json"))
                || (xml && XML_DERIVES.contains(&n.as_str()) && (n == "Xml" || name == "Xml"))
        }) {
            return Err(CompileError::new(
                *span,
                format!("'{name}' is derived twice"),
            ));
        }
        if name == "Args" && !packages.values().any(|path| path == ARGS.1) {
            return Err(CompileError::new(
                *span,
                "`Args` is the trait of the standard package: to derive it, add `import \"std/args\"`".to_string(),
            ));
        }
        if name == "Route" && !packages.values().any(|path| path == URL.1) {
            return Err(CompileError::new(
                *span,
                "`Route` is the trait of the standard package: to derive it, add `import \"std/url\"`".to_string(),
            ));
        }
        if matches!(name.as_str(), "Database" | "Table" | "Row")
            && !packages.values().any(|path| path == DB.1)
        {
            return Err(CompileError::new(
                *span,
                format!(
                    "`{name}` is of the standard package: to derive it, add `import \"std/db\"`"
                ),
            ));
        }
        if json && !packages.values().any(|path| path == JSON.1) {
            return Err(CompileError::new(
                *span,
                format!(
                    "`{name}` is the trait of the standard package: to derive it, add `import \"std/json\"`"
                ),
            ));
        }
        if xml && !packages.values().any(|path| path == XML.1) {
            return Err(CompileError::new(
                *span,
                format!(
                    "`{name}` is the trait of the standard package: to derive it, add `import \"std/xml\"`"
                ),
            ));
        }
    }
    Ok(())
}

/// Parses the impl of each derived trait; `method` writes the trait's method.
/// The type's own variables are its type parameters, each of which needs the
/// trait too, and its capability variable, which nothing is asked of.
fn expand(
    type_name: &str,
    (generics, capabilities): (&[String], &[String]),
    derives: &[(String, Span)],
    packages: &Packages,
    marker: &str,
    method: impl Fn(&str, &str) -> String,
) -> Result<Vec<Item>, CompileError> {
    check_clause(derives, packages)?;
    let listed = |types: Vec<String>| match [types, capabilities.to_vec()].concat() {
        all if all.is_empty() => String::new(),
        all => format!("[{}]", all.join(", ")),
    };
    let mut items = Vec::new();
    for (name, span) in derives {
        let json = JSON_DERIVES.contains(&name.as_str());
        let xml = XML_DERIVES.contains(&name.as_str());
        let ty = format!("{type_name}{}", listed(generics.to_vec()));
        // The traits to implement, and the method of each.
        let impls: Vec<(String, String)> = if json {
            let both = method("Json", &ty);
            let wanted: &[&str] = if name == "Json" {
                &JSON_DERIVES[1..]
            } else {
                &[name.as_str()]
            };
            wanted
                .iter()
                .map(|t| (format!("json.{t}"), json_half(&both, t)))
                .collect()
        } else if xml {
            let both = method("Xml", &ty);
            let wanted: &[&str] = if name == "Xml" {
                &XML_DERIVES[1..]
            } else {
                &[name.as_str()]
            };
            wanted
                .iter()
                .map(|t| (format!("xml.{t}"), xml_half(&both, t)))
                .collect()
        } else if name == "Args" {
            vec![(format!("{}.Args", ARGS.0), method(name, &ty))]
        } else if name == "Route" {
            vec![(format!("{}.Route", URL.0), method(name, &ty))]
        } else if name == "Database" || name == "Row" {
            vec![(format!("{}.{name}", DB.0), method(name, &ty))]
        } else {
            vec![(name.clone(), method(name, &ty))]
        };
        for (name, body) in impls {
            // `With` and `Table` are no traits: their methods are the type's own.
            let with = name == "With" || name == "Table";
            let params = listed(if with {
                generics.to_vec()
            } else {
                generics.iter().map(|g| format!("{g}: {name}")).collect()
            });
            let src = if with {
                format!("impl{params} {ty} {{\n  {body}\n}}\n")
            } else {
                format!("impl{params} {name} for {ty} {{\n  {body}\n}}\n")
            };
            let mut tokens = crate::lexer::lex(&src).map_err(|e| internal(*span, &src, e))?;
            for t in &mut tokens {
                t.span = *span;
            }
            let program = if json {
                crate::parser::parse_written(tokens, &src, &[JSON])
            } else if xml {
                crate::parser::parse_written(tokens, &src, &[XML])
            } else if name.starts_with(ARGS.0) {
                crate::parser::parse_written(tokens, &src, &[ARGS])
            } else if name.starts_with(URL.0) {
                crate::parser::parse_written(tokens, &src, &[URL])
            } else if name == "Table" || name.starts_with("db.") {
                crate::parser::parse_written(tokens, &src, &[DB, ("marker", split_name(marker).0)])
            } else {
                crate::parser::parse(tokens, &src)
            }
            .map_err(|e| internal(*span, &src, e))?;
            let mut written = program.items;
            for item in &mut written {
                if let Item::Fn(f) = item
                    && let Some(owner) = &mut f.owner
                {
                    owner.derived = true;
                }
            }
            items.extend(written);
        }
    }
    Ok(items)
}

/// The method of one of `std/json`'s traits, from the two written for a type:
/// `to_json`, then `from_json`.
fn json_half(both: &str, of: &str) -> String {
    const READ: &str = "\n  fn from_json(";
    let at = both.find(READ).unwrap_or(both.len());
    if of == "ToJson" {
        both[..at].to_string()
    } else {
        both[at..].trim_start().to_string()
    }
}

/// The methods of one of `std/xml`'s traits, from those written for a type:
/// `to_xml` and `xml_name`, then `from_xml`.
fn xml_half(both: &str, of: &str) -> String {
    const READ: &str = "\n  fn from_xml(";
    let at = both.find(READ).unwrap_or(both.len());
    if of == "ToXml" {
        both[..at].to_string()
    } else {
        both[at..].trim_start().to_string()
    }
}

/// Where a field of a struct that derives `Xml` is.
#[derive(PartialEq)]
enum XmlPlace {
    /// An element it holds (the default).
    Child,
    /// An attribute: `@xml(attr)`.
    Attr,
    /// The text it holds: `@xml(text)`.
    Text,
}

/// The arguments of a declaration's `@xml` attributes: an argument given
/// twice is an error.
fn xml_args(attrs: &[Attribute]) -> Result<Vec<&AttrArg>, CompileError> {
    let mut args: Vec<&AttrArg> = Vec::new();
    for arg in attrs
        .iter()
        .filter(|a| a.name == "xml")
        .flat_map(|a| &a.args)
    {
        if args.iter().any(|other| other.name == arg.name) {
            return Err(CompileError::new(
                arg.span,
                format!("'{}' is given twice", arg.name),
            ));
        }
        args.push(arg);
    }
    Ok(args)
}

/// The text of an `@xml` argument that takes one, as `name: "item"`.
fn xml_text(arg: &AttrArg) -> Result<String, CompileError> {
    match &arg.value {
        Some(AttrValue::Str(s)) if !s.is_empty() => Ok(s.clone()),
        _ => Err(CompileError::new(
            arg.span,
            format!(
                "`{}` takes a string that is not empty: `@xml({}: \"...\")`",
                arg.name, arg.name
            ),
        )),
    }
}

/// Whether an XML name is one: a local name has no `:` (a namespace is
/// given by `space`), and starts as XML names do.
fn xml_local(arg: &AttrArg, s: &str) -> Result<(), CompileError> {
    // (A character past ASCII is taken, as XML takes most of them.)
    let first = s.chars().next().unwrap_or(' ');
    let ok = (first.is_ascii_alphabetic() || first == '_' || !first.is_ascii())
        && s.chars().all(|c| {
            c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.' || !c.is_ascii()
        });
    if ok {
        Ok(())
    } else {
        Err(CompileError::new(
            arg.span,
            "`name` is an XML name without a prefix (a namespace is `space: \"uri\"`)".to_string(),
        ))
    }
}

/// `to_xml`, `xml_name` and `from_xml` for a struct, with `{TYPE}` for its
/// type. A field is an element it holds, of the field's name, unless it says
/// `@xml(attr)` or `@xml(text)`; `Option[...]` may be missing, and
/// `Array[...]` is each element of that name.
fn xml_struct(s: &StructDecl) -> Result<String, CompileError> {
    let (space, local, strict) = xml_of_type(&s.attrs, &s.name, "a struct")?;
    let mut write = vec!["var out = e".to_string()];
    let mut read = Vec::new();
    let (mut attrs, mut children) = (Vec::new(), Vec::new());
    let mut text: Option<Span> = None;
    for f in &s.fields {
        let (mut place, mut fspace, mut flocal) = (XmlPlace::Child, String::new(), f.name.clone());
        for arg in xml_args(&f.attrs)? {
            match arg.name.as_str() {
                "attr" | "text" if arg.value.is_none() => {
                    if place != XmlPlace::Child {
                        return Err(CompileError::new(
                            arg.span,
                            "a field is an attribute or the text, not both".to_string(),
                        ));
                    }
                    place = if arg.name == "attr" {
                        XmlPlace::Attr
                    } else {
                        XmlPlace::Text
                    };
                    if place == XmlPlace::Text {
                        if text.is_some() {
                            return Err(CompileError::new(
                                arg.span,
                                "one field of a struct is its text, not two".to_string(),
                            ));
                        }
                        text = Some(arg.span);
                    }
                }
                "name" => {
                    flocal = xml_text(arg)?;
                    xml_local(arg, &flocal)?;
                }
                "space" => fspace = xml_text(arg)?,
                _ => {
                    return Err(CompileError::new(
                        arg.span,
                        format!(
                            "`@xml` before a field takes `attr`, `text`, `name: \"...\"` and `space: \"...\"`, not '{}'",
                            arg.name
                        ),
                    ));
                }
            }
        }
        let many = matches!(&f.ty, TypeExpr::Named(n, _, _) if n == "Array");
        let maybe = optional(&f.ty);
        let at = |what: &str| -> Result<(), CompileError> {
            Err(CompileError::new(
                f.span,
                format!(
                    "{what}: '{}' is {}",
                    f.name,
                    if many { "an Array" } else { "an Option" }
                ),
            ))
        };
        if place == XmlPlace::Text && (many || maybe) {
            at("the text of an element is one value")?;
        }
        if place == XmlPlace::Attr && many {
            at("an attribute is one value")?;
        }
        let (sp, lo, name) = (literal(&fspace), literal(&flocal), &f.name);
        let named = format!("xml.Name {{ space: \"{sp}\", local: \"{lo}\" }}");
        match place {
            XmlPlace::Attr => {
                attrs.push(named);
                if maybe {
                    write.push(format!(
                        "match self.{name} {{\n      Some(x) => out = xml.with_attr_value(out, \"{sp}\", \"{lo}\", x)\n      None => {{}}\n    }}"
                    ));
                    read.push(format!(
                        "{name}: xml.maybe_attr_value(e, \"{sp}\", \"{lo}\")?"
                    ));
                } else {
                    write.push(format!(
                        "out = xml.with_attr_value(out, \"{sp}\", \"{lo}\", self.{name})"
                    ));
                    read.push(format!("{name}: xml.attr_value(e, \"{sp}\", \"{lo}\")?"));
                }
            }
            XmlPlace::Text => {
                write.push(format!("out = xml.with_text_value(out, self.{name})"));
                read.push(format!("{name}: xml.text_value(e)?"));
            }
            XmlPlace::Child => {
                children.push(named);
                if many {
                    write.push(format!(
                        "for x in self.{name} {{\n      out = xml.with_child_value(out, \"{sp}\", \"{lo}\", x)\n    }}"
                    ));
                    read.push(format!("{name}: xml.child_values(e, \"{sp}\", \"{lo}\")?"));
                } else if maybe {
                    write.push(format!(
                        "match self.{name} {{\n      Some(x) => out = xml.with_child_value(out, \"{sp}\", \"{lo}\", x)\n      None => {{}}\n    }}"
                    ));
                    read.push(format!(
                        "{name}: xml.maybe_child_value(e, \"{sp}\", \"{lo}\")?"
                    ));
                } else {
                    write.push(format!(
                        "out = xml.with_child_value(out, \"{sp}\", \"{lo}\", self.{name})"
                    ));
                    read.push(format!("{name}: xml.child_value(e, \"{sp}\", \"{lo}\")?"));
                }
            }
        }
    }
    write.push("out".to_string());
    let check = if strict {
        format!(
            "\n    xml.only_known(e, [{}], [{}])?",
            attrs.join(", "),
            children.join(", ")
        )
    } else {
        String::new()
    };
    let value = if read.is_empty() {
        s.name.clone() + " {}"
    } else {
        format!("{} {{ {} }}", s.name, read.join(", "))
    };
    Ok(format!(
        "fn to_xml(self, e: xml.Element) -> xml.Element {{\n    {}\n  }}\n  fn xml_name(of: Option[{{TYPE}}]) -> xml.Name = xml.Name {{ space: \"{}\", local: \"{}\" }}\n  fn from_xml(e: xml.Element) -> Result[{{TYPE}}, xml.Error] {{{check}\n    Ok({value})\n  }}",
        write.join("\n    "),
        literal(&space),
        literal(&local)
    ))
}

/// The name and namespace an `@xml` before a type gives it (its own name if
/// none), and whether it says `strict`.
fn xml_of_type(
    attrs: &[Attribute],
    own: &str,
    what: &str,
) -> Result<(String, String, bool), CompileError> {
    let (mut space, mut local, mut strict) = (String::new(), own.to_string(), false);
    for arg in xml_args(attrs)? {
        match arg.name.as_str() {
            "name" => {
                local = xml_text(arg)?;
                xml_local(arg, &local)?;
            }
            "space" => space = xml_text(arg)?,
            "strict" if arg.value.is_none() => strict = true,
            _ => {
                return Err(CompileError::new(
                    arg.span,
                    format!(
                        "`@xml` before {what} takes `name: \"...\"`, `space: \"...\"` and `strict`, not '{}'",
                        arg.name
                    ),
                ));
            }
        }
    }
    Ok((space, local, strict))
}

/// `to_xml`, `xml_name` and `from_xml` for an enum, with `{TYPE}` for its
/// type. One none of whose constructors holds a value is text, the
/// constructor's name; any other holds one element, named for the
/// constructor, with what it holds: one value written in it, or named
/// values as elements of their names. A newtype is the value it wraps.
fn xml_enum(e: &EnumDecl, newtype: bool) -> Result<String, CompileError> {
    let (space, local, strict) = xml_of_type(&e.attrs, &e.name, "an enum")?;
    let name = format!(
        "fn xml_name(of: Option[{{TYPE}}]) -> xml.Name = xml.Name {{ space: \"{}\", local: \"{}\" }}",
        literal(&space),
        literal(&local)
    );
    if newtype {
        return Ok(format!(
            "fn to_xml(self, e: xml.Element) -> xml.Element = self.0.to_xml(e)\n  {name}\n  fn from_xml(e: xml.Element) -> Result[{{TYPE}}, xml.Error] = Ok({}(xml.from_element(e)?))",
            e.variants[0].name
        ));
    }
    let plain = e.variants.iter().all(|v| v.fields.is_empty());
    // Each constructor's namespace and name in the XML.
    let mut names: Vec<(String, String)> = Vec::new();
    for v in &e.variants {
        let (mut vspace, mut vlocal) = (String::new(), v.name.clone());
        for arg in xml_args(&v.attrs)? {
            match arg.name.as_str() {
                "name" => {
                    vlocal = xml_text(arg)?;
                    if !plain {
                        xml_local(arg, &vlocal)?;
                    }
                }
                "space" if !plain => vspace = xml_text(arg)?,
                _ => {
                    let takes = if plain {
                        "`name: \"...\"` (its text)"
                    } else {
                        "`name: \"...\"` and `space: \"...\"`"
                    };
                    return Err(CompileError::new(
                        arg.span,
                        format!(
                            "`@xml` before a constructor takes {takes}, not '{}'",
                            arg.name
                        ),
                    ));
                }
            }
        }
        if v.fields.len() > 1 && v.fields.iter().any(|(n, _)| n.is_none()) {
            return Err(CompileError::new(
                v.span,
                format!(
                    "'{}' holds {} values without names, and its XML would not say which is which: name them, as `{}(a: ..., b: ...)`",
                    v.name,
                    v.fields.len(),
                    v.name
                ),
            ));
        }
        if names.iter().any(|(s, l)| *l == vlocal && *s == vspace) {
            return Err(CompileError::new(
                v.span,
                format!(
                    "two constructors are '{vlocal}' in the XML: give one another with `@xml(name: \"...\")`"
                ),
            ));
        }
        names.push((vspace, vlocal));
    }
    let vars = |n: usize| -> Vec<String> { (0..n).map(|i| format!("v{i}")).collect() };
    if plain {
        let texts: Vec<String> = names
            .iter()
            .map(|(_, l)| format!("\"{}\"", literal(l)))
            .collect();
        let write: Vec<String> = e
            .variants
            .iter()
            .zip(&texts)
            .map(|(v, t)| format!("{} => {t}", v.name))
            .collect();
        let mut read: Vec<String> = e
            .variants
            .iter()
            .enumerate()
            .map(|(i, v)| format!("{i} => Ok({})", v.name))
            .collect();
        if let Some(last) = read.last_mut() {
            *last = format!("_ => Ok({})", e.variants[e.variants.len() - 1].name);
        }
        return Ok(format!(
            "fn to_xml(self, e: xml.Element) -> xml.Element = e.with_text(match self {{ {} }})\n  {name}\n  fn from_xml(e: xml.Element) -> Result[{{TYPE}}, xml.Error] = match xml.text_choice(e, [{}])? {{\n    {}\n  }}",
            write.join(", "),
            texts.join(", "),
            read.join("\n    ")
        ));
    }
    let mut write: Vec<String> = Vec::new();
    let mut read: Vec<String> = Vec::new();
    for (i, (v, (sp, lo))) in e.variants.iter().zip(&names).enumerate() {
        let (sp, lo) = (literal(sp), literal(lo));
        let values = vars(v.fields.len());
        let pattern = ctor(v, &values);
        let fun = "fn() -> Result[{TYPE}, xml.Error]";
        let (made, value) = match v.fields.as_slice() {
            [] => (
                format!("e.with_child(xml.new_child(e, \"{sp}\", \"{lo}\"))"),
                format!("Ok({})", v.name),
            ),
            [(None, _)] => (
                format!("xml.with_child_value(e, \"{sp}\", \"{lo}\", v0)"),
                format!(
                    "xml.within(c, {fun} {{ Ok({}(xml.from_element(c)?)) }})",
                    v.name
                ),
            ),
            fields => {
                let mut inner = format!("xml.new_child(e, \"{sp}\", \"{lo}\")");
                let mut got: Vec<String> = Vec::new();
                let mut known: Vec<String> = Vec::new();
                for ((f, ty), x) in fields.iter().zip(&values) {
                    let f = f.as_deref().unwrap_or_default();
                    let many = matches!(ty, TypeExpr::Named(n, _, _) if n == "Array");
                    let how = if many {
                        "child_values"
                    } else if optional(ty) {
                        "maybe_child_value"
                    } else {
                        "child_value"
                    };
                    inner = if many {
                        format!("xml.with_child_values({inner}, \"\", \"{f}\", {x})")
                    } else if optional(ty) {
                        format!("xml.with_maybe_child_value({inner}, \"\", \"{f}\", {x})")
                    } else {
                        format!("xml.with_child_value({inner}, \"\", \"{f}\", {x})")
                    };
                    got.push(format!("{f}: xml.{how}(c, \"\", \"{f}\")?"));
                    known.push(format!("xml.Name {{ space: \"\", local: \"{f}\" }}"));
                }
                let check = if strict {
                    format!("xml.only_known(c, [], [{}])?\n      ", known.join(", "))
                } else {
                    String::new()
                };
                (
                    format!("e.with_child({inner})"),
                    format!(
                        "xml.within(c, {fun} {{\n      {check}Ok({}({}))\n    }})",
                        v.name,
                        got.join(", ")
                    ),
                )
            }
        };
        write.push(format!("{pattern} => {made}"));
        let arm = if i + 1 == e.variants.len() {
            "_".to_string()
        } else {
            i.to_string()
        };
        read.push(format!("{arm} => {value}"));
    }
    let choices: Vec<String> = names
        .iter()
        .map(|(s, l)| {
            format!(
                "xml.Name {{ space: \"{}\", local: \"{}\" }}",
                literal(s),
                literal(l)
            )
        })
        .collect();
    Ok(format!(
        "fn to_xml(self, e: xml.Element) -> xml.Element = match self {{\n    {}\n  }}\n  {name}\n  fn from_xml(e: xml.Element) -> Result[{{TYPE}}, xml.Error] {{\n    let (i, c) = xml.choice(e, [{}], {strict})?\n    match i {{\n    {}\n    }}\n  }}",
        write.join("\n    "),
        choices.join(", "),
        read.join("\n    ")
    ))
}

fn internal(at: Span, src: &str, e: CompileError) -> CompileError {
    CompileError::new(
        at,
        format!("internal error deriving: {} in\n{src}", e.message),
    )
}

/// The names of a struct's fields in its JSON, in the fields' order: what
/// `derives Json` reads and writes them as.
pub fn json_keys(s: &StructDecl) -> Result<Vec<String>, CompileError> {
    json_names(
        s.fields
            .iter()
            .map(|f| (f.name.as_str(), f.attrs.as_slice())),
        "a field",
        "fields",
        json_rule(&s.attrs)?,
    )
}

/// An error if `attrs` has an `@arg`: it is for a struct that derives `Args`
/// and its fields.
fn no_arg(attrs: &[Attribute]) -> Result<(), CompileError> {
    match attrs.iter().find(|a| a.name == "arg") {
        Some(a) => Err(CompileError::new(
            a.span,
            "`@arg` is for a type that derives Args, its fields and its constructors".to_string(),
        )),
        None => Ok(()),
    }
}

/// The arguments of a declaration's `@arg` lines; one given twice is an error.
fn arg_args(attrs: &[Attribute]) -> Result<Vec<&AttrArg>, CompileError> {
    let mut args: Vec<&AttrArg> = Vec::new();
    for arg in attrs
        .iter()
        .filter(|a| a.name == "arg")
        .flat_map(|a| &a.args)
    {
        if args.iter().any(|other| other.name == arg.name) {
            return Err(CompileError::new(
                arg.span,
                format!("'{}' is given twice", arg.name),
            ));
        }
        args.push(arg);
    }
    Ok(args)
}

/// The text of an `@arg` argument that is a string without control
/// characters, or an error that shows how it is written.
fn arg_text(arg: &AttrArg) -> Result<String, CompileError> {
    match &arg.value {
        Some(AttrValue::Str(text)) if !text.bytes().any(|b| b < 32) => Ok(text.clone()),
        _ => Err(CompileError::new(
            arg.span,
            format!("`{0}` is a line of text: `@arg({0}: \"...\")`", arg.name),
        )),
    }
}

/// How a field of a type is given on the command line: `Bool` is a flag,
/// `Option` may be left out, `Array` may be given again; any other once.
fn arg_kind(ty: &TypeExpr) -> &'static str {
    match ty {
        TypeExpr::Named(n, args, _) if n == "Bool" && args.is_empty() => "Flag",
        TypeExpr::Named(n, _, _) if n == "Option" => "Maybe",
        TypeExpr::Named(n, _, _) if n == "Array" => "Many",
        _ => "One",
    }
}

/// The methods of `Args` for a struct that derives it; `None` for one that does not, which may have no `@arg`.
fn args_command(s: &StructDecl) -> Result<Option<String>, CompileError> {
    if !s.derives.iter().any(|(n, _)| n == "Args") {
        no_arg(&s.attrs)?;
        for f in &s.fields {
            no_arg(&f.attrs)?;
        }
        return Ok(None);
    }
    if let Some((_, span)) = s.derives.iter().find(|(n, _)| n == "Args")
        && !s.generics.is_empty()
    {
        return Err(CompileError::new(
            *span,
            "`Args` is derived for a struct without type parameters".to_string(),
        ));
    }
    // The program's name and what it does, from the struct's `@arg`.
    let (name, about) = program_of(&s.attrs, &s.name, "a struct")?;
    let mut options: Vec<String> = Vec::new();
    let mut reads: Vec<String> = Vec::new();
    let mut shorts: Vec<String> = Vec::new();
    // The kinds of the positional arguments so far: once, then maybe, then
    // all the rest, in that order.
    let mut places: Vec<&str> = Vec::new();
    // The field `@arg(command)`, and its type: the program's commands,
    // which come after its options.
    let mut command: Option<(&str, String)> = None;
    for f in &s.fields {
        let kind = arg_kind(&f.ty);
        let mut positional = false;
        let mut short = String::new();
        let mut help = String::new();
        let attrs = arg_args(&f.attrs)?;
        if let Some(arg) = attrs.iter().find(|a| a.name == "command") {
            if arg.value.is_some() || attrs.len() > 1 {
                return Err(CompileError::new(
                    arg.span,
                    "`command` takes no value, and nothing beside it: `@arg(command)`".to_string(),
                ));
            }
            if command.is_some() {
                return Err(CompileError::new(
                    arg.span,
                    "a program has one field of commands".to_string(),
                ));
            }
            if kind != "One" {
                return Err(CompileError::new(
                    arg.span,
                    "the field of commands is of an enum that derives Args, given once".to_string(),
                ));
            }
            command = Some((&f.name, written_type(&f.ty, f.span)?));
            continue;
        }
        for arg in attrs {
            match arg.name.as_str() {
                "positional" => {
                    if arg.value.is_some() {
                        return Err(CompileError::new(
                            arg.span,
                            "`positional` takes no value: `@arg(positional)`".to_string(),
                        ));
                    }
                    let wrong = match (kind, places.last()) {
                        ("Flag", _) => Some("a `Bool` is a flag, and cannot be positional"),
                        (_, Some(&"Many")) => {
                            Some("a positional argument after one that takes all the rest")
                        }
                        ("One", Some(&"Maybe")) => Some(
                            "a positional argument that is required after one that may be left out",
                        ),
                        _ => None,
                    };
                    if let Some(why) = wrong {
                        return Err(CompileError::new(arg.span, why.to_string()));
                    }
                    places.push(kind);
                    positional = true;
                }
                "short" => {
                    let letter = arg_text(arg)?;
                    if letter.len() != 1
                        || !letter.bytes().all(|b| b.is_ascii_alphanumeric())
                        || letter == "h"
                    {
                        return Err(CompileError::new(
                            arg.span,
                            "`short` is one letter or digit, and not `h`, which is the help: `@arg(short: \"j\")`".to_string(),
                        ));
                    }
                    if shorts.contains(&letter) {
                        return Err(CompileError::new(
                            arg.span,
                            format!("`-{letter}` is another field's"),
                        ));
                    }
                    shorts.push(letter.clone());
                    short = letter;
                }
                "help" => help = arg_text(arg)?,
                other => {
                    return Err(CompileError::new(
                        arg.span,
                        format!(
                            "`@arg` on a field takes `positional`, `short`, `help` and `command`, not `{other}`"
                        ),
                    ));
                }
            }
        }
        if positional && !short.is_empty() {
            return Err(CompileError::new(
                f.span,
                "a positional argument has no `short`: it is not an option".to_string(),
            ));
        }
        let flag = f.name.replace('_', "-");
        if flag == "help" {
            return Err(CompileError::new(
                f.span,
                "`--help` is the help: the field needs another name".to_string(),
            ));
        }
        options.push(format!(
            "args.Opt {{ field: \"{}\", name: \"{}\", short: \"{}\", help: \"{}\", kind: args.{kind}, positional: {positional} }}",
            f.name,
            flag,
            short,
            literal(&help)
        ));
        let how = match kind {
            "Flag" => format!("found.flag(\"{}\")", f.name),
            "One" => format!("found.one(\"{}\")?", f.name),
            "Maybe" => format!("found.maybe(\"{}\")?", f.name),
            _ => format!("found.many(\"{}\")?", f.name),
        };
        reads.push(format!("{}: {how}", f.name));
    }
    let ty = &s.name;
    if let Some((field, of)) = &command {
        if !places.is_empty() {
            return Err(CompileError::new(
                s.span,
                "a program of commands has no positional arguments: the first argument that is not an option is the command".to_string(),
            ));
        }
        reads.push(format!("{field}: chosen"));
        return Ok(Some(format!(
            "fn parse_args(list: Array[String], program: String) -> args.Parsed[{ty}] = args.parse_commanded(list, program, args.Command {{ name: \"{}\", about: \"{}\", options: [{}] }}, fn(found: args.Found, chosen: {of}) -> Result[{ty}, String] {{ Ok({} {{ {} }}) }})",
            literal(&name),
            literal(&about),
            options.join(", "),
            s.name,
            reads.join(", ")
        )));
    }
    let made = if reads.is_empty() {
        format!("{} {{}}", s.name)
    } else {
        format!("{} {{ {} }}", s.name, reads.join(", "))
    };
    Ok(Some(format!(
        "fn parse_args(list: Array[String], program: String) -> args.Parsed[{ty}] = args.parse_struct(list, program, args.Command {{ name: \"{}\", about: \"{}\", options: [{}] }}, fn(found: args.Found) -> Result[{ty}, String] {{ Ok({made}) }})",
        literal(&name),
        literal(&about),
        options.join(", ")
    )))
}

/// The program's name and what it does, from the `@arg` of a type that
/// derives `Args` (`what` it is): its name in kebab case without one.
fn program_of(
    attrs: &[Attribute],
    own: &str,
    what: &str,
) -> Result<(String, String), CompileError> {
    let mut name = kebab(own);
    let mut about = String::new();
    for arg in arg_args(attrs)? {
        match arg.name.as_str() {
            "name" => name = arg_text(arg)?,
            "about" => about = arg_text(arg)?,
            other => {
                return Err(CompileError::new(
                    arg.span,
                    format!("`@arg` on {what} takes `name` and `about`, not `{other}`"),
                ));
            }
        }
    }
    Ok((name, about))
}

/// A type as it is written, for a command's value: a name and its
/// arguments.
fn written_type(t: &TypeExpr, at: Span) -> Result<String, CompileError> {
    match t {
        TypeExpr::Named(n, args, _) if args.is_empty() => Ok(n.clone()),
        TypeExpr::Named(n, args, _) => {
            let inner: Result<Vec<String>, CompileError> =
                args.iter().map(|a| written_type(a, at)).collect();
            Ok(format!("{n}[{}]", inner?.join(", ")))
        }
        _ => Err(CompileError::new(
            at,
            "a command holds one value, whose type derives Args, or none".to_string(),
        )),
    }
}

/// The method of `Args` for an enum that derives it, whose constructors are
/// its commands; `None` for one that does not, which may have no `@arg`.
fn args_enum(e: &EnumDecl) -> Result<Option<String>, CompileError> {
    let Some((_, span)) = e.derives.iter().find(|(n, _)| n == "Args") else {
        no_arg(&e.attrs)?;
        for v in &e.variants {
            no_arg(&v.attrs)?;
        }
        return Ok(None);
    };
    if !e.generics.is_empty() {
        return Err(CompileError::new(
            *span,
            "`Args` is derived for an enum without type parameters".to_string(),
        ));
    }
    let (name, about) = program_of(&e.attrs, &e.name, "an enum")?;
    let ty = &e.name;
    let mut subs: Vec<String> = Vec::new();
    let mut arms: Vec<String> = Vec::new();
    for (i, v) in e.variants.iter().enumerate() {
        let mut help = String::new();
        for arg in arg_args(&v.attrs)? {
            match arg.name.as_str() {
                "help" => help = arg_text(arg)?,
                other => {
                    return Err(CompileError::new(
                        arg.span,
                        format!("`@arg` on a constructor takes `help`, not `{other}`"),
                    ));
                }
            }
        }
        let command = kebab(&v.name);
        if command == "help" {
            return Err(CompileError::new(
                v.span,
                "`help` is the help: the command needs another name".to_string(),
            ));
        }
        subs.push(format!(
            "args.Sub {{ name: \"{command}\", help: \"{}\" }}",
            literal(&help)
        ));
        let arm = match v.fields.as_slice() {
            [] => format!(
                "args.Chose({i}, rest) => {{\n      let stop: Option[args.Parsed[{ty}]] = args.alone(rest, \"${{name}} {command}\", \"{}\")\n      match stop {{\n        None => args.Run({})\n        Some(p) => p\n      }}\n    }}",
                literal(&help),
                v.name
            ),
            [(_, t)] => format!(
                "args.Chose({i}, rest) => {{\n      let p: args.Parsed[{}] = args.parse_as(rest, program: \"${{name}} {command}\")\n      match p {{\n        args.Run(x) => args.Run({})\n        args.Help(text) => args.Help(text)\n        args.Wrong(why) => args.Wrong(why)\n      }}\n    }}",
                written_type(t, v.span)?,
                ctor(v, &["x".to_string()])
            ),
            _ => {
                return Err(CompileError::new(
                    v.span,
                    "a command holds one value, whose type derives Args, or none".to_string(),
                ));
            }
        };
        arms.push(arm);
    }
    Ok(Some(format!(
        "fn parse_args(list: Array[String], program: String) -> args.Parsed[{ty}] {{\n    let name = if program == \"\" {{ \"{}\" }} else {{ program }}\n    match args.choose(list, name, \"{}\", [{}]) {{\n    {}\n    args.Chose(_, _) => args.Wrong(\"\")\n    args.Stop(text, true) => args.Help(text)\n    args.Stop(text, false) => args.Wrong(text)\n  }}\n}}",
        literal(&name),
        literal(&about),
        subs.join(", "),
        arms.join("\n    ")
    )))
}

/// `UploadFiles` as `upload-files`: a struct's name as a program's.
fn kebab(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// A constructor applied to `values`, each labelled with its field's name
/// where the constructor names its fields (SPEC §3.3): `Circle(center: a0, r: a1)`.
fn ctor(v: &Variant, values: &[String]) -> String {
    if values.is_empty() {
        return v.name.clone();
    }
    let args: Vec<String> = v
        .fields
        .iter()
        .zip(values)
        .map(|((name, _), value)| match name {
            Some(n) => format!("{n}: {value}"),
            None => value.clone(),
        })
        .collect();
    format!("{}({})", v.name, args.join(", "))
}

// ---------------------------------------------------------------- routes

/// The package of the `Route` trait, and the name the derived impl has for it.
const URL: (&str, &str) = ("url", "std/url");

/// An error if `attrs` has a `@table` or a `@database`: they are for a struct
/// that derives `Table`, and one that derives `Database`.
fn no_table(attrs: &[Attribute]) -> Result<(), CompileError> {
    for (name, of) in [("table", "Table"), ("database", "Database")] {
        no_attr(attrs, name, of)?;
    }
    Ok(())
}

fn no_attr(attrs: &[Attribute], name: &str, of: &str) -> Result<(), CompileError> {
    match attrs.iter().find(|a| a.name == name) {
        Some(a) => Err(CompileError::new(
            a.span,
            format!("`@{name}` goes before a struct that derives {of}"),
        )),
        None => Ok(()),
    }
}

/// The name of the database a struct marks, from its `@database("billing")`;
/// `None` for a struct that does not derive `Database`, which may have none.
pub fn database_name(s: &StructDecl) -> Result<Option<String>, CompileError> {
    let Some((_, at)) = s.derives.iter().find(|(n, _)| n == "Database") else {
        return no_attr(&s.attrs, "database", "Database").map(|()| None);
    };
    if !s.fields.is_empty() || !s.generics.is_empty() {
        return Err(CompileError::new(
            *at,
            "`Database` is derived for a struct without fields, which marks a database".to_string(),
        ));
    }
    let mut attrs = s.attrs.iter().filter(|a| a.name == "database");
    let Some(attr) = attrs.next() else {
        return Err(CompileError::new(
            *at,
            format!(
                "'{}' derives Database and has no name: add `@database(\"...\")` before it",
                s.name
            ),
        ));
    };
    if let Some(again) = attrs.next() {
        return Err(CompileError::new(
            again.span,
            "a database has one name: `@database` is given twice".to_string(),
        ));
    }
    match attr.args.as_slice() {
        [
            AttrArg {
                name,
                value: Some(AttrValue::Str(text)),
                ..
            },
        ] if name == "name" && is_database_name(text) => Ok(Some(text.clone())),
        _ => Err(CompileError::new(
            attr.span,
            "`@database` takes the database's name alone, in small letters, digits and `_`: `@database(\"billing\")`".to_string(),
        )),
    }
}

/// Whether a database may be called `text`: what `--db billing=<url>` and
/// `BILLING_DATABASE_URL` can say.
pub fn is_database_name(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_lowercase())
        && text
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// An error if two databases of a program have one name.
pub fn check_databases(items: &[Item]) -> Result<(), CompileError> {
    let mut seen: HashMap<String, &str> = HashMap::new();
    for item in items {
        let Item::Struct(s) = item else { continue };
        let Some((_, at)) = s.derives.iter().find(|(n, _)| n == "Database") else {
            continue;
        };
        let Some(name) = database_name(s)? else {
            continue;
        };
        if let Some(first) = seen.get(&name) {
            return Err(CompileError::new(
                *at,
                format!(
                    "the databases '{first}' and '{}' are both called \"{name}\"",
                    s.name
                ),
            ));
        }
        seen.insert(name, &s.name);
    }
    Ok(())
}

/// A function of the program's own that is used in place of one a `derives`
/// writes, and has another type than that one: `ayu lint` reports it
/// (`derive_replaced`), as it was likely written not knowing of the other.
#[derive(Debug, Clone, PartialEq)]
pub struct GaveWay {
    /// The package that defines it, and its name, `Type.name`.
    pub package: String,
    pub name: String,
    /// The type of the one a `derives` writes: `fn(String) -> OrderColumns`.
    pub derived: String,
}

/// `program` without the functions a `derives` wrote in a type's own `impl`
/// that the program writes too, for that type and of that name (SPEC §4,
/// "What a `derives` writes"), and those of them whose type the program's
/// does not have; `None` when there are none. A trait's methods are not
/// given way: `impl Show for T` beside `derives Show` is an error.
pub fn yielded(program: &Program) -> Option<(Program, Vec<GaveWay>)> {
    let written: HashMap<(String, String), String> = program
        .items
        .iter()
        .filter_map(own)
        .filter(|(_, derived, _)| !derived)
        .map(|(key, _, f)| (key, shape(f)))
        .collect();
    let gives_way = |item: &Item| {
        own(item).is_some_and(|(key, derived, _)| derived && written.contains_key(&key))
    };
    if !program.items.iter().any(gives_way) {
        return None;
    }
    let other_types = program
        .items
        .iter()
        .filter_map(own)
        .filter(|(key, derived, f)| *derived && written.get(key).is_some_and(|s| *s != shape(f)))
        .map(|((package, name), _, f)| GaveWay {
            package,
            name,
            derived: shape(f),
        })
        .collect();
    let items = program
        .items
        .iter()
        .filter(|i| !gives_way(i))
        .cloned()
        .collect();
    Some((
        Program {
            experimental: program.experimental.clone(),
            imports: program.imports.clone(),
            items,
            hides: Vec::new(),
            texts: None,
        },
        other_types,
    ))
}

/// A type's own function: by the package that defines it and `Type.name`,
/// whether a `derives` wrote it, and itself.
fn own(item: &Item) -> Option<((String, String), bool, &FnDecl)> {
    match item {
        Item::Fn(f) => f
            .owner
            .as_ref()
            .filter(|o| o.trait_name.is_none())
            .map(|o| ((f.package.clone(), f.name.clone()), o.derived, f)),
        _ => None,
    }
}

/// The type of a type's own function as it is written, without the names of
/// its parameters, and `Self` as the type's name: `fn(self, Int) -> S`.
fn shape(f: &FnDecl) -> String {
    let own = f
        .owner
        .as_ref()
        .map(|o| text_of(&o.self_ty, ""))
        .unwrap_or_default();
    let params: Vec<String> = f
        .params
        .iter()
        .map(|p| match p.name.as_str() {
            "self" => "self".to_string(),
            _ if p.labelled => format!("{}: {}", p.name, text_of(&p.ty, &own)),
            _ => text_of(&p.ty, &own),
        })
        .collect();
    let ret = f
        .ret
        .as_ref()
        .map(|t| format!(" -> {}", text_of(t, &own)))
        .unwrap_or_default();
    let effects: Vec<&str> = f.effects.iter().map(|(e, _)| e.as_str()).collect();
    let with = if effects.is_empty() {
        String::new()
    } else {
        format!(" with {}", effects.join(", "))
    };
    format!("fn({}){ret}{with}", params.join(", "))
}

/// A type as it is written, with `Self` as `own` (when it is not empty).
fn text_of(t: &TypeExpr, own: &str) -> String {
    match t {
        TypeExpr::Named(n, _, _) if n == "Self" && !own.is_empty() => own.to_string(),
        TypeExpr::Named(n, args, _) if args.is_empty() => n.clone(),
        TypeExpr::Named(n, args, _) => {
            let args: Vec<String> = args.iter().map(|a| text_of(a, own)).collect();
            format!("{n}[{}]", args.join(", "))
        }
        TypeExpr::Unit(_) => "()".to_string(),
        TypeExpr::Fn {
            params,
            ret,
            effects,
            ..
        } => {
            let params: Vec<String> = params.iter().map(|p| text_of(p, own)).collect();
            let ret = ret
                .as_ref()
                .map(|r| format!(" -> {}", text_of(r, own)))
                .unwrap_or_default();
            let effects: Vec<&str> = effects.iter().map(|(e, _)| e.as_str()).collect();
            let with = if effects.is_empty() {
                String::new()
            } else {
                format!(" with {}", effects.join(", "))
            };
            format!("fn({}){ret}{with}", params.join(", "))
        }
    }
}

/// The impls of `src`, which names packages as `packages` says, each at `at`.
fn written(src: &str, at: Span, packages: &[(&str, &str)]) -> Result<Vec<Item>, CompileError> {
    let mut tokens = crate::lexer::lex(src).map_err(|e| internal(at, src, e))?;
    for t in &mut tokens {
        t.span = at;
    }
    Ok(crate::parser::parse_written(tokens, src, packages)
        .map_err(|e| internal(at, src, e))?
        .items)
}

/// The struct `derives Table` writes for the columns of `Order`.
pub fn columns_name(of: &str) -> String {
    format!("{of}Columns")
}

/// A name as another file would write it: the package's path (empty for a
/// name of the file's own) and the name in it.
fn split_name(name: &str) -> (&str, &str) {
    name.rsplit_once('.').unwrap_or(("", name))
}

/// The name of the table a struct is and the type that marks its database
/// (empty for `db.Main`), as its `@table` says them.
pub fn table_name(s: &StructDecl) -> Option<(&str, &str, Span)> {
    let attr = s.attrs.iter().find(|a| a.name == "table")?;
    let (mut name, mut marker) = ("", "");
    for arg in &attr.args {
        match &arg.value {
            Some(AttrValue::Str(text)) => name = text,
            Some(AttrValue::Type(t)) => marker = t,
            _ => {}
        }
    }
    Some((name, marker, attr.span))
}

/// The column each field of a struct that derives `Table` or `Row` is, in the
/// fields' order: the field's name, or what its `@column("...")` says.
pub fn column_names(s: &StructDecl) -> Result<Vec<String>, CompileError> {
    if let Some(a) = s.attrs.iter().find(|a| a.name == "column") {
        return Err(CompileError::new(
            a.span,
            "`@column` goes before a field: a table's name is `@table(\"...\")`".to_string(),
        ));
    }
    let mut names: Vec<String> = Vec::new();
    for f in &s.fields {
        let mut attrs = f.attrs.iter().filter(|a| a.name == "column");
        let name = match attrs.next() {
            None => f.name.clone(),
            Some(attr) => match attr.args.as_slice() {
                [
                    AttrArg {
                        name,
                        value: Some(AttrValue::Str(text)),
                        ..
                    },
                ] if name == "name" && !text.is_empty() => text.clone(),
                _ => {
                    return Err(CompileError::new(
                        attr.span,
                        "`@column` takes the column's name alone: `@column(\"customer_id\")`"
                            .to_string(),
                    ));
                }
            },
        };
        if let Some(again) = attrs.next() {
            return Err(CompileError::new(
                again.span,
                "a field is one column: `@column` is given twice".to_string(),
            ));
        }
        if let Some(first) = names.iter().position(|n| *n == name) {
            return Err(CompileError::new(
                f.span,
                format!(
                    "the fields '{}' and '{}' are both the column \"{name}\"",
                    s.fields[first].name, f.name
                ),
            ));
        }
        names.push(name);
    }
    Ok(names)
}

/// What `derives Table` writes in the struct's own `impl`, its `table()`, and
/// the type that marks its database, from `@table("sales.orders",
/// in: Billing)`; `None` for a struct that does not derive it, which may have
/// no `@table`.
fn table_of(s: &StructDecl) -> Result<Option<(String, String)>, CompileError> {
    for f in &s.fields {
        no_table(&f.attrs)?;
    }
    for (name, at) in &s.derives {
        if (name == "Table" || name == "Row") && !s.generics.is_empty() {
            return Err(CompileError::new(
                *at,
                format!("`{name}` is derived for a struct without type parameters"),
            ));
        }
    }
    let Some((_, at)) = s.derives.iter().find(|(n, _)| n == "Table") else {
        return no_attr(&s.attrs, "table", "Table").map(|()| None);
    };
    let mut attrs = s.attrs.iter().filter(|a| a.name == "table");
    let Some(attr) = attrs.next() else {
        return Err(CompileError::new(
            *at,
            format!(
                "'{}' derives Table and does not say which: add `@table(\"...\")` before it, with the table's name in the database",
                s.name
            ),
        ));
    };
    if let Some(again) = attrs.next() {
        return Err(CompileError::new(
            again.span,
            "a struct is one table: `@table` is given twice".to_string(),
        ));
    }
    let (mut name, mut marker) = (String::new(), String::new());
    for arg in &attr.args {
        match (arg.name.as_str(), &arg.value) {
            ("name", Some(AttrValue::Str(text))) if !text.split('.').any(str::is_empty) => {
                name = text.clone();
            }
            ("in", Some(AttrValue::Type(t))) => marker = t.clone(),
            _ => {
                return Err(CompileError::new(
                    arg.span,
                    "`@table` takes the table's name as SQL has it, then `in`: `@table(\"orders\")`, `@table(\"sales.orders\", in: Billing)`".to_string(),
                ));
            }
        }
    }
    if name.is_empty() {
        return Err(CompileError::new(
            attr.span,
            "`@table` starts with the table's name: `@table(\"orders\")`".to_string(),
        ));
    }
    let of = match split_name(&marker) {
        ("", "") => "db.Main".to_string(),
        ("", own) => own.to_string(),
        (_, item) => format!("marker.{item}"),
    };
    let columns = columns_of(s)?;
    let cols = columns_name(&s.name);
    let public = if s.public { "pub " } else { "" };
    let names = name
        .split('.')
        .map(|n| format!("\"{}\"", literal(n)))
        .collect::<Vec<_>>()
        .join(", ");
    // `as` does not call `table`, which the program may write in its place.
    let table = format!("db.table_of([{names}], fn(of: db.Alias) -> {cols} {{ {columns} }})");
    Ok(Some((
        format!(
            "{public}fn table() -> db.Table[{of}, {cols}] = {table}\n  {public}fn as(alias: String) -> {cols} {{\n    let table: db.Table[{of}, {cols}] = {table}\n    table.columns(alias)\n  }}"
        ),
        marker,
    )))
}

/// `OrderColumns { id: db.column(of, "id"), ... }`: the columns of the table `of`.
fn columns_of(s: &StructDecl) -> Result<String, CompileError> {
    let columns: Vec<String> = s
        .fields
        .iter()
        .zip(column_names(s)?)
        .map(|(f, c)| format!("{}: db.column(of, \"{}\")", f.name, literal(&c)))
        .collect();
    Ok(format!(
        "{} {{ {} }}",
        columns_name(&s.name),
        columns.join(", ")
    ))
}

/// `struct OrderColumns { id: db.Expr[Int], ... }`: each field of a table as
/// the column it is in a statement. Its types are the struct's, as the struct
/// names them, so it is built and not parsed.
fn columns_struct(s: &StructDecl, generics: Vec<String>, at: Span) -> Item {
    let expr = format!("{}.Expr", DB.1);
    Item::Struct(StructDecl {
        name: columns_name(&s.name),
        public: s.public,
        package: String::new(),
        generics,
        effect_params: Vec::new(),
        derives: Vec::new(),
        fields: s
            .fields
            .iter()
            .map(|f| Field {
                name: f.name.clone(),
                ty: TypeExpr::Named(expr.clone(), vec![f.ty.clone()], at),
                attrs: f
                    .attrs
                    .iter()
                    .filter(|a| a.name == PRIVATE_ATTR)
                    .cloned()
                    .collect(),
                span: f.span,
            })
            .collect(),
        invariants: Vec::new(),
        attrs: Vec::new(),
        derivation: None,
        span: at,
    })
}

/// The impl of `db.Source` for a table's columns: the table they are of, as a
/// statement names it. A table of no columns has none to ask.
fn source_impl(s: &StructDecl, at: Span) -> Result<Vec<Item>, CompileError> {
    let Some(first) = s.fields.first() else {
        return Ok(Vec::new());
    };
    let (of, packages) = database_of(s);
    let src = format!(
        "impl db.Source[{of}] for {} {{\n  fn source(self) -> db.Sql = db.source_of(self.{})\n}}\n",
        columns_name(&s.name),
        first.name
    );
    written(&src, at, &packages)
}

/// The type that marks the database of a table, as written code names it, and
/// the packages that code names.
fn database_of(s: &StructDecl) -> (String, Vec<(&str, &str)>) {
    let marker = table_name(s).map_or("", |(_, marker, _)| marker);
    match split_name(marker) {
        ("", "") => ("db.Main".to_string(), vec![DB]),
        ("", own) => (own.to_string(), vec![DB]),
        (path, item) => (format!("marker.{item}"), vec![DB, ("marker", path)]),
    }
}

/// What a struct that derives `Row` is as a table of another statement, one
/// whose rows are the structs: the struct of its columns, and the impl that makes
/// it. A table's own struct has the first, whose database is the table's; any
/// other's is the database of the query, its type parameter.
fn row_table(s: &StructDecl) -> Result<Vec<Item>, CompileError> {
    let Some((_, at)) = s.derives.iter().find(|(n, _)| n == "Row") else {
        return Ok(Vec::new());
    };
    let Some(first) = s.fields.first() else {
        return Ok(Vec::new());
    };
    let cols = columns_name(&s.name);
    let as_table = |params: &str, of: &str, cols: &str, made: &str| {
        format!(
            "impl{params} db.AsTable[{of}, {cols}] for {0} {{\n  fn as_table(_of: Option[{0}], of: db.Alias) -> {cols} = {made}\n}}\n",
            s.name
        )
    };
    let made = columns_of(s)?;
    if s.derives.iter().any(|(n, _)| n == "Table") {
        let (of, packages) = database_of(s);
        return written(&as_table("", &of, &cols, &made), *at, &packages);
    }
    let of = ROW_DATABASE;
    let params = format!("[{of}]");
    let cols = format!("{cols}{params}");
    let mut items = vec![columns_struct(s, vec![of.to_string()], *at)];
    // `Branch.as("tree")`: the columns of a query that a statement has not said yet,
    // which `with recursive` names.
    let named = format!(
        "impl {0} {{\n  {1}fn as{params}(alias: String) -> {cols} {{\n    let of = db.named(alias)\n    {made}\n  }}\n}}\n",
        s.name,
        if s.public { "pub " } else { "" }
    );
    let src = format!(
        "impl{params} db.Source[{of}] for {cols} {{\n  fn source(self) -> db.Sql = db.source_of(self.{})\n}}\n{}{named}",
        first.name,
        as_table(&params, of, &cols, &made)
    );
    items.extend(written(&src, *at, &[DB])?);
    Ok(items)
}

/// The type parameter of a row's columns, the database of the query they are of. It
/// is no name a program gives a type, which a field's type could then not name.
const ROW_DATABASE: &str = "DatabaseOfRow";

/// Where the fields of a row come from: the struct of the columns of each
/// table, and each field's table among them and its name there.
pub struct RowTables {
    pub parts: Vec<String>,
    pub from: Vec<(usize, String)>,
}

/// `columns` of a struct that derives `Row`: what a `select` takes for it.
/// It is given the tables its fields are columns of; or, where a field is not
/// a table's column, an expression for each field, by its name. Nothing for a
/// struct that does not derive `Row`.
fn row_columns(s: &StructDecl, tables: Option<&RowTables>) -> Result<Vec<Item>, CompileError> {
    let Some((_, at)) = s.derives.iter().find(|(n, _)| n == "Row") else {
        return Ok(Vec::new());
    };
    if s.fields.is_empty() {
        return Ok(Vec::new());
    }
    let names = column_names(s)?;
    let mut packages: Vec<(String, &str)> = vec![(DB.0.to_string(), DB.1)];
    let mut params: Vec<String> = Vec::new();
    let mut given: Vec<String> = Vec::new();
    match tables {
        Some(t) => {
            for (k, part) in t.parts.iter().enumerate() {
                // (A struct picked from another may leave a table of it.)
                if !t.from.iter().any(|(p, _)| *p == k) {
                    continue;
                }
                let (path, item) = split_name(part);
                if path.is_empty() {
                    params.push(format!("t{k}: {item}"));
                } else {
                    packages.push((format!("part{k}"), path));
                    params.push(format!("t{k}: part{k}.{item}"));
                }
            }
            given.extend(t.from.iter().map(|(p, field)| format!("t{p}.{field}")));
        }
        None => {
            params.push("*".to_string());
            for f in &s.fields {
                // (Its type is put in below, as the struct names it.)
                params.push(format!("{}: ()", f.name));
                given.push(f.name.clone());
            }
        }
    }
    let columns: Vec<String> = given
        .iter()
        .zip(&names)
        .map(|(g, c)| format!("{g}.named(\"{}\")", literal(c)))
        .collect();
    let src = format!(
        "impl {0} {{\n  {1}fn columns({2}) -> db.Selected[{0}] = db.selected([{3}])\n}}\n",
        s.name,
        if s.public { "pub " } else { "" },
        params.join(", "),
        columns.join(", ")
    );
    let packages: Vec<(&str, &str)> = packages.iter().map(|(n, p)| (n.as_str(), *p)).collect();
    let mut items = written(&src, *at, &packages)?;
    if tables.is_none() {
        for item in &mut items {
            if let Item::Fn(f) = item {
                for (p, field) in f.params.iter_mut().zip(&s.fields) {
                    let expr = format!("{}.Expr", DB.1);
                    p.ty = TypeExpr::Named(expr, vec![field.ty.clone()], *at);
                }
            }
        }
    }
    Ok(items)
}

/// What a segment of a route's path is.
#[derive(Clone, PartialEq)]
enum Seg {
    /// Written as it is: `todos`.
    Fixed(String),
    /// `:id`, read into the field: whether it is an `Int` (else a `String`).
    Param(String, bool),
}

/// A constructor of a type that derives `Route`: its path's segments, and
/// the field of a table of its own that takes the rest of the path, with
/// that table's type as it is written.
struct RouteOf<'a> {
    variant: &'a Variant,
    path: String,
    segs: Vec<Seg>,
    rest: Option<(String, String)>,
}

/// An error if `attrs` has a `@route`: it is for a constructor of an enum
/// that derives `Route`.
fn no_route(attrs: &[Attribute]) -> Result<(), CompileError> {
    match attrs.iter().find(|a| a.name == "route") {
        Some(a) => Err(CompileError::new(
            a.span,
            "`@route` is for a constructor of an enum that derives Route".to_string(),
        )),
        None => Ok(()),
    }
}

/// Whether `text` is an `Int` as a route writes one (`url.route_int`):
/// digits with no leading `0`, after a `-` for one below zero.
fn route_int(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && (digits == "0" && digits.len() == text.len() || !digits.starts_with('0'))
        && text.parse::<i64>().is_ok()
}

/// Whether a segment of one route and one of another can be the same text.
fn segs_meet(a: &Seg, b: &Seg) -> bool {
    match (a, b) {
        (Seg::Fixed(x), Seg::Fixed(y)) => x == y,
        (Seg::Fixed(x), Seg::Param(_, int)) | (Seg::Param(_, int), Seg::Fixed(x)) => {
            !int || route_int(x)
        }
        (Seg::Param(..), Seg::Param(..)) => true,
    }
}

/// The order routes are tried in: at the first segment where one is fixed
/// and the other a parameter, the fixed one first; and a table that takes
/// the rest of the path after any route that says more there.
fn route_order(a: &RouteOf, b: &RouteOf) -> std::cmp::Ordering {
    use std::cmp::Ordering::{Greater, Less};
    for (x, y) in a.segs.iter().zip(&b.segs) {
        match (x, y) {
            (Seg::Fixed(_), Seg::Param(..)) => return Less,
            (Seg::Param(..), Seg::Fixed(_)) => return Greater,
            _ => {}
        }
    }
    match (a.rest.is_some(), b.rest.is_some()) {
        (false, false) => a.segs.len().cmp(&b.segs.len()),
        (true, true) => b.segs.len().cmp(&a.segs.len()),
        (true, false) if a.segs.len() <= b.segs.len() => Greater,
        (false, true) if b.segs.len() <= a.segs.len() => Less,
        _ => a.segs.len().cmp(&b.segs.len()),
    }
}

/// The segments of a route's path, `"/todos/:id"`, each parameter's field
/// found in `v`.
fn route_segs(path: &str, v: &Variant, at: Span) -> Result<Vec<Seg>, CompileError> {
    let fail = |m: String| Err(CompileError::new(at, m));
    let Some(rest) = path.strip_prefix('/') else {
        return fail(format!("a route's path starts with `/`: `/{path}`"));
    };
    if rest.is_empty() {
        return Ok(Vec::new());
    }
    let mut segs = Vec::new();
    for part in rest.split('/') {
        if part.is_empty() {
            return fail(
                "a route's path has no empty segment (`//`), and no `/` at its end".to_string(),
            );
        }
        if let Some(name) = part.strip_prefix(':') {
            let Some((_, ty)) = v.fields.iter().find(|(n, _)| n.as_deref() == Some(name)) else {
                return fail(format!(
                    "`:{name}` is read into a field of '{}' of that name, which it does not have",
                    v.name
                ));
            };
            if segs
                .iter()
                .any(|s| matches!(s, Seg::Param(n, _) if n == name))
            {
                return fail(format!("`:{name}` is in the path twice"));
            }
            let int = match ty {
                TypeExpr::Named(n, args, _) if args.is_empty() && n == "Int" => true,
                TypeExpr::Named(n, args, _) if args.is_empty() && n == "String" => false,
                _ => {
                    return fail(format!(
                        "`:{name}` is a segment of the path: its field is an Int or a String"
                    ));
                }
            };
            segs.push(Seg::Param(name.to_string(), int));
        } else if part == "." || part == ".." {
            return fail("a route's path has no `.` or `..` segment".to_string());
        } else if !part
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
        {
            return fail(format!(
                "`{part}`: a fixed segment of a route is letters, digits and `-._~`"
            ));
        } else {
            segs.push(Seg::Fixed(part.to_string()));
        }
    }
    Ok(segs)
}

/// How a field that is not in the path is read from the query: `int`,
/// `bool` or `string`, and whether it may be missing (`Option`).
fn query_kind(ty: &TypeExpr) -> Option<(&'static str, bool)> {
    let plain = |t: &TypeExpr| match t {
        TypeExpr::Named(n, args, _) if args.is_empty() => match n.as_str() {
            "Int" => Some("int"),
            "Bool" => Some("bool"),
            "String" => Some("string"),
            _ => None,
        },
        _ => None,
    };
    match ty {
        TypeExpr::Named(n, args, _) if n == "Option" && args.len() == 1 => {
            plain(&args[0]).map(|k| (k, true))
        }
        _ => plain(ty).map(|k| (k, false)),
    }
}

/// The methods of `Route` for an enum that derives it; `None` for one that
/// does not, which may have no `@route`.
fn route_enum(e: &EnumDecl) -> Result<Option<String>, CompileError> {
    let Some((_, span)) = e.derives.iter().find(|(n, _)| n == "Route") else {
        no_route(&e.attrs)?;
        for v in &e.variants {
            no_route(&v.attrs)?;
        }
        return Ok(None);
    };
    no_route(&e.attrs)?;
    if !e.generics.is_empty() {
        return Err(CompileError::new(
            *span,
            "`Route` is derived for an enum without type parameters".to_string(),
        ));
    }
    let mut routes: Vec<RouteOf> = Vec::new();
    for v in &e.variants {
        let mut path = None;
        for a in v.attrs.iter().filter(|a| a.name == "route") {
            if path.is_some() {
                return Err(CompileError::new(
                    a.span,
                    format!("'{}' has one `@route`", v.name),
                ));
            }
            path = match a.args.as_slice() {
                [
                    AttrArg {
                        name,
                        value: Some(AttrValue::Str(p)),
                        ..
                    },
                ] if name == "path" => Some((p.clone(), a.span)),
                _ => {
                    return Err(CompileError::new(
                        a.span,
                        "`@route` takes the path: `@route(\"/todos/:id\")`".to_string(),
                    ));
                }
            };
        }
        let Some((path, at)) = path else {
            return Err(CompileError::new(
                v.span,
                format!(
                    "'{}' has no `@route`: each page of a Route is at a path, as `@route(\"/todos/:id\")` before it",
                    v.name
                ),
            ));
        };
        if let Some((_, _)) = v.fields.iter().find(|(n, _)| n.is_none()) {
            return Err(CompileError::new(
                v.span,
                format!(
                    "the fields of '{}' are named, as its path and query name them: `{}(id: Int)`",
                    v.name, v.name
                ),
            ));
        }
        let segs = route_segs(&path, v, at)?;
        // A field of another table's type takes the rest of the path.
        let mut rest: Option<(String, String)> = None;
        let mut queried: Option<&str> = None;
        for (name, ty) in &v.fields {
            let name = name.as_deref().unwrap_or_default();
            let in_path = segs
                .iter()
                .any(|s| matches!(s, Seg::Param(n, _) if n == name));
            if in_path {
                continue;
            }
            if query_kind(ty).is_some() {
                queried = Some(name);
                continue;
            }
            let table = match ty {
                TypeExpr::Named(n, args, _) if n != "Option" && n != "Array" => {
                    written_type(ty, v.span).ok().filter(|_| args.is_empty())
                }
                _ => None,
            };
            match (table, &rest) {
                (Some(t), None) => rest = Some((name.to_string(), t)),
                (Some(_), Some((other, _))) => {
                    return Err(CompileError::new(
                        v.span,
                        format!(
                            "'{other}' and '{name}' would both take the rest of the path: a page holds one table"
                        ),
                    ));
                }
                (None, _) => {
                    return Err(CompileError::new(
                        v.span,
                        format!(
                            "'{name}' is not in the path, so it is read from the query (an Int, a Bool or a String, or an Option of one), or is a table that derives Route and takes the rest of the path"
                        ),
                    ));
                }
            }
        }
        if let (Some((table, _)), true) = (&rest, segs.is_empty()) {
            return Err(CompileError::new(
                at,
                format!(
                    "'{table}' takes the rest of the path, so its page is under a segment of its own: `@route(\"/admin\")`, not `/`"
                ),
            ));
        }
        if let (Some((table, _)), Some(q)) = (&rest, queried) {
            return Err(CompileError::new(
                v.span,
                format!(
                    "'{table}' takes the rest of the path and its query, so '{q}' cannot be read from the query: put it in the path, or in the table"
                ),
            ));
        }
        routes.push(RouteOf {
            variant: v,
            path,
            segs,
            rest,
        });
    }
    // Two routes at one address, with nothing to choose between them.
    for (i, a) in routes.iter().enumerate() {
        for b in &routes[..i] {
            // (A table that takes the rest of the path comes after a route
            // that says more, and one of a longer path before one of a
            // shorter: only two of the same length can tie.)
            if a.segs.len() == b.segs.len()
                && a.rest.is_some() == b.rest.is_some()
                && a.segs.iter().zip(&b.segs).all(|(x, y)| segs_meet(x, y))
                && route_order(a, b) == std::cmp::Ordering::Equal
            {
                let example: Vec<String> = a
                    .segs
                    .iter()
                    .zip(&b.segs)
                    .map(|(x, y)| match (x, y) {
                        (Seg::Fixed(t), _) | (_, Seg::Fixed(t)) => t.clone(),
                        (Seg::Param(_, true), _) | (_, Seg::Param(_, true)) => "0".to_string(),
                        _ => "x".to_string(),
                    })
                    .collect();
                let what = if a.rest.is_some() {
                    "both take the rest of the path after"
                } else {
                    "are both the page at"
                };
                return Err(CompileError::new(
                    a.variant.span,
                    format!(
                        "'{}' (`{}`) and '{}' (`{}`) {what} `/{}`: give one a fixed segment where the other has a parameter, or a path of its own",
                        b.variant.name,
                        b.path,
                        a.variant.name,
                        a.path,
                        example.join("/")
                    ),
                ));
            }
        }
    }
    let ty = &e.name;
    let mut order: Vec<&RouteOf> = routes.iter().collect();
    order.sort_by(|a, b| route_order(a, b));
    let mut parse = String::new();
    for r in &order {
        let v = r.variant;
        let k = r.segs.len();
        let mut test = vec![if r.rest.is_some() {
            format!("n >= {k}")
        } else {
            format!("n == {k}")
        }];
        for (i, s) in r.segs.iter().enumerate() {
            if let Seg::Fixed(t) = s {
                test.push(format!("s.at(from + {i}) == \"{t}\""));
            }
        }
        // Each field's value, and the reads that may find none, outermost
        // first: `(what is read, the pattern its value is in)`.
        let mut values = Vec::new();
        let mut reads: Vec<(String, String)> = Vec::new();
        let mut nested = String::new();
        for (name, ty) in &v.fields {
            let name = name.as_deref().unwrap_or_default();
            let var = format!("p_{name}");
            if let Some(i) = r
                .segs
                .iter()
                .position(|s| matches!(s, Seg::Param(n, _) if n == name))
            {
                if let Seg::Param(_, true) = r.segs[i] {
                    reads.push((
                        format!("url.route_int(s.at(from + {i}))"),
                        format!("Some({var})"),
                    ));
                    values.push(var);
                } else {
                    values.push(format!("s.at(from + {i})"));
                }
                continue;
            }
            if let Some((_, t)) = r.rest.as_ref().filter(|(f, _)| f == name) {
                // (Its type written, as `route_nested` is told by it.)
                nested =
                    format!("let r_{name}: Option[{t}] = url.route_nested(s, from + {k}, u)\n");
                reads.push((format!("r_{name}"), format!("Some({var})")));
                values.push(var);
                continue;
            }
            let (kind, optional) = query_kind(ty).unwrap_or(("string", true));
            match (kind, optional) {
                ("string", true) => values.push(format!("u.query_value(\"{name}\")")),
                ("string", false) => {
                    reads.push((format!("u.query_value(\"{name}\")"), format!("Some({var})")));
                    values.push(var);
                }
                (k, true) => {
                    reads.push((
                        format!("url.route_value_{k}(u, \"{name}\")"),
                        format!("Some({var})"),
                    ));
                    values.push(var);
                }
                (k, false) => {
                    reads.push((
                        format!("url.route_value_{k}(u, \"{name}\")"),
                        format!("Some(Some({var}))"),
                    ));
                    values.push(var);
                }
            }
        }
        let mut body = format!("return Some({})", ctor(v, &values));
        for (what, pattern) in reads.iter().rev() {
            body = format!("match {what} {{\n{pattern} => {{\n{body}\n}}\n_ => {{}}\n}}");
        }
        parse += &format!("if {} {{\n{nested}{body}\n}}\n", test.join(" && "));
    }
    let mut href = String::new();
    for r in &routes {
        let v = r.variant;
        let vars: Vec<String> = v
            .fields
            .iter()
            .map(|(n, _)| format!("p_{}", n.as_deref().unwrap_or_default()))
            .collect();
        // The text written as it is, in one literal between the values
        // encoded: `"/users/" + url.encode(p_name) + "/todos"`.
        let mut pieces: Vec<String> = Vec::new();
        let mut text = String::new();
        for s in &r.segs {
            match s {
                Seg::Fixed(t) => text += &format!("/{t}"),
                Seg::Param(n, true) => text += &format!("/${{p_{n}}}"),
                Seg::Param(n, false) => {
                    pieces.push(format!("\"{text}/\""));
                    pieces.push(format!("url.encode(p_{n})"));
                    text.clear();
                }
            }
        }
        if !text.is_empty() || pieces.is_empty() {
            pieces.push(format!("\"{}\"", if text.is_empty() { "/" } else { &text }));
        }
        let mut path = pieces.join(" + ");
        if let Some((name, _)) = &r.rest {
            path = format!("url.route_nest({path}, p_{name}.href())");
        }
        let mut query = String::new();
        for (name, ty) in &v.fields {
            let name = name.as_deref().unwrap_or_default();
            if r.segs
                .iter()
                .any(|s| matches!(s, Seg::Param(n, _) if n == name))
                || r.rest.as_ref().is_some_and(|(f, _)| f == name)
            {
                continue;
            }
            let (kind, optional) = query_kind(ty).unwrap_or(("string", true));
            let text = |x: &str| {
                if kind == "string" {
                    x.to_string()
                } else {
                    format!("\"${{{x}}}\"")
                }
            };
            query += &if optional {
                format!(
                    "match p_{name} {{\nSome(x) => {{\nh = url.route_query(h, \"{name}\", {})\n}}\nNone => {{}}\n}}\n",
                    text("x")
                )
            } else {
                format!(
                    "h = url.route_query(h, \"{name}\", {})\n",
                    text(&format!("p_{name}"))
                )
            };
        }
        let arm = if query.is_empty() {
            path
        } else {
            format!("{{\nvar h = {path}\n{query}h\n}}")
        };
        href += &format!("{} => {arm}\n", ctor(v, &vars));
    }
    Ok(Some(format!(
        "fn parse_at(s: Array[String], from: Int, u: url.Url) -> Option[{ty}] {{\nlet n = s.len() - from\n{parse}None\n}}\nfn href(self) -> String = match self {{\n{href}}}"
    )))
}
