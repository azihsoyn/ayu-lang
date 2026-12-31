//! The functions whose check passed, kept from one `ayu check` to the next
//! under `$AYU_HOME/cache/checked`, so that a function that has not changed
//! is not checked again.
//!
//! A program's text is of two kinds ([`crate::ast::Texts`]): the bodies of
//! the functions that are not generic, each by itself, and everything else.
//! A record is for one "everything else" (and one compiler, mode and set of
//! language versions): it lists the bodies that passed with it. So a change
//! to one body checks that body again, and a change to anything else (a
//! type, a signature, an impl, a generic function's body, an import)
//! checks everything again.
//!
//! `AYU_NO_CACHE` turns it off, as it does what `ayu test` keeps.

use crate::ast::Texts;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

/// What was kept for a program, read once.
pub struct Records {
    file: PathBuf,
    head: u64,
    /// How many generic instances the program has, at most.
    made: u64,
    passed: HashSet<u64>,
}

impl Records {
    /// The record of the program at `input`, whose text is `texts`; `more`
    /// is what else a check depends on (the mode, the language versions).
    /// With none kept for this text, one with no function in it.
    pub fn open(input: &Path, texts: &Texts, more: &str) -> Option<Records> {
        if std::env::var_os("AYU_NO_CACHE").is_some() {
            return None;
        }
        let dir = crate::module::Fetcher::from_env()
            .home
            .join("cache")
            .join("checked");
        let mut h = std::collections::hash_map::DefaultHasher::new();
        input
            .canonicalize()
            .unwrap_or_else(|_| input.to_path_buf())
            .hash(&mut h);
        let file = dir.join(format!("{:016x}", h.finish()));
        let mut h = std::collections::hash_map::DefaultHasher::new();
        compiler()?.hash(&mut h);
        more.hash(&mut h);
        h.write_u64(texts.rest);
        let head = h.finish();
        let mut passed = HashSet::new();
        let mut made = 0;
        if let Ok(bytes) = std::fs::read(&file) {
            let mut words = bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|w| u64::from_le_bytes(*w));
            if words.next() == Some(head)
                && let Some(n) = words.next()
            {
                made = n;
                passed.extend(words);
            }
        }
        Some(Records {
            file,
            head,
            made,
            passed,
        })
    }

    /// The functions of `texts` that passed, each by its place, with its
    /// name.
    pub fn passed(&self, texts: &Texts) -> crate::typeck::Passed {
        let fns: HashMap<_, _> = texts
            .bodies
            .iter()
            .filter(|b| self.passed.contains(&b.key))
            .map(|b| ((b.span.file, b.span.line, b.span.col), b.name.clone()))
            .collect();
        crate::typeck::Passed {
            made: if fns.is_empty() {
                0
            } else {
                self.made as usize
            },
            fns,
            now: Default::default(),
        }
    }

    /// Keeps that every function of `texts` passed. A record that cannot be
    /// written is one that is not kept: the next check checks everything.
    /// `made` is how many generic instances it has, at most.
    pub fn keep(&self, texts: &Texts, made: usize) {
        if texts.bodies.iter().all(|b| self.passed.contains(&b.key))
            && self.passed.len() == texts.bodies.len()
        {
            return;
        }
        let mut bytes = Vec::with_capacity(8 * (texts.bodies.len() + 2));
        bytes.extend(self.head.to_le_bytes());
        bytes.extend((made as u64).to_le_bytes());
        for b in &texts.bodies {
            bytes.extend(b.key.to_le_bytes());
        }
        if let Some(dir) = self.file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Written whole, then put in place: a reader sees the old or the new.
        let tmp = self.file.with_extension(format!("{}", std::process::id()));
        if std::fs::write(&tmp, bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &self.file);
        }
    }
}

/// The compiler that wrote a record, which is the only one to read it. A
/// build without the cache of `ayu test` (the runner alone) keeps none.
fn compiler() -> Option<String> {
    #[cfg(feature = "runner")]
    return Some(crate::testcache::compiler());
    #[cfg(not(feature = "runner"))]
    None
}
