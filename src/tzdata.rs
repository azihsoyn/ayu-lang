//! The time zones a program carries (SPEC §4, "Time zones").
//!
//! `src/tzdata/zones.bin` is the IANA database in Ayu's form
//! (`tools/tzdata/README.md`). A program does not read it from the host:
//! the compiler writes the zones it needs into the module, in the same form,
//! and the prelude reads them from there (`tz_data()`). Which zones:
//!
//! - each `Zone.named("Asia/Tokyo")`, whose name must be a literal that the
//!   database has, a compile error otherwise;
//! - all of them, if the program can call `Zone.find` (a name known only
//!   when it runs), as `Zone.local()` does;
//! - none, if it uses no zone.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use crate::error::CompileError;
use crate::typeck::{Callee, TExpr, TExprKind, TProgram, for_each_child_ref};

const ZONES: &[u8] = include_bytes!("tzdata/zones.bin");

/// The database as the compiler has it (`src/tzdata/zones.bin`).
pub fn zones_bin() -> &'static [u8] {
    ZONES
}

/// The database's release (`2026f`).
pub fn version() -> &'static str {
    &index().version
}

struct Index {
    version: String,
    /// Each name, sorted bytewise, with its zone.
    names: Vec<(String, usize)>,
    /// Each zone's bytes, as the file writes them.
    zones: Vec<&'static [u8]>,
}

fn index() -> &'static Index {
    static INDEX: OnceLock<Index> = OnceLock::new();
    INDEX.get_or_init(|| read(ZONES).expect("src/tzdata/zones.bin is well formed"))
}

fn read(data: &'static [u8]) -> Result<Index, String> {
    let mut r = Reader { data, at: 0 };
    if r.take(4)? != b"AYTZ" || r.u8()? != 1 {
        return Err("not zones.bin of form 1".into());
    }
    let version = String::from_utf8(r.bytes()?.to_vec()).map_err(|e| e.to_string())?;
    let mut names = Vec::new();
    for _ in 0..r.varint()? {
        let name = String::from_utf8(r.bytes()?.to_vec()).map_err(|e| e.to_string())?;
        names.push((name, r.varint()? as usize));
    }
    let mut zones = Vec::new();
    for _ in 0..r.varint()? {
        zones.push(r.bytes()?);
    }
    Ok(Index {
        version,
        names,
        zones,
    })
}

struct Reader {
    data: &'static [u8],
    at: usize,
}

impl Reader {
    fn take(&mut self, n: usize) -> Result<&'static [u8], String> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.data.len());
        let end = end.ok_or("zones.bin ends early")?;
        let out = &self.data[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn varint(&mut self) -> Result<u64, String> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = self.u8()?;
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err("a varint is too long".into())
    }
    fn bytes(&mut self) -> Result<&'static [u8], String> {
        let n = self.varint()? as usize;
        self.take(n)
    }
}

fn varint(out: &mut Vec<u8>, mut n: u64) {
    loop {
        let b = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn bytes(out: &mut Vec<u8>, b: &[u8]) {
    varint(out, b.len() as u64);
    out.extend_from_slice(b);
}

/// The zones of `names`, or all of them, in zones.bin's form.
pub fn subset(names: &Which) -> Vec<u8> {
    let ix = index();
    let chosen: Vec<&(String, usize)> = ix
        .names
        .iter()
        .filter(|(n, _)| match names {
            Which::All => true,
            Which::Named(set) => set.contains(n),
        })
        .collect();
    // The zones they name, numbered again in the order first named.
    let mut order: Vec<usize> = Vec::new();
    for (_, z) in &chosen {
        if !order.contains(z) {
            order.push(*z);
        }
    }
    let mut out = b"AYTZ\x01".to_vec();
    bytes(&mut out, ix.version.as_bytes());
    varint(&mut out, chosen.len() as u64);
    for (name, z) in &chosen {
        bytes(&mut out, name.as_bytes());
        varint(&mut out, order.iter().position(|o| o == z).unwrap() as u64);
    }
    varint(&mut out, order.len() as u64);
    for z in order {
        bytes(&mut out, ix.zones[z]);
    }
    out
}

/// Which zones a program carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Which {
    All,
    Named(BTreeSet<String>),
}

fn knows(name: &str) -> bool {
    index()
        .names
        .binary_search_by(|(n, _)| n.as_str().cmp(name))
        .is_ok()
}

/// A name of the database that differs from `name` only in case, or in
/// `_` and spaces: `asia/tokyo`, `America/New York`.
fn near(name: &str) -> Option<&'static str> {
    let fold = |s: &str| s.to_ascii_lowercase().replace(' ', "_");
    let want = fold(name);
    index()
        .names
        .iter()
        .find(|(n, _)| fold(n) == want)
        .map(|(n, _)| n.as_str())
}

/// The functions `Zone.named` and `Zone.find` of the prelude.
fn zone_fns(p: &TProgram) -> (Option<usize>, Option<usize>) {
    let find = |name: &str| p.funcs.iter().position(|f| f.prelude && f.name == name);
    (find("Zone.named"), find("Zone.find"))
}

/// Each `Zone.named(...)` outside the prelude names a zone, written as a
/// literal: what the module carries is known when it is compiled.
pub fn check(p: &TProgram) -> Result<(), CompileError> {
    let (Some(named), _) = zone_fns(p) else {
        return Ok(());
    };
    let mut err = None;
    for f in p.funcs.iter().filter(|f| !f.prelude) {
        walk(&f.body, &mut |e| {
            if err.is_some() {
                return;
            }
            if let TExprKind::Call(Callee::Func(j), args) = &e.kind
                && *j == named
            {
                err = literal(&args[0]).err();
            }
        });
    }
    err.map_or(Ok(()), Err)
}

fn literal(arg: &TExpr) -> Result<String, CompileError> {
    match &arg.kind {
        TExprKind::Str(name) if knows(name) => Ok(name.clone()),
        TExprKind::Str(name) => {
            let hint = match near(name) {
                Some(n) => format!("; did you mean \"{n}\"?"),
                None => String::new(),
            };
            Err(CompileError::new(
                arg.span,
                format!(
                    "no time zone \"{name}\" in the database (tzdata {}){hint}",
                    version()
                ),
            ))
        }
        _ => Err(CompileError::new(
            arg.span,
            "`Zone.named` takes the zone's name written as a literal, so that only that zone goes into the program; for a name known when it runs, use `Zone.find(name)`, which carries every zone".to_string(),
        )),
    }
}

/// The zones the functions that can run need, or `None` if none can read
/// them.
pub fn selected(p: &TProgram, live: &[bool]) -> Option<Which> {
    let (named, find) = zone_fns(p);
    let mut reads = false;
    let mut all = false;
    let mut names = BTreeSet::new();
    for (i, f) in p.funcs.iter().enumerate().filter(|(i, _)| live[*i]) {
        walk(&f.body, &mut |e| match &e.kind {
            TExprKind::TzData => reads = true,
            TExprKind::Call(Callee::Func(j), args) if Some(*j) == named && !p.funcs[i].prelude => {
                if let Ok(n) = literal(&args[0]) {
                    names.insert(n);
                }
            }
            TExprKind::Call(Callee::Func(j), _) if Some(*j) == find => all = true,
            _ => {}
        });
    }
    reads.then_some(if all { Which::All } else { Which::Named(names) })
}

fn walk(e: &TExpr, f: &mut impl FnMut(&TExpr)) {
    f(e);
    for_each_child_ref(e, &mut |c| walk(c, f));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_database_reads() {
        assert!(knows("Asia/Tokyo"));
        assert!(knows("Asia/Calcutta"));
        assert!(!knows("Asia/Tokio"));
        assert_eq!(near("asia/tokyo"), Some("Asia/Tokyo"));
        assert_eq!(near("America/New York"), Some("America/New_York"));
    }

    #[test]
    fn a_subset_is_the_same_form_with_fewer_zones() {
        let one = subset(&Which::Named(["Asia/Tokyo".to_string()].into()));
        let ix = read(Box::leak(one.into_boxed_slice())).unwrap();
        assert_eq!(ix.version, version());
        assert_eq!(ix.names, vec![("Asia/Tokyo".to_string(), 0)]);
        assert_eq!(ix.zones.len(), 1);
        let all = read(Box::leak(subset(&Which::All).into_boxed_slice())).unwrap();
        assert_eq!(all.names.len(), index().names.len());
        assert_eq!(all.zones.len(), index().zones.len());
    }
}
