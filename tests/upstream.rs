//! Optional differential checks. These never execute an upstream tape.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn collect(path: &Path, files: &mut Vec<PathBuf>) {
    for file in fs::read_dir(path).unwrap() {
        let file = file.unwrap();
        if file.file_type().unwrap().is_dir() {
            collect(&file.path(), files);
        } else if file.path().extension().is_some_and(|ext| ext == "tape") {
            files.push(file.path());
        }
    }
}

#[test]
#[ignore = "set VHS_UPSTREAM_ROOT and VHS_REFERENCE_BIN to a checkout and reference executable"]
fn upstream_examples_and_themes() {
    let root = std::env::var_os("VHS_UPSTREAM_ROOT").unwrap();
    let root = Path::new(&root).canonicalize().unwrap();
    let reference = PathBuf::from(std::env::var_os("VHS_REFERENCE_BIN").unwrap())
        .canonicalize()
        .unwrap();
    let native = Path::new(env!("CARGO_BIN_EXE_vhs"));
    let mut files = Vec::new();
    collect(&root.join("examples"), &mut files);
    files.sort();
    assert!(!files.is_empty());
    let mut valid = 0;
    for file in &files {
        let validate = |exe: &Path| {
            Command::new(exe)
                .current_dir(&root)
                .arg("validate")
                .arg(file)
                .output()
                .unwrap()
        };
        let old = validate(&reference);
        let new = validate(native);
        assert_eq!(
            old.status.success(),
            new.status.success(),
            "{}\nreference: {}\nnative: {}",
            file.display(),
            String::from_utf8_lossy(&old.stderr),
            String::from_utf8_lossy(&new.stderr)
        );
        if new.status.success() {
            valid += 1;
        }
    }
    eprintln!(
        "{} examples, {valid} accepted, {} rejected",
        files.len(),
        files.len() - valid
    );
    let themes = |exe: &Path| {
        let output = Command::new(exe)
            .arg("themes")
            .env("NO_COLOR", "1")
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stderr)
            .unwrap()
            .lines()
            .map(String::from)
            .collect::<Vec<_>>()
    };
    assert_eq!(themes(&reference), themes(native));
}
