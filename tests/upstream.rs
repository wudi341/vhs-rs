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

#[cfg(unix)]
#[test]
#[ignore = "set VHS_REFERENCE_BIN to a v2.0.1 executable and install FFmpeg"]
fn compare_grid_text_logs_and_screenshot_size() {
    let reference = PathBuf::from(std::env::var_os("VHS_REFERENCE_BIN").unwrap())
        .canonicalize()
        .unwrap();
    let script = r#"Output capture.txt
Set Shell bash
Set FontFamily "DejaVu Sans Mono"
Set Rows 8
Set Columns 30
Set FontSize 20
Set Padding 10
Set TypingSpeed 35ms
Set CursorBlink false
Set WaitTimeout 3s
Env GREET "Hello"
Type "stty size" Enter Wait
Type "echo $GREET" Enter
Wait+Screen /Hello/
Sleep 150ms
Screenshot grid.png
Sleep 80ms
"#;
    let run = |exe: &Path| {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("grid.tape"), script).unwrap();
        let result = Command::new(exe)
            .current_dir(temp.path())
            .arg("grid")
            .env("NO_COLOR", "1")
            .env("VHS_PUBLISH", "false")
            .env_remove("PS1")
            .env_remove("PROMPT_COMMAND")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let text = fs::read_to_string(temp.path().join("capture.txt")).unwrap();
        let png = fs::read(temp.path().join("grid.png")).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        (result.stdout, result.stderr, text, png[16..24].to_vec())
    };
    let old = run(&reference);
    let new = run(Path::new(env!("CARGO_BIN_EXE_vhs")));
    assert_eq!(
        String::from_utf8_lossy(&old.0),
        String::from_utf8_lossy(&new.0)
    );
    assert_eq!(
        String::from_utf8_lossy(&old.1),
        String::from_utf8_lossy(&new.1)
    );
    assert_eq!(old.2, new.2);
    assert!(new.2.contains("\n8 30\n"));
    assert_eq!(old.3, new.3);
}
