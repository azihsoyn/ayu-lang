//! What `ayu test` runs, and how many at once (SPEC §12.2).
//!
//! A path is a program (a `.ayu` file) or a directory. A directory is
//! walked: in a project (an `ayu.toml` here or above), each directory with
//! `.ayu` files is a package, tested on its own (its own `test` blocks, not
//! those of what it imports); outside one, each file is a program, as
//! `ayu run file.ayu` takes it. With no
//! path, the project's directory is walked. Packages are compiled and run by
//! a pool of workers; their results are printed in the order of the walk.

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};

/// What [`units`] skips when it walks: hidden directories, and those that
/// hold what tools build or fetch.
fn skipped(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "target" | "node_modules")
}

/// The programs and packages to test under `paths`, in a stable order, with
/// no repeats. A directory whose files have no `test` block is left out
/// without compiling it.
pub fn units(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for p in paths {
        if p.is_file() {
            out.push(p.clone());
        } else if p.is_dir() {
            walk(p, &mut out)?;
        } else {
            return Err(format!("{}: no such file or directory", p.display()));
        }
    }
    // `./billing` is shown as `billing`.
    for p in &mut out {
        if let Ok(rest) = p.strip_prefix(".")
            && !rest.as_os_str().is_empty()
        {
            *p = rest.to_path_buf();
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|p| seen.insert(p.clone()));
    Ok(out)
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
pub fn run_ordered<I: Sync, T: Send>(
    items: &[I],
    jobs: usize,
    work: impl Fn(&I) -> T + Sync,
    mut emit: impl FnMut(usize, T),
) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: Mutex<Vec<Option<T>>> = Mutex::new((0..items.len()).map(|_| None).collect());
    let ready = Condvar::new();
    std::thread::scope(|scope| {
        for _ in 0..jobs.clamp(1, items.len().max(1)) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let result = work(item);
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
                    emit(i, r);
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
            .map(|p| p.strip_prefix(&root).unwrap().display().to_string())
            .collect();
        assert_eq!(rel, ["", "billing", "util/deep"]);
        // A file is itself, and a repeat is dropped.
        let main = root.join("main.ayu");
        let got = units(&[main.clone(), main.clone(), root.join("billing")]).unwrap();
        assert_eq!(got, [main, root.join("billing")]);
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
        let got = units(std::slice::from_ref(&root)).unwrap();
        assert_eq!(got, [root.join("a.ayu"), root.join("c.ayu")]);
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
