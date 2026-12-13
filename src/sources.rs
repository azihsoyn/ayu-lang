//! The text of a source file: what an editor holds and has not saved yet,
//! or else what is on disk. `ayu lsp` (§12.6) holds the text of the files
//! open in the editor, so a program is checked as it is being written; every
//! other command finds nothing held and reads the disk.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The files an editor holds, by their canonical path.
static HELD: Mutex<Option<HashMap<PathBuf, String>>> = Mutex::new(None);

/// The text of `path`: the editor's, if it holds the file, else the disk's.
pub fn read(path: &Path) -> std::io::Result<String> {
    if let Some(text) = held(path) {
        return Ok(text);
    }
    std::fs::read_to_string(path)
}

/// The text an editor holds for `path`, if it holds the file.
pub fn held(path: &Path) -> Option<String> {
    let held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let files = held.as_ref().filter(|f| !f.is_empty())?;
    files.get(&key(path)).cloned()
}

/// From now on `path` reads as `text`.
pub fn hold(path: &Path, text: String) {
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    held.get_or_insert_with(HashMap::new)
        .insert(key(path), text);
}

/// From now on `path` reads from the disk again.
pub fn release(path: &Path) {
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(files) = held.as_mut() {
        files.remove(&key(path));
    }
}

/// One name for a file however it is reached: a link or `..` in the path
/// leads to the same text.
fn key(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_file_reads_as_held_until_it_is_released() {
        let dir = std::env::temp_dir().join(format!("ayu-sources-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let file = dir.join("main.ayu");
        std::fs::write(&file, "on disk").unwrap();
        hold(&file, "held".to_string());
        assert_eq!(read(&file).unwrap(), "held");
        // Another way to the same file finds the same text.
        assert_eq!(read(&dir.join("sub/../main.ayu")).unwrap(), "held");
        release(&file);
        assert_eq!(read(&file).unwrap(), "on disk");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
