//! Modules from other hosts (SPEC §13.2), fetched as in `go get`.
//!
//! A **module** is a git repository, named by its path without a scheme:
//! `github.com/owner/repo`. Its versions are its tags `vMAJOR.MINOR.PATCH`.
//! An import path that starts with a module path names a package in it:
//! `import "github.com/owner/repo/text"` is the directory `text` of the module.
//!
//! - `ayu.toml` lists the modules a project requires, at minimum versions:
//!   `"github.com/owner/repo" = "v1.2.0"` under `[dependencies]`.
//! - The **build list** takes, for every module reachable from the project
//!   through the `ayu.toml` files of the required versions, the highest version
//!   anything requires: minimal version selection, as in Go. No solver, and
//!   the result depends only on the files, not on what was published since.
//! - `ayu.lock` records the build list with each module's commit and a content
//!   hash. A build uses exactly that, and fetches a missing module again,
//!   checking it against the hash.
//! - Fetched modules live in `$AYU_HOME/pkg/<path>@<version>` (`AYU_HOME`
//!   defaults to `~/.ayu`). `AYU_GIT_MIRROR`, if set, replaces `https://` in
//!   front of module paths when cloning (for mirrors and tests).

use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A module version: a tag `vMAJOR.MINOR.PATCH`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Version(pub u64, pub u64, pub u64);

impl Version {
    pub fn parse(s: &str) -> Option<Version> {
        let mut parts = s.strip_prefix('v')?.split('.');
        let mut next = || -> Option<u64> {
            let p = parts.next()?;
            if p.is_empty()
                || !p.bytes().all(|b| b.is_ascii_digit())
                || (p.len() > 1 && p.starts_with('0'))
            {
                return None;
            }
            p.parse().ok()
        };
        let v = Version(next()?, next()?, next()?);
        parts.next().is_none().then_some(v)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "v{}.{}.{}", self.0, self.1, self.2)
    }
}

/// A module of the build list, as `ayu.lock` records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Locked {
    pub path: String,
    pub version: Version,
    pub commit: String,
    /// `sha256:<hex>` of the module's files; see [`hash_tree`].
    pub hash: String,
}

/// The module an import path belongs to: its first three segments
/// (`host/owner/repo`). `None` for a path that is not on another host.
pub fn module_of(import: &str) -> Option<&str> {
    if !crate::parser::is_remote(import) {
        return None;
    }
    let mut end = 0;
    for (n, seg) in import.split('/').enumerate() {
        if n == 3 {
            break;
        }
        end += seg.len() + usize::from(n > 0);
    }
    (import.split('/').count() >= 3).then(|| &import[..end])
}

/// Where modules are fetched from and kept.
pub struct Fetcher {
    pub home: PathBuf,
    pub mirror: Option<String>,
}

impl Fetcher {
    /// From `AYU_HOME` (default `~/.ayu`) and `AYU_GIT_MIRROR`.
    pub fn from_env() -> Fetcher {
        let home = std::env::var_os("AYU_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".ayu")))
            .unwrap_or_else(|| PathBuf::from(".ayu"));
        let mirror = std::env::var("AYU_GIT_MIRROR")
            .ok()
            .filter(|m| !m.is_empty());
        Fetcher { home, mirror }
    }

    /// The directory a module version is kept in.
    pub fn dir(&self, path: &str, version: Version) -> PathBuf {
        self.home.join("pkg").join(format!("{path}@{version}"))
    }

    fn url(&self, path: &str) -> String {
        match &self.mirror {
            Some(m) => format!("{}/{path}", m.trim_end_matches('/')),
            None => format!("https://{path}"),
        }
    }

    /// The module's released versions, from its tags.
    pub fn versions(&self, path: &str) -> Result<Vec<Version>, String> {
        let out = git(None, &["ls-remote", "--tags", "--refs", &self.url(path)])
            .map_err(|e| format!("cannot list the versions of {path}: {e}"))?;
        let mut vs: Vec<Version> = out
            .lines()
            .filter_map(|l| l.split_once("refs/tags/"))
            .filter_map(|(_, tag)| Version::parse(tag.trim()))
            .collect();
        vs.sort();
        Ok(vs)
    }

    /// Fetches a module version into the cache, if it is not there yet, and
    /// returns its commit and content hash.
    pub fn fetch(&self, path: &str, version: Version) -> Result<(String, String), String> {
        let dir = self.dir(path, version);
        let info = dir.with_extension(format!("{}.info", ext(&dir)));
        if dir.is_dir()
            && let Ok(text) = std::fs::read_to_string(&info)
            && let Some((commit, hash)) = text.trim().split_once(' ')
        {
            return Ok((commit.to_string(), hash.to_string()));
        }
        let parent = dir.parent().expect("a module directory has a parent");
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        let tmp = parent.join(format!(".tmp-{}-{}", std::process::id(), version));
        let _ = std::fs::remove_dir_all(&tmp);
        let tag = version.to_string();
        let url = self.url(path);
        git(
            None,
            &[
                "-c",
                "advice.detachedHead=false",
                "clone",
                "--quiet",
                "--depth",
                "1",
                "--branch",
                &tag,
                &url,
                &tmp.to_string_lossy(),
            ],
        )
        .map_err(|e| format!("cannot fetch {path}@{version}: {e}"))?;
        let commit = git(Some(&tmp), &["rev-parse", "HEAD"])
            .map_err(|e| format!("cannot fetch {path}@{version}: {e}"))?
            .trim()
            .to_string();
        let _ = std::fs::remove_dir_all(tmp.join(".git"));
        let hash = hash_tree(&tmp).map_err(|e| format!("cannot read {path}@{version}: {e}"))?;
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::rename(&tmp, &dir).map_err(|e| format!("cannot store {path}@{version}: {e}"))?;
        std::fs::write(&info, format!("{commit} {hash}\n"))
            .map_err(|e| format!("cannot store {path}@{version}: {e}"))?;
        Ok((commit, hash))
    }

    /// The directory of a locked module, fetched again if it is missing. A
    /// fetched module must match the lock's commit and hash.
    pub fn ensure(&self, m: &Locked) -> Result<PathBuf, String> {
        let dir = self.dir(&m.path, m.version);
        let (commit, hash) = self.fetch(&m.path, m.version)?;
        if commit != m.commit || hash != m.hash {
            return Err(format!(
                "{}@{} does not match ayu.lock: the lock has commit {} and {}, the module has commit {commit} and {hash}; if the tag was moved, run `ayu get` to accept the new contents",
                m.path, m.version, m.commit, m.hash
            ));
        }
        Ok(dir)
    }

    /// Minimal version selection: the build list for `requirements`, reading
    /// the `ayu.toml` of every reachable module version.
    pub fn resolve(&self, requirements: &[(String, Version)]) -> Result<Vec<Locked>, String> {
        let mut selected: BTreeMap<String, Version> = BTreeMap::new();
        let mut seen = HashSet::new();
        let mut queue: Vec<(String, Version)> = requirements.to_vec();
        while let Some((path, version)) = queue.pop() {
            if !seen.insert((path.clone(), version)) {
                continue;
            }
            let best = selected.entry(path.clone()).or_insert(version);
            *best = (*best).max(version);
            self.fetch(&path, version)?;
            let toml = self.dir(&path, version).join("ayu.toml");
            if let Ok(text) = std::fs::read_to_string(&toml) {
                let reqs =
                    dependencies(&text).map_err(|e| format!("{path}@{version}: ayu.toml: {e}"))?;
                queue.extend(reqs);
            }
        }
        selected
            .into_iter()
            .map(|(path, version)| {
                let (commit, hash) = self.fetch(&path, version)?;
                Ok(Locked {
                    path,
                    version,
                    commit,
                    hash,
                })
            })
            .collect()
    }
}

fn ext(dir: &Path) -> String {
    dir.extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn git(dir: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    if let Some(dir) = dir {
        cmd.current_dir(dir);
    }
    // Never stop to ask for credentials: a missing module is an error.
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    let out = cmd
        .args(args)
        .output()
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err
            .trim()
            .lines()
            .last()
            .unwrap_or("git failed")
            .to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A content hash of the files under `dir`: SHA-256 over each file's path
/// (relative, with `/`), length and bytes, in path order.
pub fn hash_tree(dir: &Path) -> std::io::Result<String> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                walk(&path, base, out)?;
            } else {
                out.push(path.strip_prefix(base).expect("under base").to_path_buf());
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    walk(dir, dir, &mut files)?;
    let mut names: Vec<String> = files
        .iter()
        .map(|p| {
            p.components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/")
        })
        .collect();
    names.sort();
    let mut h = Sha256::new();
    for name in &names {
        let bytes = std::fs::read(dir.join(name))?;
        h.update(name.as_bytes());
        h.update([0]);
        h.update((bytes.len() as u64).to_le_bytes());
        h.update(&bytes);
    }
    let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("sha256:{hex}"))
}

// ------------------------------------------------------------ ayu.toml / ayu.lock
//
// Only the parts of TOML these files use: `[section]` and `[[section]]`
// headers, `key = "string"` with bare or quoted keys, and `#` comments.

fn strip_comment(line: &str) -> &str {
    let mut in_str = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => in_str = !in_str,
            '#' if !in_str => return line[..i].trim(),
            _ => {}
        }
    }
    line.trim()
}

/// `key = "value"` -> (key, value).
fn key_value(line: &str) -> Option<(String, String)> {
    let (k, v) = line.split_once('=')?;
    let k = k.trim();
    let k = k
        .strip_prefix('"')
        .and_then(|k| k.strip_suffix('"'))
        .unwrap_or(k);
    let v = v.trim().strip_prefix('"')?.strip_suffix('"')?;
    Some((k.to_string(), v.to_string()))
}

/// The `[dependencies]` of an `ayu.toml`: module path and minimum version.
pub fn dependencies(toml: &str) -> Result<Vec<(String, Version)>, String> {
    let mut out = Vec::new();
    let mut section = String::new();
    for (n, line) in toml.lines().enumerate() {
        let line = strip_comment(line);
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            section = line
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_string();
            continue;
        }
        if section != "dependencies" {
            continue;
        }
        let bad = || {
            format!(
                "line {}: expected `\"host/owner/repo\" = \"v1.2.3\"`",
                n + 1
            )
        };
        let (path, v) = key_value(line).ok_or_else(bad)?;
        if module_of(&path) != Some(path.as_str()) {
            return Err(format!(
                "line {}: {path:?} is not a module path (host/owner/repo)",
                n + 1
            ));
        }
        let version = Version::parse(&v)
            .ok_or_else(|| format!("line {}: {v:?} is not a version like \"v1.2.3\"", n + 1))?;
        out.push((path, version));
    }
    Ok(out)
}

/// Sets `path = version` in the `[dependencies]` of an `ayu.toml`, keeping
/// the rest of the file as it is.
pub fn set_dependency(toml: &str, path: &str, version: Version) -> String {
    let entry = format!("\"{path}\" = \"{version}\"");
    let mut lines: Vec<String> = toml.lines().map(str::to_string).collect();
    let mut section = String::new();
    let mut last_in_deps = None;
    for i in 0..lines.len() {
        let line = strip_comment(&lines[i]).to_string();
        if line.starts_with('[') {
            section = line
                .trim_matches(|c| c == '[' || c == ']')
                .trim()
                .to_string();
            if section == "dependencies" {
                last_in_deps = Some(i);
            }
            continue;
        }
        if section == "dependencies" {
            if let Some((k, _)) = key_value(&line)
                && k == path
            {
                lines[i] = entry;
                return lines.join("\n") + "\n";
            }
            if !line.is_empty() {
                last_in_deps = Some(i);
            }
        }
    }
    match last_in_deps {
        Some(i) => lines.insert(i + 1, entry),
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("[dependencies]".into());
            lines.push(entry);
        }
    }
    lines.join("\n") + "\n"
}

/// Reads an `ayu.lock`.
pub fn read_lock(text: &str) -> Result<Vec<Locked>, String> {
    let mut out = Vec::new();
    let mut cur: Option<BTreeMap<String, String>> = None;
    let finish = |m: BTreeMap<String, String>, out: &mut Vec<Locked>| -> Result<(), String> {
        let get = |k: &str| m.get(k).cloned().ok_or(format!("a module without `{k}`"));
        let version = get("version")?;
        out.push(Locked {
            path: get("path")?,
            version: Version::parse(&version).ok_or(format!("bad version {version:?}"))?,
            commit: get("commit")?,
            hash: get("hash")?,
        });
        Ok(())
    };
    for line in text.lines() {
        let line = strip_comment(line);
        if line.is_empty() {
            continue;
        }
        if line == "[[module]]" {
            if let Some(m) = cur.take() {
                finish(m, &mut out)?;
            }
            cur = Some(BTreeMap::new());
        } else if let (Some(m), Some((k, v))) = (cur.as_mut(), key_value(line)) {
            m.insert(k, v);
        } else {
            return Err(format!("unexpected line {line:?}"));
        }
    }
    if let Some(m) = cur {
        finish(m, &mut out)?;
    }
    Ok(out)
}

/// Writes an `ayu.lock`.
pub fn write_lock(modules: &[Locked]) -> String {
    let mut out =
        String::from("# Written by `ayu get`: the exact modules a build uses. Commit this file.\n");
    for m in modules {
        out += &format!(
            "\n[[module]]\npath = \"{}\"\nversion = \"{}\"\ncommit = \"{}\"\nhash = \"{}\"\n",
            m.path, m.version, m.commit, m.hash
        );
    }
    out
}

/// `ayu get [path[@version]]...` in the project at `root`: records each
/// module in `ayu.toml` (at the given version, or its latest), then writes the
/// build list to `ayu.lock`. Returns the build list.
pub fn get(fetcher: &Fetcher, root: &Path, args: &[String]) -> Result<Vec<Locked>, String> {
    let toml_path = root.join("ayu.toml");
    let mut toml = std::fs::read_to_string(&toml_path).unwrap_or_default();
    for arg in args {
        let (path, version) = match arg.split_once('@') {
            Some((p, v)) => (
                p,
                Some(Version::parse(v).ok_or(format!("{v:?} is not a version like v1.2.3"))?),
            ),
            None => (arg.as_str(), None),
        };
        let Some(module) = module_of(path) else {
            return Err(format!(
                "{path:?} is not a module path: expected host/owner/repo, as in github.com/owner/repo"
            ));
        };
        let version = match version {
            Some(v) => v,
            None => *fetcher
                .versions(module)?
                .last()
                .ok_or(format!("{module} has no version tags (like v0.1.0)"))?,
        };
        toml = set_dependency(&toml, module, version);
    }
    let requirements = dependencies(&toml).map_err(|e| format!("ayu.toml: {e}"))?;
    let list = fetcher.resolve(&requirements)?;
    if !args.is_empty() {
        std::fs::write(&toml_path, &toml).map_err(|e| format!("cannot write ayu.toml: {e}"))?;
    }
    std::fs::write(root.join("ayu.lock"), write_lock(&list))
        .map_err(|e| format!("cannot write ayu.lock: {e}"))?;
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_and_module_paths() {
        assert_eq!(Version::parse("v1.20.3"), Some(Version(1, 20, 3)));
        for bad in [
            "1.2.3",
            "v1.2",
            "v1.2.3.4",
            "v01.2.3",
            "v1.2.x",
            "v1.2.3-rc1",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        assert!(Version(1, 10, 0) > Version(1, 9, 9));
        assert_eq!(module_of("github.com/a/b/c/d"), Some("github.com/a/b"));
        assert_eq!(module_of("github.com/a/b"), Some("github.com/a/b"));
        assert_eq!(module_of("github.com/a"), None);
        assert_eq!(module_of("util/text"), None);
    }

    #[test]
    fn toml_dependencies_are_edited_in_place() {
        let toml = "[package]\nname = \"x\" # the name\n\n[lint]\nlong_function = \"warn\"\n";
        let t = set_dependency(toml, "github.com/a/b", Version(1, 0, 0));
        assert!(t.starts_with(toml), "{t}");
        assert!(
            t.ends_with("\n[dependencies]\n\"github.com/a/b\" = \"v1.0.0\"\n"),
            "{t}"
        );
        let t = set_dependency(&t, "github.com/c/d", Version(0, 2, 0));
        let t = set_dependency(&t, "github.com/a/b", Version(1, 1, 0));
        assert_eq!(
            dependencies(&t).unwrap(),
            [
                ("github.com/a/b".to_string(), Version(1, 1, 0)),
                ("github.com/c/d".to_string(), Version(0, 2, 0))
            ]
        );
        assert!(dependencies("[dependencies]\nfoo = \"v1.0.0\"").is_err());
        assert!(dependencies("[dependencies]\n\"github.com/a/b\" = \"1.0\"").is_err());
    }

    #[test]
    fn lock_round_trips() {
        let list = vec![Locked {
            path: "github.com/a/b".into(),
            version: Version(1, 2, 3),
            commit: "abc".into(),
            hash: "sha256:00".into(),
        }];
        assert_eq!(read_lock(&write_lock(&list)).unwrap(), list);
    }
}
