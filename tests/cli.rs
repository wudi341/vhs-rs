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
    stdin_bytes(dir, args, tape.as_bytes())
}

fn stdin_bytes(dir: &TempDir, args: &[&str], tape: &[u8]) -> Output {
    let mut child = vhs(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(tape).unwrap();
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

#[cfg(unix)]
#[test]
fn delayed_color_reply_is_consumed_before_returning_to_the_shell() {
    use portable_pty::{CommandBuilder, PtySize, native_pty_system};
    use std::{io::Read, thread, time::Duration};

    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("colors.tape"),
        "Output log.txt Set Shell bash Hide Type 'x' Show Sleep 500ms",
    )
    .unwrap();
    let mut cmd = CommandBuilder::new("bash");
    cmd.cwd(dir.path());
    cmd.args(["--noprofile", "--norc", "-c"]);
    cmd.arg(r#""$VHS" colors.tape && IFS= read -r -n 3 -t 3 keys && printf '<%s>' "$keys""#);
    cmd.env("VHS", env!("CARGO_BIN_EXE_vhs"));
    cmd.env_remove("BASH_ENV");
    cmd.env("HOME", dir.path());
    cmd.env("TERM", "xterm-256color");
    cmd.env("VHS_PUBLISH", "false");
    cmd.env_remove("NO_COLOR");
    cmd.env_remove("CLICOLOR");
    let pair = native_pty_system().openpty(PtySize::default()).unwrap();
    let mut reader = pair.master.try_clone_reader().unwrap();
    let mut writer = pair.master.take_writer().unwrap();
    let mut child = pair.slave.spawn_command(cmd).unwrap();
    drop(pair.slave);

    let query = b"\x1b]11;?\x1b\\\x1b[6n";
    let mut output = vec![0; query.len()];
    reader.read_exact(&mut output).unwrap();
    assert_eq!(output, query);
    // A busy outer recorder can return the two replies in multiple reads.
    writer.write_all(b"\x1b]11;rgb:ffff/").unwrap();
    thread::sleep(Duration::from_millis(250));
    writer.write_all(b"ffff/ffff\x07").unwrap();
    thread::sleep(Duration::from_millis(200));
    // A user can already be typing at the end of the cursor report.
    writer.write_all(b"\x1b[2;1Rxyz").unwrap();
    reader.read_to_end(&mut output).unwrap();
    assert!(child.wait().unwrap().success());
    let log = String::from_utf8_lossy(&output);
    assert!(log.contains("\x1b[38;5;242mHide"), "{log:?}");
    assert!(!log.contains("ffff") && !log.contains("[2;1R"), "{log:?}");
    assert!(log.ends_with("<xyz>"), "{log:?}");
}

#[test]
fn new_produces_one_valid_output_for_names_with_tape_delimiters() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "brace{one",
        "full\u{3000}space",
        "a@b+c#d",
        "a'b`",
        "123",
        "_run",
        "演示",
    ] {
        success(&vhs(&dir).args(["new", name]).output().unwrap());
        let path = format!("{name}.tape");
        let text = fs::read_to_string(dir.path().join(&path)).unwrap();
        assert_eq!(
            text.lines()
                .filter(|line| line.starts_with("Output "))
                .collect::<Vec<_>>(),
            [format!("Output \"{name}.gif\"")],
        );
        success(&vhs(&dir).args(["validate", &path]).output().unwrap());
    }
}

#[test]
fn new_rejects_invalid_names_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let existing = dir.path().join(".tape");
    fs::write(&existing, "keep").unwrap();
    for name in [".tape", "first\nsecond", "ending\r", "missing/child"] {
        let result = vhs(&dir).args(["new", name]).output().unwrap();
        assert!(!result.status.success(), "{name:?}");
    }
    assert_eq!(fs::read_to_string(existing).unwrap(), "keep");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[cfg(unix)]
#[test]
fn new_replaces_a_symlink_without_truncating_its_target() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("original.tape");
    let link = dir.path().join("other.tape");
    fs::write(&original, "keep").unwrap();
    std::os::unix::fs::symlink(&original, &link).unwrap();
    success(&vhs(&dir).args(["new", "other"]).output().unwrap());
    assert_eq!(fs::read_to_string(original).unwrap(), "keep");
    assert!(!link.is_symlink());
    assert!(
        fs::read_to_string(link)
            .unwrap()
            .contains("Output other.gif")
    );
}

#[test]
fn closed_progress_pipe_returns_an_error_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("pipe.tape"), "Output demo.gif Sleep 1s").unwrap();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let result = vhs(&dir).arg("pipe.tape").stdout(writer).output().unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(!String::from_utf8_lossy(&result.stderr).contains("panicked"));
    assert!(!dir.path().join("demo.gif").exists());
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
        assert!(manual.contains(concat!("VHS-RS ", env!("CARGO_PKG_VERSION"))));
        assert!(manual.contains("WaitPattern"));
        assert!(manual.contains(r"\eQ and \eE"));
        assert!(manual.contains(".SH AUTHORS"));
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
fn validation_accepts_empty_tapes_without_making_them_executable() {
    let dir = tempfile::tempdir().unwrap();
    for text in ["", "  \n# comment only\n"] {
        fs::write(dir.path().join("empty.tape"), text).unwrap();
        success(&vhs(&dir).args(["validate", "empty.tape"]).output().unwrap());
        let result = vhs(&dir).arg("empty.tape").output().unwrap();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("no input"));
    }
}

#[test]
fn invalid_utf8_never_executes_a_valid_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("existing.txt");
    fs::write(&dest, "preserve").unwrap();
    let bytes = b"Output existing.txt\nSleep 200ms\n# truncated character \xe2\x82";
    fs::write(dir.path().join("bad.tape"), bytes).unwrap();
    fs::write(
        dir.path().join("parent.tape"),
        "Output existing.txt\nSleep 200ms\nSource bad.tape",
    )
    .unwrap();
    for result in [
        stdin_bytes(&dir, &["-"], bytes),
        vhs(&dir).arg("bad").output().unwrap(),
        vhs(&dir).arg("parent").output().unwrap(),
        vhs(&dir).args(["validate", "*.tape"]).output().unwrap(),
    ] {
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        assert!(String::from_utf8_lossy(&result.stderr).contains("UTF-8"));
    }
    assert_eq!(fs::read_to_string(dest).unwrap(), "preserve");
}

#[test]
fn dotfile_outputs_use_their_full_basename_as_the_extension() {
    let dir = tempfile::tempdir().unwrap();
    let tape = r#"Output .txt Output sub/.gif Set Width "360" Set Height '180' Sleep 250ms"#;
    success(&stdin(&dir, &["-q"], tape));
    assert_eq!(gif_size(&dir.path().join("sub/.gif")), (360, 180));
    assert!(dir.path().join(".txt").metadata().unwrap().len() > 0);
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
            .output()
            .unwrap()
            .status
            .success()
    );
}

#[test]
fn unavailable_known_shell_records_empty_unless_required() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("empty-path");
    fs::create_dir(&path).unwrap();
    let tape = "Output blank.gif Output blank.txt Set Width 320 Set Height 120 Set Padding 4
        Set Shell fish Set TypingSpeed 0ms Type 'echo HELLO' Enter Sleep 120ms";
    fs::write(dir.path().join("blank.tape"), tape).unwrap();
    let run = |name: &str| vhs(&dir).env("PATH", &path).arg(name).output().unwrap();
    let output = run("blank");
    success(&output);
    assert!(String::from_utf8_lossy(&output.stderr).contains("recording an empty terminal"));
    assert_eq!(gif_size(&dir.path().join("blank.gif")), (320, 120));
    let trace = fs::read_to_string(dir.path().join("blank.txt")).unwrap();
    assert!(trace.contains('─') && trace.chars().all(|ch| matches!(ch, '\n' | '─')));
    fs::write(
        dir.path().join("required.tape"),
        format!("Require fish {tape}"),
    )
    .unwrap();
    let output = run("required");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not found"));
}

#[cfg(windows)]
#[test]
fn cmd_conpty_receives_input_and_produces_visible_output() {
    let dir = tempfile::tempdir().unwrap();
    let tape = r#"Output shell.gif Output shell.txt
        Require cmd.exe
        Set Shell cmd Set Width 900 Set Height 400 Set Padding 10
        Set FontSize 18 Set TypingSpeed 40ms Set CursorBlink false
        Env VHS_CHECK "CONPTY-READY"
        Type "echo %VHS_CHECK%" Enter
        Wait+Screen@8s /(?m)^CONPTY-READY$/
        Sleep 200ms"#;
    success(&stdin(&dir, &["-q"], tape));
    let text = fs::read_to_string(dir.path().join("shell.txt")).unwrap();
    assert!(text.lines().any(|s| s == "CONPTY-READY"));
    assert_eq!(gif_size(&dir.path().join("shell.gif")), (900, 400));
}

#[test]
fn a_tape_without_a_visible_sample_reports_no_frames() {
    let dir = tempfile::tempdir().unwrap();
    let video = dir.path().join("existing.gif");
    fs::write(&video, b"original").unwrap();
    for tape in [
        "Output existing.gif",
        "Output existing.gif Set Framerate 1 Sleep 10ms",
        "Output trace.txt Set Framerate 1 Sleep 10ms",
        "Hide Sleep 100ms",
    ] {
        let output = stdin(&dir, &["-q"], tape);
        assert!(!output.status.success(), "{tape}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("no frames"), "{tape}: {error}");
        assert_eq!(fs::read(&video).unwrap(), b"original");
    }
    let text = fs::read_to_string(dir.path().join("trace.txt")).unwrap();
    assert!(text.ends_with(&format!("{}\n", "─".repeat(80))));
}

#[test]
fn zero_delay_input_does_not_create_frames_by_sleeping_after_each_command() {
    let dir = tempfile::tempdir().unwrap();
    // Each of the three command forms used to add 3 ms. An empty PTY keeps
    // shell scheduling and echo speed out of this timing regression.
    let mut tape =
        String::from("Output trace.txt Set Shell fish Set Framerate 1 Set TypingSpeed 0ms\n");
    tape.push_str(&"Type x Left Ctrl+L\n".repeat(160));
    fs::write(dir.path().join("burst.tape"), tape).unwrap();
    let result = vhs(&dir)
        .env("PATH", dir.path())
        .args(["-q", "burst.tape"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let message = String::from_utf8_lossy(&result.stderr);
    assert!(message.contains("no frames"), "{message}");
    let text = fs::read_to_string(dir.path().join("trace.txt")).unwrap();
    assert_eq!(text.matches(&"─".repeat(80)).count(), 480);
}

#[test]
fn hiding_skips_ticks_without_restarting_the_recording_clock() {
    let dir = tempfile::tempdir().unwrap();
    // At 2 Hz the first sample is at 500 ms. 600..800 ms is hidden.
    // The second sample must still arrive at 1000 ms, not 1300 ms.
    let script = "Output frames/ Output replay.gif Set Framerate 2 Set Width 320
        Set Height 120 Set Padding 5 Sleep 600ms Hide Sleep 200ms Show Sleep 350ms Hide";
    success(&stdin(&dir, &["-q"], script));
    let count = fs::read_dir(dir.path().join("frames")).unwrap().count();
    assert_eq!(count, 4, "two samples with a text and a cursor layer");
    let mut gif = gif::DecodeOptions::new()
        .read_info(fs::File::open(dir.path().join("replay.gif")).unwrap())
        .unwrap();
    let mut delays = Vec::new();
    while let Some(frame) = gif.read_next_frame().unwrap() {
        delays.push(frame.delay);
    }
    assert_eq!(delays, vec![4; 13]);
}

#[test]
fn loop_offset_preserves_original_frame_numbers_across_both_layers() {
    let dir = tempfile::tempdir().unwrap();
    success(&stdin(
        &dir,
        &["-q"],
        "Output frames/ Set Framerate 20 Set LoopOffset 30% Set Width 320 Set Height 120
         Set Padding 5 Set CursorBlink false
         Type@1ms a Sleep 60ms Screenshot early.png
         Type@1ms bc Sleep 420ms Screenshot late.png",
    ));
    // Loop rotation can move the original screenshot frame outside the
    // exported range. Both screenshots must still exist at their own times.
    let early = dir.path().join("early.png");
    let late = dir.path().join("late.png");
    assert_eq!(png_size(&early), (320, 120));
    assert_eq!(png_size(&late), (320, 120));
    assert_ne!(fs::read(early).unwrap(), fs::read(late).unwrap());
    let frames = dir.path().join("frames");
    let files = fs::read_dir(&frames).unwrap().count();
    assert!(files >= 8 && files.is_multiple_of(2));
    let ticks = files / 2;
    let start = 1 + (3 * ticks).div_ceil(10);
    for n in start..start + ticks {
        for layer in ["text", "cursor"] {
            assert_eq!(
                png_size(&frames.join(format!("frame-{layer}-{n:05}.png"))),
                (310, 110)
            );
        }
    }
}

#[cfg(unix)]
fn frame_files(dir: &Path, prefix: &str) -> Vec<std::path::PathBuf> {
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.file_name().to_string_lossy().starts_with(prefix))
        .map(|e| e.path())
        .collect();
    files.sort();
    files
}

#[cfg(unix)]
#[test]
fn spinner_repaint_updates_the_snapshot_even_when_the_cursor_stays_put() {
    if ["stty", "bash"].iter().any(|p| which::which(p).is_err()) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("spinners.sh"),
        include_str!("fixtures/spinners.sh"),
    )
    .unwrap();
    success(&stdin(
        &dir,
        &["-q"],
        include_str!("fixtures/spinners.tape"),
    ));
    let text = fs::read_to_string(dir.path().join("trace.txt")).unwrap();
    let phases: Vec<_> = text
        .lines()
        .filter_map(|s| s.trim().strip_suffix(" Spinning..."))
        .collect();
    // Both Show and Screenshot save the visible screen. The final redraw
    // returns to the initial phase without changing the cursor position.
    assert_eq!(phases, ["∙●∙", "∙●∙", "∙∙●", "∙∙●", "∙●∙", "∙●∙"]);
    let image = |file| fs::read(dir.path().join(file)).unwrap();
    let first = image("first.png");
    assert!(first != image("next.png"));
    assert!(first == image("again.png"));

    // The clock can sample a phase more than once on a busy machine.
    let mut layers: Vec<_> = frame_files(&dir.path().join("layers"), "frame-text-")
        .iter()
        .map(|path| fs::read(path).unwrap())
        .collect();
    layers.dedup();
    assert_eq!(layers.len(), 3);
    assert!(layers[0] == layers[2]);
}

#[cfg(unix)]
#[test]
fn a_delayed_screenshot_uses_the_cursor_of_the_recorded_frame() {
    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;
    use std::io::{BufRead, BufReader};
    use std::time::Duration;

    // The screenshot includes padding, but exported cursor frames do not.
    // Compare both in canvas coordinates, even if their row strides differ.
    let cursor = |path: &Path, inset: usize| {
        let file = BufReader::new(fs::File::open(path).unwrap());
        let mut image = png::Decoder::new(file).read_info().unwrap();
        let mut data = vec![0; image.output_buffer_size().unwrap()];
        let info = image.next_frame(&mut data).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba);
        let width = info.width as usize;
        assert_eq!(
            (width + 2 * inset, info.height as usize + 2 * inset),
            (500, 260)
        );
        data.as_chunks::<4>()
            .0
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                (*p == [255, 0, 255, 255]).then_some((i % width + inset, i / width + inset))
            })
            .collect::<Vec<_>>()
    };

    // Always exercise the nonempty comparison, even when the pause hides
    // the blinking cursor on this machine.
    for blink in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let script = format!(
            r##"Output frames/
Set Shell bash Set Width 500 Set Height 260 Set Padding 12 Set FontSize 16
Set Theme {{"background":"#171717","foreground":"#ededed","cursor":"#ff00ff"}}
Set Framerate 4 Set CursorBlink {blink}
Type@1ms "x" Sleep 340ms Screenshot shot.png Hide"##
        );
        fs::write(dir.path().join("shot.tape"), script).unwrap();
        let mut child = vhs(&dir)
            .arg("shot.tape")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // The requested tick at 500 ms normally has a visible cursor. A pause
        // can push it past 600 ms. Only require that the two actual images agree.
        let mut log = BufReader::new(child.stdout.as_mut().unwrap()).lines();
        assert!(log.any(|line| line.unwrap().starts_with("Screenshot ")));
        std::thread::sleep(Duration::from_millis(45));
        let pid = Pid::from_raw(child.id() as i32);
        kill(pid, Signal::SIGSTOP).unwrap();
        std::thread::sleep(Duration::from_millis(375));
        kill(pid, Signal::SIGCONT).unwrap();
        success(&child.wait_with_output().unwrap());
        let paths = frame_files(&dir.path().join("frames"), "frame-cursor-");
        let recorded = cursor(paths.last().unwrap(), 12);
        if !blink {
            assert!(!recorded.is_empty(), "steady cursor must be visible");
        }
        assert_eq!(
            cursor(&dir.path().join("shot.png"), 0),
            recorded,
            "blink={blink}"
        );
    }
}

#[cfg(unix)]
#[test]
fn fractional_playback_selects_the_right_cursor_at_each_gif_timestamp() {
    let dir = tempfile::tempdir().unwrap();
    let script = r##"Output frames/ Output motion.gif
Set Shell bash Set Width 320 Set Height 90 Set Padding 0 Set FontSize 14
Set Theme {"background":"#121212","cursorColor":"#ff00ff"}
Set CursorBlink false Set Framerate 10 Set PlaybackSpeed 1.5 Set LoopOffset 20%
Type@150ms "        " Sleep 400ms"##;
    success(&stdin(&dir, &["-q"], script));

    // Use the recording's own cursor layer as ground truth. Independent
    // runs can receive a PTY echo either side of a sampling boundary.
    let paths = frame_files(&dir.path().join("frames"), "frame-cursor-");
    let samples: Vec<_> = paths
        .iter()
        .map(|path| {
            let file = std::io::BufReader::new(fs::File::open(path).unwrap());
            let mut png = png::Decoder::new(file).read_info().unwrap();
            let mut pixels = vec![0; png.output_buffer_size().unwrap()];
            let info = png.next_frame(&mut pixels).unwrap();
            assert_eq!((info.width, info.height), (320, 90));
            pixels
                .as_chunks::<4>()
                .0
                .iter()
                .map(|p| p[3] != 0)
                .collect::<Vec<_>>()
        })
        .collect();
    assert!(samples.windows(2).any(|w| w[0] != w[1]));

    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut gif = options
        .read_info(fs::File::open(dir.path().join("motion.gif")).unwrap())
        .unwrap();
    let mut cursors = vec![false; 320 * 90];
    let mut j = 0;
    while let Some(frame) = gif.read_next_frame().unwrap() {
        assert_eq!(frame.delay, 4);
        // Recompose partial GIF updates, including transparent holds.
        let width = usize::from(frame.width);
        for (i, rgba) in frame.buffer.as_chunks::<4>().0.iter().enumerate() {
            if rgba[3] != 0 {
                let x = usize::from(frame.left) + i % width;
                let y = usize::from(frame.top) + i / width;
                cursors[y * 320 + x] = rgba[..3] == [255, 0, 255];
            }
        }
        // At 10 Hz and 1.5x, three source samples map to five 40 ms
        // timestamps. VHS displays the first of a pair of duplicate PTS
        // at the boundary, then the second until the next timestamp.
        let source = 3 * (j / 5) + [0, 1, 1, 2, 2][j % 5];
        assert!(
            cursors == samples[source],
            "GIF frame {j}, PNG sample {source}"
        );
        j += 1;
    }
    let last_pts = (samples.len() - 1) * 2 / 3;
    assert_eq!(j, 1 + last_pts * 25 / 10);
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
    let result = stdin(&dir, &["-q", "-o", "first.gif,nested/override.gif"], script);
    success(&result);
    for name in ["skipped.gif", "skipped", "first.gif"] {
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
fn modified_words_and_cursor_modes_send_the_reference_pty_bytes() {
    if ["stty", "dd", "bash"]
        .iter()
        .any(|p| which::which(p).is_err())
    {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    // The PTY echoes neither the probe nor the user's keys in raw mode.
    // This checks bytes at the program, independently of font rendering.
    let expected = b"\x1ba\x1bb\x1bcYHSFOO\x1bz\x1bx\x1bOA\x1b[1;5D\x1b[Z\x1ba\x01\x02\x1b\x1a!+";
    let script = format!(
        r#"Output trace.txt Set Shell bash Set TypingSpeed 8ms
Type@0ms "stty raw -echo min 0 time 30; printf '\033[>9u\033[?1h\r\nREADY\r\n'; dd bs=1 count={} of=keys.bin 2>/dev/null; stty sane; echo DONE" Enter
Wait+Screen@5s /(?m)^READY$/
Alt+abc Shift+yhs Shift+"foo" Alt+"zx" Up Ctrl+Left Shift+Tab Alt+a Ctrl+A
Ctrl+A+B Ctrl+Alt+Y+Z Ctrl+Alt Ctrl+"2" Ctrl+"?" Shift+"1" Shift+"="
Wait+Screen@5s /(?m)^DONE$/
"#,
        expected.len()
    );
    success(&stdin(&dir, &["-q"], &script));
    assert_eq!(fs::read(dir.path().join("keys.bin")).unwrap(), expected);
}

#[cfg(unix)]
#[test]
fn recording_a_transcript_does_not_change_shell_completion_candidates() {
    let dir = tempfile::tempdir().unwrap();
    // Match .tmp* without typing the literal prefix. A snapshot can arrive
    // after "p" and before "*", even if both have already been sent.
    let tape = r#"Output capture.txt Set Shell bash Set TypingSpeed 5ms
        Type 'printf "candidate=%s\n" .tm[p]*' Enter
        Wait+Screen@3s /(?m)^candidate=\.tm\[p\]\*$/
        Type "echo ." Tab@80ms 2 Sleep 80ms"#;
    success(&stdin(&dir, &["-q"], tape));
    let text = fs::read_to_string(dir.path().join("capture.txt")).unwrap();
    assert!(text.contains("\ncandidate=.tm[p]*\n"));
    assert!(!text.contains(".tmp"), "{text}");
}

#[cfg(unix)]
#[test]
fn redirected_progress_is_plain_unless_forced_and_quiet_stays_silent() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("progress.tape"),
        "Output log.txt Set Shell bash Hide Type hello Show Sleep 110ms",
    )
    .unwrap();
    for (force, disabled, quiet) in [
        ("", "", false),
        ("1", "", false),
        ("1", "1", false),
        ("1", "", true),
    ] {
        let mut command = vhs(&dir);
        if quiet {
            command.arg("-q");
        }
        let output = command
            .env("VHS_PUBLISH", "false")
            .env("CLICOLOR_FORCE", force)
            .env("NO_COLOR", disabled)
            .arg("progress.tape")
            .output()
            .unwrap();
        success(&output);
        if quiet {
            assert!(output.stdout.is_empty() && output.stderr.is_empty());
        } else if force == "1" && disabled.is_empty() {
            assert_eq!(output.stderr, b"\x1b[90mFile: progress.tape\x1b[0m\n");
            assert!(
                output
                    .stdout
                    .starts_with(b"\x1b[94mOutput\x1b[0m .txt \x1b[92mlog.txt\x1b[0m\n")
            );
            assert!(String::from_utf8_lossy(&output.stdout).contains("\x1b[90mType hello\x1b[0m"));
        } else {
            assert_eq!(output.stderr, b"File: progress.tape\n");
            assert!(!output.stdout.contains(&0x1b));
        }
        assert!(
            !fs::read(dir.path().join("log.txt"))
                .unwrap()
                .contains(&0x1b)
        );
    }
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
fn bash_sees_startup_size_then_tape_size_and_stops_echoing_after_exit() {
    if which::which("stty").is_err() || which::which("bash").is_err() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let tape = r#"Output trace.txt
Set Shell bash Set Columns 56 Set Rows 9 Set TypingSpeed 8ms
Env PROMPT_COMMAND "test -f startup || stty size > startup"
Env PS1 "custom$ " Env TERM dumb Env COLORTERM "256color"
Type "stty size" Enter Wait+Screen@3s /(?m)^9 56$/
Type "echo $COLORTERM $TERM" Enter
Wait+Screen@3s /(?m)^256color xterm-256color$/
Type "exit" Enter Sleep 250ms Type "typed after exit" Sleep 80ms
"#;
    success(&stdin(&dir, &["-q"], tape));
    assert_eq!(
        fs::read_to_string(dir.path().join("startup"))
            .unwrap()
            .trim(),
        "24 80"
    );
    let text = fs::read_to_string(dir.path().join("trace.txt")).unwrap();
    assert!(text.contains("custom$ stty size\n9 56\n"));
    assert!(!text.contains("typed after exit"));
}

#[cfg(unix)]
#[test]
fn shell_queries_before_and_after_setup_use_their_own_palette() {
    if ["stty", "bash"].iter().any(|p| which::which(p).is_err()) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    // Fish makes an OSC 11 query before emitting its first prompt. Use a
    // Bash prompt hook to reproduce the exchange without requiring Fish.
    let probe = r#"set -eu
stty raw -echo
printf '\033]11;?\033\\\033[14t\033[18t\033[5n'
IFS= read -rt 3 -d n reply
printf '%s' "$reply" > "$1"
stty sane
"#;
    fs::write(dir.path().join("probe.sh"), probe).unwrap();
    let tape = r##"Output log.txt Set Shell bash Set Columns 42 Set Rows 12
Set Theme {"background":"#123456"}
Env PROMPT_COMMAND "if test ! -f before; then bash probe.sh before; fi"
Type@6ms "bash probe.sh after && echo DONE" Enter
Wait+Screen@5s /(?m)^DONE$/
Sleep 80ms"##;
    success(&stdin(&dir, &["-q"], tape));
    let before = fs::read_to_string(dir.path().join("before")).unwrap();
    let after = fs::read_to_string(dir.path().join("after")).unwrap();
    assert_eq!(before, "\x1b]11;rgb:0000/0000/0000\x07\x1b[8;24;80t\x1b[0");
    assert!(
        after.starts_with("\x1b]11;rgb:1212/3434/5656\x07\x1b[4;"),
        "{after:?}"
    );
    assert!(after.ends_with("t\x1b[8;12;42t\x1b[0"), "{after:?}");
}

#[cfg(unix)]
#[test]
fn child_gets_grid_dimensions_without_a_synthetic_pty_pixel_size() {
    if ["python3", "bash"].iter().any(|p| which::which(p).is_err()) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("size.py"),
        r#"import fcntl, struct, termios
size = fcntl.ioctl(0, termios.TIOCGWINSZ, bytes(8))
print("WINSIZE", *struct.unpack("HHHH", size))"#,
    )
    .unwrap();
    let script = r#"Output trace.txt Set Shell bash Set Columns 54 Set Rows 8
        Type@0ms "python3 -I size.py" Enter Wait+Screen@3s /(?m)^WINSIZE / Sleep 80ms"#;
    success(&stdin(&dir, &["-q"], script));
    let text = fs::read_to_string(dir.path().join("trace.txt")).unwrap();
    assert!(text.contains("\nWINSIZE 8 54 0 0\n"), "{text}");
}

#[cfg(unix)]
#[test]
fn wait_after_exit_respects_timeout_and_keeps_only_completed_snapshots() {
    if which::which("bash").is_err() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let script = r#"Output trace.txt Output demo.gif Set Shell bash Set TypingSpeed 0ms
        Hide Type "exec echo FINISHED" Enter Wait+Screen@3s /(?m)^FINISHED$/
        Show Sleep 100ms Wait+Line@450ms /impossible/ Type "unreachable""#;
    let start = std::time::Instant::now();
    let output = stdin(&dir, &["-q"], script);
    assert!(!output.status.success());
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains("timeout waiting for Line"), "{message}");
    assert!(start.elapsed() >= std::time::Duration::from_millis(550));
    let text = fs::read_to_string(dir.path().join("trace.txt")).unwrap();
    assert_eq!(text.matches(&"─".repeat(80)).count(), 2);
    assert!(text.contains("\nFINISHED\n") && !text.contains("unreachable"));
    assert!(!dir.path().join("demo.gif").exists());
}

#[cfg(unix)]
#[test]
fn editing_copy_paste_hide_show_and_wait_timeout() {
    let dir = tempfile::tempdir().unwrap();
    let input = r#"Output text.test Set Shell bash Set TypingSpeed 10ms
Hide Type "echo HIDDEN" Enter Wait Ctrl+L
Wait+Screen@2s /\A>\n*\z/ Show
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
        &["-q"],
        "Output test.gif Output test.mp4 Output test.webm Output layers/
         Set Width 321 Set Height 181 Set Padding 8 Set Framerate 20 Set PlaybackSpeed 2 Sleep 500ms",
    ));
    // The scheduler can skip ticks under load. Each actual tick produces a
    // text and cursor PNG. Derive the final timestamp from this capture.
    let layers = fs::read_dir(dir.path().join("layers")).unwrap().count();
    assert!(layers > 0 && layers.is_multiple_of(2));
    let last_pts = (layers / 2 - 1) / 2;
    let mut gif = gif::DecodeOptions::new()
        .read_info(fs::File::open(dir.path().join("test.gif")).unwrap())
        .unwrap();
    let mut frames = 0;
    while let Some(frame) = gif.read_next_frame().unwrap() {
        assert_eq!(frame.delay, 4);
        frames += 1;
    }
    assert_eq!(frames, 1 + last_pts * 25 / 20);
    for (file, codec) in [("test.mp4", "h264"), ("test.webm", "vp9")] {
        let result = Command::new("ffprobe")
            .current_dir(dir.path())
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-count_frames",
                "-show_entries",
                "stream=codec_name,width,height,nb_read_frames,r_frame_rate:format=duration",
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
        assert_eq!(stream["r_frame_rate"], "25/1");
        assert_eq!(stream["nb_read_frames"], frames.to_string());
        let seconds: f64 = data["format"]["duration"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert!((seconds - frames as f64 / 25.).abs() < 0.001, "{seconds}");
    }
}

#[cfg(target_os = "linux")]
fn interrupt_after_start(mut child: std::process::Child, dir: &TempDir) {
    use nix::{
        sys::signal::{Signal, kill},
        unistd::Pid,
    };
    use std::{
        thread,
        time::{Duration, Instant},
    };
    let start = Instant::now();
    let pid = loop {
        if let Ok(text) = fs::read_to_string(dir.path().join("job.pid"))
            && !text.trim().is_empty()
        {
            break text;
        }
        if start.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("recorded command did not start");
        }
        thread::sleep(Duration::from_millis(10));
    };
    let interrupted = Instant::now();
    kill(Pid::from_raw(child.id() as i32), Signal::SIGTERM).unwrap();
    while child.try_wait().unwrap().is_none() {
        if interrupted.elapsed() > Duration::from_secs(3) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("cancellation timed out");
        }
        thread::sleep(Duration::from_millis(10));
    }
    let result = child.wait_with_output().unwrap();
    assert!(!result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("cancelled"), "{stderr}");
    assert!(!Path::new("/proc").join(pid.trim()).exists());
}

#[cfg(target_os = "linux")]
#[test]
fn interrupt_reaps_jobs_and_preserves_existing_files() {
    for command in [
        "sh -c 'echo $$ > job.pid; exec sleep 30'",
        "sh -c 'trap \"\" HUP; echo $$ > job.pid; exec sleep 30'",
        "sleep 30 & echo $! > job.pid; wait",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("record.gif");
        fs::write(&target, b"previous").unwrap();
        let mut child = vhs(&dir)
            .arg("-q")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(
            child.stdin.take().unwrap(),
            "Output record.gif\nSet TypingSpeed 0ms\nType `{command}`\nEnter\nSleep 35s"
        )
        .unwrap();
        interrupt_after_start(child, &dir);
        assert_eq!(fs::read(&target).unwrap(), b"previous");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn interrupt_reaps_a_job_while_its_input_is_full() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("record.gif");
    fs::write(&target, b"previous").unwrap();
    // Publish the PID only after the recorder has had time to fill the PTY.
    let tape = format!(
        r#"Output record.gif Set TypingSpeed 0ms
        Type "stty raw -echo; sh -c 'echo READY; sleep 0.8; echo $$ > job.pid; exec sleep 10'"
        Enter Wait+Screen@5s /(?m)^READY$/
        Type "{}" Sleep 10s"#,
        "x".repeat(64 * 1024)
    );
    fs::write(dir.path().join("blocked.tape"), tape).unwrap();
    let child = vhs(&dir)
        .args(["-q", "blocked"])
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    interrupt_after_start(child, &dir);
    assert_eq!(fs::read(&target).unwrap(), b"previous");
}

#[cfg(unix)]
#[test]
fn backpressure_keeps_the_entire_input_in_order_and_observes_timeouts() {
    if which::which("python3").is_err() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("reader.py"),
        r#"import sys, signal, time, tty
signal.alarm(12)
tty.setraw(0)
print('READY', end='\r\n', flush=True)
time.sleep(float(sys.argv[1]))
expected = b'0123456789abcdef' * 4096
assert sys.stdin.buffer.read(len(expected)) == expected
print('RECEIVED', end='\r\n', flush=True)"#,
    )
    .unwrap();
    let run = |pause, timeout| {
        let tape = format!(
            r#"Output trace.txt Set Shell bash Set TypingSpeed 0ms
            Type "exec python3 -I reader.py {pause}" Enter Wait+Screen@5s /(?m)^READY$/
            Type "{}" Wait+Screen@{timeout} /(?m)^RECEIVED$/"#,
            "0123456789abcdef".repeat(4096)
        );
        stdin(&dir, &["-q"], &tape)
    };
    success(&run(0.5, "8s"));
    let output = run(8., "200ms");
    assert!(!output.status.success());
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(message.contains("timeout waiting for Screen"), "{message}");
}

#[cfg(target_os = "linux")]
#[test]
fn interrupt_reaps_ffmpeg_during_write_finish_and_margin_decode() {
    use std::os::unix::fs::PermissionsExt;
    for (name, action, drain) in [
        ("video.mp4", "Output video.mp4", ""),
        ("video.mp4", "Output video.mp4", "cat >/dev/null"),
        (
            "test.gif",
            "Output test.gif Set Margin 4 Set MarginFill pad.jpg",
            "",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join(name);
        fs::write(&target, b"previous").unwrap();
        fs::write(dir.path().join("pad.jpg"), "test input").unwrap();
        let encoder = dir.path().join("ffmpeg");
        fs::write(
            &encoder,
            format!("#!/bin/sh\n{drain}\necho $$ > job.pid\nexec sleep 10\n"),
        )
        .unwrap();
        fs::set_permissions(&encoder, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(
            dir.path().join("clip.tape"),
            format!("{action} Set Shell bash Set Width 640 Set Height 400 Sleep 200ms"),
        )
        .unwrap();
        let path =
            std::env::join_paths([dir.path(), Path::new("/usr/bin"), Path::new("/bin")]).unwrap();
        let child = vhs(&dir)
            .env("PATH", path)
            .args(["-q", "clip"])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        interrupt_after_start(child, &dir);
        assert_eq!(fs::read(&target).unwrap(), b"previous");
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            5,
            "staged file left behind"
        );
    }
}

#[cfg(unix)]
#[test]
#[ignore = "optional interactive shell matrix, testing the shells found on PATH"]
fn installed_shells_can_execute_and_wait_for_output() {
    for shell in [
        "bash", "zsh", "fish", "nu", "pwsh", "xonsh", "osh", "sh", "dash", "ksh",
    ] {
        if which::which(shell).is_err() {
            continue;
        }
        let dir = tempfile::tempdir().unwrap();
        let script = format!(
            r#"Output test.txt
Set Shell {shell}
Set Rows 12 Set Columns 60
Set TypingSpeed 35ms
Set WaitTimeout 4s
Type "echo READY123"
Enter
Wait+Screen /(?m)^READY123$/
Wait+Line />$/
"#
        );
        fs::write(dir.path().join("shell.tape"), script).unwrap();
        let output = vhs(&dir)
            .env("HOME", dir.path())
            .env("XDG_CONFIG_HOME", dir.path().join(".config"))
            .env("XDG_CACHE_HOME", dir.path().join(".cache"))
            .env("XDG_DATA_HOME", dir.path().join(".local/share"))
            .env("POWERSHELL_TELEMETRY_OPTOUT", "1")
            .env("POWERSHELL_UPDATECHECK", "Off")
            .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
            .args(["-q", "shell.tape"])
            .output()
            .unwrap();
        eprintln!("testing {shell}");
        success(&output);
        let text = fs::read_to_string(dir.path().join("test.txt")).unwrap();
        let sep = "─".repeat(80) + "\n";
        let last = text.split_terminator(&sep).last().unwrap().trim();
        // Modern Nushell appends its own prompt indicator to the prompt
        // command supplied by VHS. Verify both the input and return prompt.
        let prompt = if shell == "nu" && last.ends_with("> >") {
            "> >"
        } else {
            ">"
        };
        let expected = format!("{prompt} echo READY123\nREADY123\n{prompt}");
        assert!(last.ends_with(&expected), "{shell}: {last:?}");
    }
}

#[cfg(unix)]
#[test]
fn native_media_without_ffmpeg_and_failure_preserves_video() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    fs::create_dir(&bin).unwrap();
    symlink(which::which("bash").unwrap(), bin.join("bash")).unwrap();
    let script = dir.path().join("tiny.tape");
    fs::write(&script,"Output tiny.gif Set Width 330 Set Height 180 Set Padding 10 Sleep 90ms Screenshot tiny.png").unwrap();
    let run = |extra: &[&str]| {
        vhs(&dir)
            .env("PATH", &bin)
            .args(["-q", "tiny"])
            .args(extra)
            .output()
            .unwrap()
    };
    success(&run(&[]));
    assert_eq!(gif_size(&dir.path().join("tiny.gif")), (330, 180));
    assert_eq!(png_size(&dir.path().join("tiny.png")), (330, 180));
    let movie = dir.path().join("movie.mp4");
    fs::write(&movie, "keep").unwrap();
    let output = run(&["-o", "movie.mp4"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("ffmpeg"));
    let broken = bin.join("ffmpeg");
    fs::write(
        &broken,
        "#!/bin/sh\necho 'test encoder error' >&2\nexit 7\n",
    )
    .unwrap();
    fs::set_permissions(&broken, fs::Permissions::from_mode(0o700)).unwrap();
    let output = run(&["-o", "movie.mp4"]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("test encoder error"));
    assert_eq!(fs::read(&movie).unwrap(), b"keep");
    fs::write(&broken, "#!/bin/sh\n/bin/cat >/dev/null\n").unwrap();
    let empty = run(&["-o", "movie.mp4"]);
    assert!(!empty.status.success());
    assert!(String::from_utf8_lossy(&empty.stderr).contains("produced no video"));
    assert_eq!(fs::read(&movie).unwrap(), b"keep");
}

#[cfg(unix)]
#[test]
fn viewport_scroll_includes_history_and_typing_returns_to_live_screen() {
    let dir = tempfile::tempdir().unwrap();
    let output = stdin(
        &dir,
        &["-q"],
        r#"Output live.txt
Set Shell bash Set Rows 4 Set Columns 40 Set TypingSpeed 15ms
Type "printf 'r%s\n' {1..8}" Enter Wait
ScrollUp@10ms 3
ScrollDown 2
Type "x"
"#,
    );
    success(&output);
    let text = fs::read_to_string(dir.path().join("live.txt")).unwrap();
    let sep = "─".repeat(80) + "\n";
    let screens: Vec<_> = text.split_terminator(&sep).collect();
    assert_eq!(screens[2], "r6\nr7\nr8\n>\n");
    assert_eq!(screens[3], "r3\nr4\nr5\nr6\n");
    assert_eq!(screens[4], "r5\nr6\nr7\nr8\n");
    assert_eq!(screens[5], "r6\nr7\nr8\n> x\n");
}

#[test]
fn subcommands_honor_global_quiet_without_discarding_a_tape() {
    let dir = tempfile::tempdir().unwrap();
    for args in [["themes", "-q"], ["--quiet", "themes"]] {
        let result = vhs(&dir).args(args).output().unwrap();
        success(&result);
        assert!(result.stdout.is_empty() && result.stderr.is_empty());
    }
    for args in [
        vec!["file.tape", "themes"],
        vec!["-o", "file.gif", "themes"],
        vec!["-p", "themes"],
    ] {
        let result = vhs(&dir).args(args).output().unwrap();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("subcommand"));
    }
}
