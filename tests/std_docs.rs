//! The reference in `docs/` (the prelude's, `docs/prelude.md`, and the
//! standard packages', `docs/std/`) is made from their `///` comments by
//! `ayu docs` (SPEC §12), and must be what the code makes now.

/// Public items with no `///` comment. They only go down: document an item
/// and lower its count, and give every new public item a comment.
const UNDOCUMENTED_STD: usize = 51;
const UNDOCUMENTED_PRELUDE: usize = 158;

#[test]
fn the_reference_is_made_from_the_code() {
    let pages = ayu::docs::pages().unwrap();
    let mut stale = Vec::new();
    for page in &pages {
        let path = std::path::Path::new("docs").join(&page.file);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(page.markdown.as_str()) {
            stale.push(path.display().to_string());
        }
    }
    let mut files: Vec<String> = std::fs::read_dir("docs/std")
        .unwrap()
        .map(|e| format!("std/{}", e.unwrap().file_name().to_string_lossy()))
        .collect();
    files.push("prelude.md".into());
    files.push("cli.md".into());
    files.sort();
    let mut made: Vec<String> = pages.iter().map(|p| p.file.clone()).collect();
    made.sort();
    assert_eq!(
        files, made,
        "docs/std holds a file `ayu docs` does not make"
    );
    assert!(
        stale.is_empty(),
        "run `ayu docs`: {stale:?} differ from the code"
    );
    for (prelude, most) in [(false, UNDOCUMENTED_STD), (true, UNDOCUMENTED_PRELUDE)] {
        let undocumented: Vec<&String> = pages
            .iter()
            .filter(|p| p.file != "cli.md" && (p.file == "prelude.md") == prelude)
            .flat_map(|p| &p.undocumented)
            .collect();
        assert!(
            undocumented.len() <= most,
            "public items with no `///` comment: {} (at most {most}): {undocumented:?}",
            undocumented.len()
        );
    }
}
