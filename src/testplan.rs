//! What `ayu test` runs, and how many at once (SPEC §12.2).
//!
//! A path is a program (a `.ayu` file) or a directory. A directory is
//! walked: in a project (an `ayu.toml` here or above), each directory with
//! `.ayu` files is a package, tested on its own (its own `test` blocks, not
//! those of what it imports); outside one, each file is a program, as
//! `ayu run file.ayu` takes it. With no
//! path, the project's directory is walked. A file in a project is its
//! package, keeping the tests written in that file; `file.ayu:42` keeps the
//! test (or the case) written at line 42. Packages are compiled and run by
//! a pool of workers; their results are printed in the order of the walk.

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};

/// What [`units`] skips when it walks: hidden directories, and those that
/// hold what tools build or fetch.
fn skipped(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "target" | "node_modules")
}

/// A program or a package to test, and which of its tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub path: PathBuf,
    /// The names of the tests to run (a case's is `test / case`); `None`:
    /// all of them.
    pub only: Option<Vec<String>>,
}

/// The programs and packages to test under `paths`, in a stable order, with
/// no repeats. A directory whose files have no `test` block is left out
/// without compiling it. A path may end in `:line`.
pub fn units(paths: &[PathBuf]) -> Result<Vec<Unit>, String> {
    let mut out: Vec<Unit> = Vec::new();
    for p in paths {
        let (p, line) = split_line(p);
        if p.is_file() {
            let names = match line {
                Some(n) => Some(tests_at(&p, n)?),
                None => None,
            };
            match package_of(&p) {
                // In a project a file is its package, keeping the tests the
                // file has.
                Some(dir) => {
                    let names = match names {
                        Some(n) => n,
                        None => tests_in(&p)?,
                    };
                    out.push(Unit {
                        path: dir,
                        only: Some(names),
                    });
                }
                None => out.push(Unit {
                    path: p,
                    only: names,
                }),
            }
        } else if line.is_some() {
            return Err(format!(
                "{}: a line is given for a file, not a directory",
                p.display()
            ));
        } else if p.is_dir() {
            let mut dirs = Vec::new();
            walk(&p, &mut dirs)?;
            out.extend(dirs.into_iter().map(|path| Unit { path, only: None }));
        } else {
            return Err(format!("{}: no such file or directory", p.display()));
        }
    }
    // `./billing` is shown as `billing`, and `billing/x_test.ayu`'s package
    // is `billing`, as the walk names it.
    for u in &mut out {
        if let Ok(rest) = u.path.strip_prefix(".")
            && !rest.as_os_str().is_empty()
        {
            u.path = rest.to_path_buf();
        }
        if u.path.as_os_str().is_empty() {
            u.path = PathBuf::from(".");
        }
    }
    // One unit per path: a whole package wins over some of its tests, and
    // the tests asked for twice are put together.
    let mut merged: Vec<Unit> = Vec::new();
    for u in out {
        match merged.iter_mut().find(|m| m.path == u.path) {
            None => merged.push(u),
            Some(m) => match (&mut m.only, u.only) {
                (None, _) => {}
                (only @ Some(_), None) => *only = None,
                (Some(names), Some(more)) => {
                    for n in more {
                        if !names.contains(&n) {
                            names.push(n);
                        }
                    }
                }
            },
        }
    }
    Ok(merged)
}

/// `x_test.ayu:42` is the file and line 42; a path without a line is itself.
fn split_line(p: &Path) -> (PathBuf, Option<usize>) {
    let text = p.to_string_lossy();
    if let Some((file, line)) = text.rsplit_once(':')
        && !line.is_empty()
        && line.bytes().all(|b| b.is_ascii_digit())
        && !p.exists()
    {
        return (PathBuf::from(file), line.parse().ok());
    }
    (p.to_path_buf(), None)
}

/// The package a file belongs to, if it is in a project: its directory.
fn package_of(file: &Path) -> Option<PathBuf> {
    let dir = file
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let dir = if dir.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        dir
    };
    in_project(&dir).then_some(dir)
}

/// A test written in a file: its name, the lines it spans (to the next
/// item), and its cases with the lines each spans.
struct Written {
    name: String,
    lines: std::ops::Range<usize>,
    cases: Vec<(String, std::ops::Range<usize>)>,
}

fn written(file: &Path) -> Result<Vec<Written>, String> {
    use crate::ast::Item;
    let shown = file.display();
    let src = std::fs::read_to_string(file).map_err(|e| format!("{shown}: {e}"))?;
    let tokens = crate::lexer::lex(&src).map_err(|e| format!("{shown}:{e}"))?;
    let program = crate::parser::parse(tokens, &src).map_err(|e| format!("{shown}:{e}"))?;
    let line = |i: &Item| match i {
        Item::Fn(d) => d.span.line,
        Item::Struct(d) => d.span.line,
        Item::Enum(d) => d.span.line,
        Item::Trait(d) => d.span.line,
        Item::Impl(d) => d.span.line,
        Item::Capability(d) => d.span.line,
    };
    let mut starts: Vec<usize> = program.items.iter().map(line).collect();
    starts.sort_unstable();
    // The last item runs to the end of the file.
    let last = src.lines().count() + 1;
    let next = |from: usize| starts.iter().copied().find(|&s| s > from).unwrap_or(last);
    let mut out = Vec::new();
    for item in &program.items {
        let Item::Fn(d) = item else { continue };
        let Some(name) = &d.test else { continue };
        if d.is_bench() {
            continue;
        }
        let end = next(d.span.line);
        let mut cases = Vec::new();
        for (k, c) in d.cases.iter().enumerate() {
            let until = d.cases.get(k + 1).map_or(end, |n| n.span.line);
            cases.push((format!("{name} / {}", c.name), c.span.line..until));
        }
        out.push(Written {
            name: name.clone(),
            lines: d.span.line..end,
            cases,
        });
    }
    Ok(out)
}

/// The names of the tests a file has, cases by their own names.
fn tests_in(file: &Path) -> Result<Vec<String>, String> {
    Ok(written(file)?
        .into_iter()
        .flat_map(|t| {
            if t.cases.is_empty() {
                vec![t.name]
            } else {
                t.cases.into_iter().map(|(n, _)| n).collect()
            }
        })
        .collect())
}

/// The test written at `line`: a case if the line is in one, else every
/// case of the test, or the test.
fn tests_at(file: &Path, line: usize) -> Result<Vec<String>, String> {
    let tests = written(file)?;
    let Some(t) = tests.iter().find(|t| t.lines.contains(&line)) else {
        let starts: Vec<String> = tests.iter().map(|t| t.lines.start.to_string()).collect();
        return Err(if starts.is_empty() {
            format!(
                "{}:{line}: no test there; the file has none",
                file.display()
            )
        } else {
            format!(
                "{}:{line}: no test there; the file's tests start at lines {}",
                file.display(),
                starts.join(", ")
            )
        });
    };
    if let Some((name, _)) = t.cases.iter().find(|(_, l)| l.contains(&line)) {
        return Ok(vec![name.clone()]);
    }
    Ok(if t.cases.is_empty() {
        vec![t.name.clone()]
    } else {
        t.cases.iter().map(|(n, _)| n.clone()).collect()
    })
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    entries.sort();
    let files: Vec<&PathBuf> = entries
        .iter()
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "ayu"))
        .collect();
    if in_project(dir) {
        if files.iter().any(|f| has_test(f)) {
            out.push(dir.to_path_buf());
        }
    } else {
        out.extend(files.into_iter().filter(|f| has_test(f)).cloned());
    }
    for sub in entries.iter().filter(|p| p.is_dir()) {
        let name = sub.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if !skipped(name) {
            walk(sub, out)?;
        }
    }
    Ok(())
}

/// Whether `dir` is in a project: an `ayu.toml` there or above.
fn in_project(dir: &Path) -> bool {
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    dir.ancestors().any(|d| d.join("ayu.toml").is_file())
}

/// Whether a file may have a `test` block: a line that starts with `test`
/// and a string. A string that only looks like one costs a compile, no more.
fn has_test(file: &Path) -> bool {
    std::fs::read_to_string(file).is_ok_and(|text| {
        text.lines().any(|l| {
            l.trim_start()
                .strip_prefix("test")
                .is_some_and(|rest| rest.trim_start().starts_with('"'))
        })
    })
}

/// How many packages run at once unless `-j` says: the machine's cores,
/// at most 8, since each compile holds its own memory under the command's
/// cap (`AYU_MAX_MEMORY_MB`).
pub fn default_jobs() -> usize {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .clamp(1, 8)
}

/// Runs `work` on each item with `jobs` workers, and hands each result to
/// `emit` in the items' order, as soon as it and those before it are done.
/// A panic in `work` goes on here, once the items before it are emitted:
/// its worker would otherwise end with no result, waited for forever.
pub fn run_ordered<I: Sync, T: Send>(
    items: &[I],
    jobs: usize,
    work: impl Fn(&I) -> T + Sync,
    mut emit: impl FnMut(usize, T),
) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    type Outcome<T> = std::thread::Result<T>;
    let done: Mutex<Vec<Option<Outcome<T>>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    let ready = Condvar::new();
    std::thread::scope(|scope| {
        for _ in 0..jobs.clamp(1, items.len().max(1)) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let result =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(item)));
                    done.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(result);
                    ready.notify_all();
                }
            });
        }
        let mut done_guard = done.lock().unwrap_or_else(|e| e.into_inner());
        for i in 0..items.len() {
            loop {
                if let Some(r) = done_guard[i].take() {
                    // Printing waits for nothing the workers hold.
                    drop(done_guard);
                    match r {
                        Ok(r) => emit(i, r),
                        Err(panic) => std::panic::resume_unwind(panic),
                    }
                    done_guard = done.lock().unwrap_or_else(|e| e.into_inner());
                    break;
                }
                done_guard = ready.wait(done_guard).unwrap_or_else(|e| e.into_inner());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_in_the_work_reaches_the_caller() {
        let items = [1, 2, 3];
        let mut seen = Vec::new();
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_ordered(
                &items,
                2,
                |&n| if n == 2 { panic!("item 2") } else { n },
                |_, n| seen.push(n),
            )
        }));
        assert!(caught.is_err());
        assert_eq!(seen, [1]);
    }

    #[test]
    fn a_walk_finds_the_packages_with_tests_and_skips_the_rest() {
        let root = std::env::temp_dir().join(format!("ayu-testplan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (file, text) in [
            ("ayu.toml", "[package]\nname = \"p\"\n"),
            (
                "main.ayu",
                "pub fn main() {}\n\ntest \"a\" { assert(true) }\n",
            ),
            ("billing/billing.ayu", "pub fn f() -> Int = 1\n"),
            ("billing/billing_test.ayu", "test \"b\" { assert(true) }\n"),
            ("util/util.ayu", "pub fn g() -> Int = 2\n"),
            ("util/deep/deep.ayu", "  test   \"c\" { assert(true) }\n"),
            ("target/x/x.ayu", "test \"no\" { assert(true) }\n"),
            (".git/y.ayu", "test \"no\" { assert(true) }\n"),
        ] {
            let p = root.join(file);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let got = units(std::slice::from_ref(&root)).unwrap();
        let rel: Vec<String> = got
            .iter()
            .map(|u| u.path.strip_prefix(&root).unwrap().display().to_string())
            .collect();
        assert_eq!(rel, ["", "billing", "util/deep"]);
        assert!(got.iter().all(|u| u.only.is_none()));
        // In a project a file is its package, keeping the file's tests; a
        // repeat is dropped, and a whole package wins over a file of it.
        let main = root.join("main.ayu");
        let billing_test = root.join("billing/billing_test.ayu");
        let got = units(&[
            main.clone(),
            main.clone(),
            billing_test,
            root.join("billing"),
        ])
        .unwrap();
        let unit = |path: PathBuf, only: Option<&[&str]>| Unit {
            path,
            only: only.map(|o| o.iter().map(|s| s.to_string()).collect()),
        };
        assert_eq!(
            got,
            [
                unit(root.clone(), Some(&["a"])),
                unit(root.join("billing"), None)
            ]
        );
        assert!(units(&[root.join("nope")]).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Outside a project, a directory holds programs, one per file.
    #[test]
    fn outside_a_project_each_file_is_a_program() {
        let root = std::env::temp_dir().join(format!("ayu-testplan-loose-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.ayu"), "test \"a\" { assert(true) }\n").unwrap();
        std::fs::write(root.join("b.ayu"), "pub fn main() {}\n").unwrap();
        std::fs::write(root.join("c.ayu"), "test \"c\" { assert(true) }\n").unwrap();
        let got: Vec<PathBuf> = units(std::slice::from_ref(&root))
            .unwrap()
            .into_iter()
            .map(|u| u.path)
            .collect();
        assert_eq!(got, [root.join("a.ayu"), root.join("c.ayu")]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// `file:line` keeps the test written there, or the case.
    #[test]
    fn a_line_picks_the_test_or_the_case_written_there() {
        let root = std::env::temp_dir().join(format!("ayu-testplan-lines-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let file = root.join("t.ayu");
        std::fs::write(
            &file,
            "test \"a\" {\n  assert(true)\n}\n\nfn helper() -> Int = 1\n\n\
             test \"b\" {\n  each case { run case(1) }\n  case \"one\" (n: Int) { assert(n == 1) }\n\
             case \"two\" (n: Int) {\n    assert(n == 1)\n  }\n}\n",
        )
        .unwrap();
        let at = |line: usize| -> Result<Vec<String>, String> {
            let p = PathBuf::from(format!("{}:{line}", file.display()));
            units(&[p]).map(|u| u[0].only.clone().unwrap())
        };
        assert_eq!(at(1).unwrap(), ["a"]);
        assert_eq!(at(2).unwrap(), ["a"]);
        assert_eq!(at(7).unwrap(), ["b / one", "b / two"]);
        assert_eq!(at(8).unwrap(), ["b / one", "b / two"]);
        assert_eq!(at(9).unwrap(), ["b / one"]);
        assert_eq!(at(11).unwrap(), ["b / two"]);
        let err = at(5).unwrap_err();
        assert!(
            err.ends_with(":5: no test there; the file's tests start at lines 1, 7"),
            "{err}"
        );
        // A line of each, and the same test twice, are one unit.
        let got = units(&[
            PathBuf::from(format!("{}:9", file.display())),
            PathBuf::from(format!("{}:1", file.display())),
            PathBuf::from(format!("{}:9", file.display())),
        ])
        .unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].only.as_deref().unwrap(), ["b / one", "a"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn results_come_in_order_whatever_finishes_first() {
        let items: Vec<u64> = vec![30, 0, 20, 0, 10];
        let mut got = Vec::new();
        run_ordered(
            &items,
            4,
            |ms| {
                std::thread::sleep(std::time::Duration::from_millis(*ms));
                *ms * 2
            },
            |i, r| got.push((i, r)),
        );
        assert_eq!(got, [(0, 60), (1, 0), (2, 40), (3, 0), (4, 20)]);
    }
}
