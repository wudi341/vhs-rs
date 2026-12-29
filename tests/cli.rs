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
         Set Padding 5 Set CursorBlink false Type abc Sleep 420ms",
    ));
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
    let expected = b"\x1ba\x1bb\x1bcYHSFOO\x1bz\x1bx\x1bOA\x1b[1;5D\x1b[Z\x1ba\x01";
    let script = format!(
        r#"Output trace.txt Set Shell bash Set TypingSpeed 8ms
Type@0ms "stty raw -echo min 0 time 30; printf '\033[>9u\033[?1h\r\nREADY\r\n'; dd bs=1 count={} of=keys.bin 2>/dev/null; stty sane; echo DONE" Enter
Wait+Screen@5s /(?m)^READY$/
Alt+abc Shift+yhs Shift+"foo" Alt+"zx" Up Ctrl+Left Shift+Tab Alt+a Ctrl+A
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
    let tape = r#"Output capture.txt Set Shell bash Set TypingSpeed 5ms
        Type 'printf "candidate=%s\n" .tmp*' Enter
        Wait+Screen@3s /(?m)^candidate=\.tmp\*$/
        Type "cd ." Tab@80ms 2 Sleep 80ms"#;
    success(&stdin(&dir, &["-q"], tape));
    let text = fs::read_to_string(dir.path().join("capture.txt")).unwrap();
    assert!(text.contains("\ncandidate=.tmp*\n"));
    assert!(
        !text
            .lines()
            .any(|line| line.contains(".tmp") && !line.contains(".tmp*"))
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
        &["-q", "-o", "test.gif,test.mp4,test.webm"],
        "Set Width 321 Set Height 181 Set Padding 8 Set Framerate 20 Set PlaybackSpeed 2 Sleep 500ms",
    ));
    // Sample counts depend on OS scheduling. Compare the outputs of this
    // single capture instead of expecting a particular number of PTY ticks.
    let mut gif = gif::DecodeOptions::new()
        .read_info(fs::File::open(dir.path().join("test.gif")).unwrap())
        .unwrap();
    let mut frames = 0;
    while let Some(frame) = gif.read_next_frame().unwrap() {
        assert_eq!(frame.delay, 4);
        frames += 1;
    }
    assert!((5..=9).contains(&frames), "{frames}");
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
        assert!(
            (seconds - f64::from(frames) / 25.).abs() < 0.001,
            "{seconds}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn interrupt_reaps_jobs_and_preserves_existing_files() {
    use nix::{
        sys::signal::{Signal, kill},
        unistd::Pid,
    };
    use std::{
        thread,
        time::{Duration, Instant},
    };
    for command in [
        "sh -c 'echo $$ > job.pid; exec sleep 30'",
        "sleep 30 & echo $! > job.pid; wait",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("record.gif");
        fs::write(&target, b"previous").unwrap();
        let id = dir.path().join("job.pid");
        let mut child = vhs(&dir)
            .arg("-q")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        writeln!(
            child.stdin.take().unwrap(),
            "Output record.gif\nSet TypingSpeed 0ms\nType \"{command}\"\nEnter\nSleep 35s"
        )
        .unwrap();
        let start = Instant::now();
        let pid = loop {
            if let Ok(text) = fs::read_to_string(&id)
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
        assert!(String::from_utf8_lossy(&result.stderr).contains("cancelled"));
        assert!(!Path::new("/proc").join(pid.trim()).exists());
        assert_eq!(fs::read(&target).unwrap(), b"previous");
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
        assert!(
            last.ends_with("> echo READY123\nREADY123\n>"),
            "{shell}: {last:?}"
        );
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
