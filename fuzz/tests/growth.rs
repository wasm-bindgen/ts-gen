//! Each text of `tests/growth/` names what it declares above its
//! `//! @added` line the same with what is below it: a regression of a
//! naming rule under growth fails here with the names it renames.
//!
//! `tests/growth/open/` holds the additions that still rename, each a
//! rule that isn't local to what it names yet. One that stops renaming
//! fails here too, to be moved up.

use std::path::{Path, PathBuf};

use ts_gen_fuzz::oracle::growth::{case, check, names};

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

/// A constant has no key (IR.md §6): it's named by where it's declared,
/// as its type and value, so two of them share no name.
#[test]
fn constants_are_named() {
    let cases = cases("tests/growth");
    let (_, base, _) = cases.iter().find(|c| c.0 == "constants.d.ts").unwrap();
    let names = names(base).unwrap();
    let constants = names
        .iter()
        .filter(|(name, _)| name.starts_with("ir const "));
    let constants: Vec<String> = constants
        .map(|(name, value)| format!("{name}: {value}"))
        .collect();
    assert_eq!(
        constants,
        [
            "ir const null [\"Usage\"] null \"MAP_READ\": \"f64\" = 1",
            "ir const null [] \"Shape\" \"KIND\": \"u16\" = 7",
            "ir const null [] \"Shape\" \"SIDES\": \"f64\" = 4",
            "ir const null [] null \"VERSION\": \"f64\" = 3",
        ]
    );
    assert!(names.keys().all(|name| !name.contains("shared")));
}
