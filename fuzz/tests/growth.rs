//! Each text of `tests/growth/` names what it declares above its
//! `//! @added` line the same with what is below it: a regression of a
//! naming rule under growth fails here with the names it renames.
//!
//! `tests/growth/open/` holds the additions that still rename, each a
//! rule that isn't local to what it names yet. One that stops renaming
//! fails here too, to be moved up.

use std::path::{Path, PathBuf};

use ts_gen_fuzz::oracle::growth::{case, check};

fn cases(dir: &str) -> Vec<(String, String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir);
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.to_string_lossy().ends_with(".d.ts"))
        .collect();
    paths.sort();
    assert!(!paths.is_empty(), "no growth cases in {}", dir.display());
    let read = |path: PathBuf| {
        let text = std::fs::read_to_string(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let (base, grown) = case(&text).unwrap_or_else(|| panic!("{name}: no `//! @added` line"));
        (name, base, grown)
    };
    paths.into_iter().map(read).collect()
}

#[test]
fn additions_rename_nothing() {
    let mut failed = Vec::new();
    for (name, base, grown) in cases("tests/growth") {
        if let Err(f) = check(&base, &grown) {
            failed.push(format!("{name}: {}", f.message));
        }
    }
    assert!(failed.is_empty(), "\n{}", failed.join("\n\n"));
}

#[test]
fn open_additions_still_rename() {
    for (name, base, grown) in cases("tests/growth/open") {
        assert!(
            check(&base, &grown).is_err(),
            "{name} renames nothing now: move it to tests/growth/"
        );
    }
}
