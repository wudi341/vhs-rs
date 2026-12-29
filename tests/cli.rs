use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use tempfile::TempDir;

pub fn vhs(dir: &TempDir) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_vhs"));
    cmd.current_dir(dir)
        .env_remove("VHS_PUBLISH")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("PS1")
        .env_remove("PROMPT")
        .env_remove("PROMPT_COMMAND");
    cmd
}

fn stdin(dir: &TempDir, args: &[&str], tape: &str) -> Output {
    let mut child = vhs(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(tape.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn gif_size(path: &Path) -> (u16, u16) {
    let mut decoder = gif::DecodeOptions::new()
        .read_info(fs::File::open(path).unwrap())
        .unwrap();
    let mut frames = 0;
    while let Some(frame) = decoder.read_next_frame().unwrap() {
        assert!(frame.delay > 0);
        frames += 1;
    }
    assert!(frames > 0);
    (decoder.width(), decoder.height())
}

fn png_size(path: &Path) -> (u32, u32) {
    let decoder = png::Decoder::new(std::io::BufReader::new(fs::File::open(path).unwrap()));
    let mut reader = decoder.read_info().unwrap();
    let mut data = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut data).unwrap();
    (info.width, info.height)
}

#[test]
fn new_validate_manual_themes_completion() {
    let dir = tempfile::tempdir().unwrap();
    success(
        &vhs(&dir)
            .args(["new", "with spaces.tape"])
            .output()
            .unwrap(),
    );
    let demo = fs::read_to_string(dir.path().join("with spaces.tape")).unwrap();
    assert!(demo.contains("Output \"with spaces.gif\""));
    success(&vhs(&dir).args(["validate", "*.tape"]).output().unwrap());
    assert!(!dir.path().join("with spaces.gif").exists());
    let result = vhs(&dir).args(["validate", "bad.tape"]).output().unwrap();
    assert!(!result.status.success());
    for alias in ["manual", "man"] {
        let result = vhs(&dir).arg(alias).output().unwrap();
        success(&result);
        let manual = String::from_utf8(result.stdout).unwrap();
        assert!(manual.starts_with(".TH VHS 1"));
        assert!(manual.contains("WaitPattern"));
    }
    let themes = vhs(&dir).args(["themes", "--markdown"]).output().unwrap();
    success(&themes);
    let themes = String::from_utf8(themes.stderr).unwrap();
    assert!(themes.contains("* `Catppuccin Mocha`"));
    assert_eq!(themes.lines().filter(|s| s.starts_with('*')).count(), 348);
    for shell in ["bash", "fish", "zsh", "powershell"] {
        let result = vhs(&dir).args(["completion", shell]).output().unwrap();
        success(&result);
        assert!(result.stdout.len() > 100);
    }
}

#[test]
fn validation_reports_multiple_files_without_executing() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.tape"), "Type 'echo hi > marker' Enter").unwrap();
    fs::write(dir.path().join("b.tape"), "Sleep\nSet Oops 1").unwrap();
    fs::write(dir.path().join("c.tape"), "Wait /[/").unwrap();
    let result = vhs(&dir).args(["validate", "*.tape"]).output().unwrap();
    assert!(!result.status.success());
    let message = String::from_utf8(result.stderr).unwrap();
    for site in ["b.tape:1:", "b.tape:2:", "c.tape:1:"] {
        assert!(message.contains(site), "{message}");
    }
    assert!(!dir.path().join("marker").exists());
}

#[test]
fn errors_precede_shell_and_writes() {
    let dir = tempfile::tempdir().unwrap();
    for (input, reason) in [
        ("Set Width 500 Set Columns 10", "Width and Columns"),
        ("Set Rows 20 Set Height 150", "Height and Rows"),
        ("Set Width 120 Set Padding 60", "dimensions"),
        ("Set Width 65535 Set Height 65535", "megapixels"),
        ("Require command_that_does_not_exist_vhs", "not found"),
        ("Set Theme \"Cattppuccin Latte\"", "Catppuccin Latte"),
        ("Set Shell nosuchshell", "invalid shell"),
    ] {
        let tape = format!("Output untouched.gif\n{input}\nType 'echo bad > marker' Enter");
        let result = stdin(&dir, &["-q", "-"], &tape);
        assert!(!result.status.success(), "{input}");
        let stderr = String::from_utf8_lossy(&result.stderr);
        assert!(stderr.contains(reason), "{input}: {stderr}");
        assert!(!dir.path().join("marker").exists());
        assert!(!dir.path().join("untouched.gif").exists());
    }
    assert!(!stdin(&dir, &["-o", "x.txt"], "Sleep .1").status.success());
    assert!(
        !vhs(&dir)
            .args(["publish", "example.tape"])
            .status()
            .unwrap()
            .success()
    );
}

#[test]
fn native_stills_frames_and_video_override() {
    let dir = tempfile::tempdir().unwrap();
    let script = "Output a.gif Output frames/ Output snap.ascii
        Set Width 321 Set Height 179 Set Padding 12 Set Framerate 20
        Set CursorBlink false Set Margin 8 Set MarginFill \"#ff0044\"
        Set BorderRadius 12 Set WindowBar RingsRight
        Hide Sleep 20ms Screenshot hidden.png Show
        Sleep 180ms Screenshot visible.png Hide";
    let result = stdin(&dir, &["-q", "-"], script);
    success(&result);
    assert!(result.stdout.is_empty() && result.stderr.is_empty());
    assert_eq!(gif_size(&dir.path().join("a.gif")), (321, 179));
    for shot in ["hidden.png", "visible.png"] {
        assert_eq!(png_size(&dir.path().join(shot)), (321, 179));
    }
    let frames = dir.path().join("frames");
    let entries: Vec<_> = fs::read_dir(&frames)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(entries.len() >= 6 && entries.len().is_multiple_of(2));
    assert!(
        entries
            .iter()
            .all(|s| s.starts_with("frame-") && !s.contains("hidden"))
    );
    for layer in ["cursor", "text"] {
        assert_eq!(
            png_size(&frames.join(format!("frame-{layer}-00001.png"))),
            (281, 109)
        );
    }
    let script = "Output skipped.gif Output skipped/ Output kept.txt Set Width 420 Set Height 200 Sleep 80ms";
    let result = stdin(&dir, &["-q", "-o", "nested/override.gif"], script);
    success(&result);
    for name in ["skipped.gif", "skipped"] {
        assert!(!dir.path().join(name).exists());
    }
    assert!(dir.path().join("kept.txt").exists());
    assert_eq!(
        gif_size(&dir.path().join("nested/override.gif")),
        (420, 200)
    );
}

#[cfg(unix)]
#[test]
fn source_env_wait_and_text_snapshots() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("part.tape"),"Output skip.gif\nSet Shell bash\nSet Rows 8 Set Columns 30\nSet WaitPattern />$/ Set WaitTimeout 2s").unwrap();
    let input = r#"Output capture.txt Source part.tape
Set TypingSpeed 6ms
Env GREET "Hello"
Type "stty size" Enter Wait
Type "echo $GREET" Enter Wait+Screen /Hello/
Sleep 100ms"#;
    fs::write(dir.path().join("case.tape"), input).unwrap();
    let result = vhs(&dir).args(["case", "--quiet"]).output().unwrap();
    success(&result);
    assert!(!dir.path().join("skip.gif").exists());
    let text = fs::read_to_string(dir.path().join("capture.txt")).unwrap();
    let sep = "─".repeat(80) + "\n";
    let snapshots: Vec<_> = text.split_terminator(&sep).collect();
    assert_eq!(snapshots.len(), 8, "{text}");
    assert!(snapshots.iter().all(|s| s.lines().count() == 8));
    assert_eq!(
        snapshots[7],
        "> stty size\n8 30\n> echo $GREET\nHello\n>\n\n\n\n"
    );
}

#[cfg(unix)]
#[test]
fn editing_copy_paste_hide_show_and_wait_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let input = r#"Output text.test Set Shell bash Set TypingSpeed 10ms
Hide Type "echo HIDDEN" Enter Wait Ctrl+L Show
Copy "echo axc" Paste Left Backspace Type "b" Right Enter
Wait+Screen@2s /\nabc\n/
Sleep .05"#;
    success(&stdin(&dir, &["-q"], input));
    let text = fs::read_to_string(dir.path().join("text.test")).unwrap();
    assert!(!text.contains("HIDDEN"), "{text}");
    assert!(text.contains("\nabc\n"), "{text}");
    fs::write(dir.path().join("keep.gif"), "existing").unwrap();
    let result = stdin(
        &dir,
        &["-q"],
        "Output keep.gif Wait+Screen@30ms /no-such-message/",
    );
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("timeout waiting"));
    assert_eq!(fs::read(dir.path().join("keep.gif")).unwrap(), b"existing");
}

#[test]
fn ffmpeg_outputs_have_even_dimensions_and_correct_codecs() {
    if which::which("ffmpeg").is_err() || which::which("ffprobe").is_err() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    success(&stdin(
        &dir,
        &["-q", "-o", "test.mp4,test.webm"],
        "Set Width 321 Set Height 181 Set Padding 8 Set Framerate 20 Set PlaybackSpeed 2 Sleep 400ms",
    ));
    for (file, codec) in [("test.mp4", "h264"), ("test.webm", "vp9")] {
        let result = Command::new("ffprobe")
            .current_dir(dir.path())
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=codec_name,width,height:format=duration",
                "-of",
                "json",
                file,
            ])
            .output()
            .unwrap();
        success(&result);
        let data: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        let stream = &data["streams"][0];
        assert_eq!(stream["codec_name"], codec);
        assert_eq!(stream["width"], 322);
        assert_eq!(stream["height"], 182);
        let seconds: f64 = data["format"]["duration"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert!((0.18..=0.30).contains(&seconds), "{seconds}");
    }
}
