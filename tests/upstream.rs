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
#[ignore = "set VHS_REFERENCE_BIN to a v2.0.1 executable and install Bash"]
fn quoted_settings_and_wait_expressions_match_reference_output() {
    let reference = PathBuf::from(std::env::var_os("VHS_REFERENCE_BIN").unwrap())
        .canonicalize()
        .unwrap();
    let script = r#"Output .txt Set Shell bash
Set Width "600" Set Height '300' Set TypingSpeed "0.015"
Set WaitTimeout 4s Set WaitPattern /\QHome a.b[c]\E$/
Type Home "a.b[c]"
Wait
Type "/９四"
Wait+Line /\]\/\D\p{Han}$/
Wait+Screen /(?m)Home \w\.\w\[c\]\/\W\W$/
Sleep 120ms"#;
    let run = |exe: &Path| {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("quoted.tape"), script).unwrap();
        let result = Command::new(exe)
            .current_dir(dir.path())
            .arg("quoted")
            .env("NO_COLOR", "1")
            .env("VHS_PUBLISH", "false")
            .env("LC_ALL", "C.UTF-8")
            .env_remove("PROMPT_COMMAND")
            .env_remove("PS1")
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        let text = fs::read_to_string(dir.path().join(".txt")).unwrap();
        let end = text
            .split_terminator(&("─".repeat(80) + "\n"))
            .last()
            .unwrap();
        assert!(end.contains("Home a.b[c]/９四"));
        (result.stdout, end.to_owned())
    };
    assert_eq!(run(&reference), run(Path::new(env!("CARGO_BIN_EXE_vhs"))));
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
Type "stty size"
Wait+Line /^> stty size$/
Enter
Wait+Screen /(?m)^8 30\n>$/
Type "echo $GREET"
Wait+Line /^> echo [$]GREET$/
Enter
Wait+Screen /(?m)^Hello\n>$/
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
    // A write to the PTY may finish before Bash echoes the last character.
    // Each Type/Enter snapshot must be between the two settled screens.
    // Compare all eight rows exactly at the Wait and screenshot boundaries.
    let separator = "─".repeat(80) + "\n";
    let reference: Vec<_> = old.2.split_terminator(&separator).collect();
    let recorded: Vec<_> = new.2.split_terminator(&separator).collect();
    for screens in [&reference, &recorded] {
        assert_eq!(screens.len(), 12);
        assert!(screens.iter().all(|s| s.lines().count() == 8));
        for i in [1, 3, 5, 7] {
            let previous = screens[i - 1].trim_end_matches('\n');
            let echo = screens[i].trim_end_matches('\n');
            assert!(echo.starts_with(previous), "action {i}: {echo:?}");
            assert!(screens[i + 1].starts_with(echo), "action {i}: {echo:?}");
        }
        assert_eq!(
            screens[8],
            "> stty size\n8 30\n> echo $GREET\nHello\n>\n\n\n\n"
        );
    }
    for i in [0, 2, 4, 6, 8, 9, 10, 11] {
        assert_eq!(reference[i], recorded[i], "action {i}");
    }
    assert_eq!(old.3, new.3);
}

#[test]
#[ignore = "set VHS_UPSTREAM_ROOT and VHS_REFERENCE_BIN to VHS v2.0.1"]
fn validate_readme_tape_blocks() {
    let repo = PathBuf::from(std::env::var_os("VHS_UPSTREAM_ROOT").unwrap());
    let readme = fs::read_to_string(repo.join("README.md")).unwrap();
    let dir = tempfile::tempdir().unwrap();
    // The Source example refers to a local file left to the reader.
    fs::write(dir.path().join("config.tape"), "Set Padding 18\n").unwrap();
    let mut files = Vec::new();
    let mut lines = readme.lines().enumerate();
    while let Some((index, line)) = lines.next() {
        if line.trim() != "```tape" {
            continue;
        }
        let block = lines
            .by_ref()
            .map(|(_, line)| line)
            .take_while(|line| line.trim() != "```")
            .collect::<Vec<_>>()
            .join("\n");
        let name = format!("readme-line-{}.tape", index + 1);
        fs::write(dir.path().join(&name), block).unwrap();
        files.push(name);
    }
    assert_eq!(files.len(), 44, "expected the v2.0.1 README");
    let reference = PathBuf::from(std::env::var_os("VHS_REFERENCE_BIN").unwrap())
        .canonicalize()
        .unwrap();
    for exe in [reference, PathBuf::from(env!("CARGO_BIN_EXE_vhs"))] {
        let output = Command::new(&exe)
            .current_dir(dir.path())
            .arg("validate")
            .args(&files)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{exe:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// Compare the presentation timeline against the *actual* number of samples
/// per process. Independent real-time captures can differ by a tick.
#[cfg(unix)]
#[test]
#[ignore = "set VHS_REFERENCE_BIN to v2.0.1 and install Bash, FFmpeg and DejaVu Sans Mono"]
fn compare_gif_pixels_timestamps_and_png_layer_indices() {
    let reference = PathBuf::from(std::env::var_os("VHS_REFERENCE_BIN").unwrap())
        .canonicalize()
        .unwrap();
    let script = r#"Output demo.gif
Output layers/
Output screen.txt
Set Shell bash
Set FontFamily "DejaVu Sans Mono"
Set Width 444
Set Height 200
Set FontSize 22
Set Padding 12
Set Framerate 4
Set LoopOffset 30%
Set CursorBlink false
Set TypingSpeed 4ms
Hide
Type "printf '\033[2J\033[H╭──────╮\n│ " Shift+"vhs" Type "  │\n╰──────╯\n'" Enter
Wait+Screen@3s /(?m)^│ VHS  │$/
Sleep 80ms
Show
Sleep 1.15s
"#;
    let capture = |exe: &Path| {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("record.tape"), script).unwrap();
        let output = Command::new(exe)
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("TMPDIR", dir.path())
            .env("VHS_PUBLISH", "false")
            .env_remove("PS1")
            .env_remove("PROMPT_COMMAND")
            .arg("record.tape")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{exe:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let layers = dir.path().join("layers");
        let numbers = |kind: &str| {
            let mut numbers: Vec<u32> = fs::read_dir(&layers)
                .unwrap()
                .filter_map(|entry| {
                    let name = entry.unwrap().file_name();
                    let stem = name
                        .to_str()?
                        .strip_prefix(&format!("frame-{kind}-"))?
                        .strip_suffix(".png")?;
                    Some(stem.parse().unwrap())
                })
                .collect();
            numbers.sort_unstable();
            numbers
        };
        let samples = numbers("text");
        assert_eq!(samples, numbers("cursor"));
        let n = u32::try_from(samples.len()).unwrap();
        assert!(n >= 3, "{exe:?}: {samples:?}");
        let start = 1 + (3 * n).div_ceil(10);
        assert_eq!(samples, (start..start + n).collect::<Vec<_>>());

        let mut decoder = gif::DecodeOptions::new();
        decoder.set_color_output(gif::ColorOutput::RGBA);
        let mut decoded = decoder
            .read_info(fs::File::open(dir.path().join("demo.gif")).unwrap())
            .unwrap();
        let mut pixels = Vec::new();
        let mut frames = 0;
        while let Some(frame) = decoded.read_next_frame().unwrap() {
            assert_eq!(frame.delay, 4, "{exe:?}, frame {frames}");
            if frames == 0 {
                assert_eq!((frame.width, frame.height), (444, 200));
                pixels.extend_from_slice(frame.buffer.as_ref());
            }
            frames += 1;
        }
        assert_eq!(frames, 1 + (n - 1) * 25 / 4, "{exe:?}, {n} raw samples");
        let text = fs::read_to_string(dir.path().join("screen.txt")).unwrap();
        assert!(text.contains("│ VHS  │"));
        (text, pixels)
    };
    let (old_text, old) = capture(&reference);
    let (new_text, new) = capture(Path::new(env!("CARGO_BIN_EXE_vhs")));
    assert_eq!(old_text, new_text);
    assert_eq!(old.len(), new.len());
    let squared: f64 = old
        .iter()
        .zip(&new)
        .map(|(&a, &b)| (f64::from(a) - f64::from(b)).powi(2))
        .sum();
    let error = (squared / old.len() as f64).sqrt() / 255.;
    eprintln!("first composed GIF frame, normalized RGBA RMSE {error:.5}");
    assert!(error < 0.035);
}

/// Check the actual PTY byte stream, including responses to multiple
/// queries written together. Terminal libraries can differ in the prefix,
/// terminator, and ordering of these replies even if the screen looks right.
#[cfg(unix)]
#[test]
#[ignore = "set VHS_REFERENCE_BIN to v2.0.1 and install Bash, stty, dd and FFmpeg"]
fn compare_terminal_replies_from_a_raw_pty() {
    let reference = PathBuf::from(std::env::var_os("VHS_REFERENCE_BIN").unwrap())
        .canonicalize()
        .unwrap();
    let tape = r#"Output screen.txt
Set Shell bash Set TypingSpeed 10ms
Set FontFamily "DejaVu Sans Mono"
Type "bash probe.sh" Enter
Wait+Screen@6s /(?m)^PROBE-DONE$/
Sleep 100ms"#;
    let probe = r#"set -eu
stty raw -echo min 0 time 10
printf '\033[c\033[>c\033[3;5H\033[?6n\033[18t\033[14t\033[?2048h\033[?2048l'
printf '\033]4;1;?;1;#abc;1;?\007\033]104;1\007\033]11;?\033\\'
dd bs=1024 of=replies.bin 2>/dev/null
stty sane
stty size >> replies.bin
printf '\nPROBE-DONE\n'
"#;
    let read = |exe: &Path, settings: &str| {
        let temp = tempfile::tempdir().unwrap();
        fs::write(temp.path().join("probe.sh"), probe).unwrap();
        fs::write(
            temp.path().join("probe.tape"),
            format!("{settings}\n{tape}"),
        )
        .unwrap();
        let result = Command::new(exe)
            .current_dir(temp.path())
            .env("HOME", temp.path())
            .env("TMPDIR", temp.path())
            .env("VHS_PUBLISH", "false")
            .env_remove("PS1")
            .env_remove("PROMPT_COMMAND")
            .arg("probe.tape")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{exe:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        fs::read_to_string(temp.path().join("replies.bin")).unwrap()
    };
    for (settings, reports, kernel) in [
        ("Set Rows 8 Set Columns 32", "\x1b[8;8;32t", "8 32\n"),
        // Rounding the viewport up to an even number of pixels admits
        // an extra cell on both axes with DejaVu Sans Mono at 20px.
        (
            "Set Rows 6 Set Columns 30 Set FontSize 20",
            "\x1b[8;7;31t\x1b[4;168;403t",
            "7 31\n",
        ),
    ] {
        let expected = read(&reference, settings);
        assert!(expected.contains(&format!("\x1b[?3;5R{reports}")));
        assert!(expected.contains("rgb:aaaa/bbbb/cccc\x1b\\"));
        assert!(expected.ends_with(kernel));
        assert_eq!(
            read(Path::new(env!("CARGO_BIN_EXE_vhs")), settings),
            expected
        );
    }
}

/// Give both implementations the same redraws, independently of a specific
/// TUI's scheduler, random number generator, or animation phase.
#[cfg(unix)]
#[test]
#[ignore = "set VHS_REFERENCE_BIN to v2.0.1 and install Bash, stty, dd and FFmpeg"]
fn compare_tui_redraws_at_application_checkpoints() {
    let reference = PathBuf::from(std::env::var_os("VHS_REFERENCE_BIN").unwrap())
        .canonicalize()
        .unwrap();
    // A PTY read can end just after MAIN. Complete each redraw before the
    // first visible snapshot, even when the heading arrives on its own.
    // Like JQP, the last panel accepts its query only after displaying data.
    // Synchronize using a separate key instead of a timed startup delay.
    let tape = r#"Output screen.txt
Set Shell bash Set Rows 8 Set Columns 36 Set TypingSpeed 0ms
Hide Type "exec bash redraw.sh" Enter
Wait+Screen@5s /(?m)^MAIN$/
Type "t" Wait+Screen@5s /(?m)^start   end$/
Show Sleep 120ms
Hide Type "a" Wait+Screen@5s /(?m)^PANEL$/
Show Sleep 120ms
Hide Type "b" Wait+Screen@5s /(?m)^SCROLLED$/
Show Sleep 120ms
Hide Type "c" Wait+Screen@5s /(?m)^RETURNED$/
Show Sleep 120ms
Hide Type "j" Wait+Screen@5s /(?m)^Loading[.][.][.]$/
Type "!" Wait+Screen@5s /"products"/
Type@0ms '[ .products[] | select(.category=="smartphones") ]' Enter
Wait+Screen@5s /(?m)^SUBMITTED$/
Show Sleep 120ms"#;
    let app = r#"set -eu
stty raw -echo
printf '\033cMAIN'
read -rn1
printf '\r\nstart\033[3g\033[?5W\tend\033[2;7r'
read -rn1
printf '\033[?1049h\033[?25l\033[H\033[2JA\r\nB\r\nC\r\nD\033[2;4r\033[8;1HPANEL'
read -rn1
printf '\033[2;4H\033[M!\033[3;8H\033[L@\033[8;1HSCROLLED'
read -rn1
printf '\033[?1049l\033[8;1HRETURNED'
read -rn1
printf '\033[2J\033[HLoading...'
read -rn1
test "$REPLY" = '!'
printf '\033[2J\033[H{"products":[]}'
dd bs=1 count=51 of=query.bin 2>/dev/null
printf '\r\nSUBMITTED'
read -rn1
"#;
    let capture = |exe: &Path| {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("redraw.sh"), app).unwrap();
        fs::write(dir.path().join("demo.tape"), tape).unwrap();
        let output = Command::new(exe)
            .args(["-q", "demo.tape"])
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("TMPDIR", dir.path())
            .env("VHS_PUBLISH", "false")
            .env_remove("PROMPT_COMMAND")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{exe:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            fs::read(dir.path().join("query.bin")).unwrap(),
            b"[ .products[] | select(.category==\"smartphones\") ]\r"
        );
        fs::read_to_string(dir.path().join("screen.txt")).unwrap()
    };
    let expected = capture(&reference);
    assert_eq!(expected.matches(&"─".repeat(80)).count(), 10);
    assert!(expected.starts_with("MAIN\nstart   end\n"));
    assert!(expected.contains("SCROLLED"));
    assert!(expected.contains("RETURNED"));
    assert!(expected.contains("{\"products\":[]}\nSUBMITTED"));
    assert_eq!(capture(Path::new(env!("CARGO_BIN_EXE_vhs"))), expected);
}

/// Like publish/publish.tape, but only render the inner GIF locally. The
/// outer renderer is identical on both sides, isolating the inner CLI's SGR.
#[cfg(unix)]
#[test]
#[ignore = "set VHS_REFERENCE_BIN to v2.0.1 and install Bash and FFmpeg"]
fn nested_recording_has_the_same_colored_progress_on_a_pty() {
    let reference = PathBuf::from(std::env::var_os("VHS_REFERENCE_BIN").unwrap())
        .canonicalize()
        .unwrap();
    let native = Path::new(env!("CARGO_BIN_EXE_vhs"));
    let capture = |inner: &Path, background: &str| {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("cassette.tape"),
            r#"Output clip.gif
Set Shell bash Set Width 400 Set Height 200 Set Padding 10
Hide Type@3ms "hidden" Ctrl+C Show Type@5ms "hello" Sleep 200ms"#,
        )
        .unwrap();
        let script = format!(
            r#"Output log.txt
Set Shell bash Set Rows 20 Set Columns 70 Set FontSize 16 Set CursorBlink false
Set Theme {{ "background":"{background}" }}
Hide Type@2ms '"$INNER" cassette.tape && echo RENDERED' Enter
Wait+Screen@30s /(?m)^RENDERED\n>$/
Show Sleep 100ms Screenshot log.png"#
        );
        fs::write(dir.path().join("outer.tape"), script).unwrap();
        let output = Command::new(native)
            .args(["-q", "outer.tape"])
            .current_dir(dir.path())
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", dir.path())
            .env("TMPDIR", dir.path())
            .env("LANG", "C.UTF-8")
            .env("VHS_PUBLISH", "false")
            .env("INNER", inner)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let transcript = fs::read_to_string(dir.path().join("log.txt")).unwrap();
        assert!(
            transcript.contains("Creating clip.gif...\nRENDERED\n>"),
            "{transcript}"
        );
        let picture = fs::read(dir.path().join("log.png")).unwrap();
        (transcript, picture)
    };
    for background in ["#171717", "#eeeeee"] {
        let expected = capture(&reference, background);
        let actual = capture(native, background);
        assert_eq!(expected.0, actual.0, "{background}");
        assert!(
            expected.1 == actual.1,
            "progress colors differ on {background}"
        );
    }
}

/// A PTY can merge adjacent writes. Check the producer's write boundaries
/// directly so this test does not depend on when a TUI happens to read.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "set VHS_REFERENCE_BIN to v2.0.1 and install Bash, FFmpeg and strace"]
fn zero_delay_typing_preserves_individual_key_writes() {
    if which::which("strace").is_err() {
        return;
    }
    let reference = PathBuf::from(std::env::var_os("VHS_REFERENCE_BIN").unwrap())
        .canonicalize()
        .unwrap();
    let writes = |exe: &Path| {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("word.tape"),
            r#"Output trace.txt Set Shell bash Type@0ms "home界↑" Sleep 200ms"#,
        )
        .unwrap();
        let result = Command::new("strace")
            .args([
                "-qq",
                "-f",
                "-e",
                "trace=write",
                "-e",
                "signal=none",
                "-xx",
                // The PTY master can be a device at /dev/ptmx or a link
                // to the instance inside the devpts mount.
                "-P",
                "/dev/ptmx",
                "-P",
                "/dev/pts/ptmx",
                "-o",
                "writes.txt",
            ])
            .arg(exe)
            .args(["-q", "word.tape"])
            .current_dir(dir.path())
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .env("HOME", dir.path())
            .env("TMPDIR", dir.path())
            .env("LANG", "C.UTF-8")
            .env("VHS_PUBLISH", "false")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{exe:?}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        fs::read_to_string(dir.path().join("writes.txt"))
            .unwrap()
            .lines()
            .filter_map(|line| line.split('"').nth(1))
            // portable-pty sends a newline and EOT on teardown.
            .filter(|s| *s != r"\x0a\x04")
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let expected = writes(&reference);
    assert_eq!(
        expected,
        [
            r"\x68",
            r"\x6f",
            r"\x6d",
            r"\x65",
            r"\xe7\x95\x8c",
            r"\x1b\x5b\x41"
        ]
    );
    assert_eq!(writes(Path::new(env!("CARGO_BIN_EXE_vhs"))), expected);
}

/// Replay a short JQP-like interaction with deterministic output. Decode the
/// actual GIF against its own input clock rather than comparing two independent
/// scheduler traces frame for frame.
#[cfg(unix)]
#[test]
#[ignore = "set VHS_REFERENCE_BIN to v2.0.1 and install Bash, stty and FFmpeg"]
fn repeated_scrolling_tui_uses_the_recorded_samples_for_playback() {
    // Decode one pixel in the middle of the colored strip on row 7.
    // FFmpeg composites the GIF's partial frames, including transparent ones.
    fn markers(dir: &Path, source: &str) -> Vec<[u8; 3]> {
        let output = Command::new("ffmpeg")
            .current_dir(dir)
            .args([
                "-v",
                "error",
                "-xerror",
                "-threads",
                "1",
                "-filter_threads",
                "1",
            ])
            .args(["-i", source, "-vf", "format=rgb24,crop=1:1:iw/4:ih*25/32"])
            .args([
                "-fps_mode",
                "passthrough",
                "-threads",
                "1",
                "-f",
                "rawvideo",
                "-",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{source}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let (pixels, tail) = output.stdout.as_chunks::<3>();
        assert!(tail.is_empty());
        pixels.to_vec()
    }

    let reference = PathBuf::from(std::env::var_os("VHS_REFERENCE_BIN").unwrap())
        .canonicalize()
        .unwrap();
    let native = Path::new(env!("CARGO_BIN_EXE_vhs"));
    let app = r#"set -eu
stty raw -echo
printf '\033[?1049h\033[?25l\033[?5W\033[H\033[2JREADY\033[2;6r'
for ((i=1; i<=20; i++)); do
  IFS= read -rn3 key
  [[ "$key" == $'\033[B' ]] || exit 1
  printf '\033[S\033[6;1Hrow\t%02d' "$i"
  # Encode the row number in base 3 with widely separated RGB levels.
  printf '\033[7;1H\033[48;2;%d;%d;%dm%30s\033[m' \
    "$((i % 3 * 100 + 35))" "$((i / 3 % 3 * 100 + 35))" "$((i / 9 * 100 + 35))" ''
done
printf '\033[8;1HDONE'
IFS= read -rn1
"#;
    let capture = |exe: &Path, hz: usize| {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("scroll.sh"), app).unwrap();
        let tape = format!(
            r#"Output screen.txt Output frames/ Output scroll.gif
Set Shell bash Set Width 480 Set Padding 4 Set FontSize 14
Set FontFamily "DejaVu Sans Mono"
Set Framerate {hz} Set Rows 8
Hide Type@0ms "exec bash scroll.sh" Enter
Wait+Screen@5s /(?m)^READY$/
Show Sleep 100ms Down@25ms 20
Wait+Screen@5s /(?m)^DONE$/
Sleep 120ms"#
        );
        fs::write(dir.path().join("scroll.tape"), tape).unwrap();
        let output = Command::new(exe)
            .args(["-q", "scroll.tape"])
            .current_dir(dir.path())
            .env("HOME", dir.path())
            .env("TMPDIR", dir.path())
            .env("VHS_PUBLISH", "false")
            .env_remove("PROMPT_COMMAND")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{exe:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let layers = fs::read_dir(dir.path().join("frames")).unwrap().count();
        assert!(layers > 0 && layers.is_multiple_of(2));
        let samples = layers / 2;
        let file = fs::File::open(dir.path().join("scroll.gif")).unwrap();
        let mut gif = gif::DecodeOptions::new().read_info(file).unwrap();
        let mut frames = 0;
        while let Some(frame) = gif.read_next_frame().unwrap() {
            assert_eq!(frame.delay, 4);
            frames += 1;
        }
        assert_eq!(frames, 1 + (samples - 1) * 25 / hz);
        let raw = markers(dir.path(), "frames/frame-text-%05d.png");
        let shown = markers(dir.path(), "scroll.gif");
        assert_eq!((raw.len(), shown.len()), (samples, frames));
        assert!(raw.windows(2).any(|p| p[0] != p[1]), "missing row markers");
        for (i, pixel) in shown.into_iter().enumerate() {
            let expected = raw[i * hz / 25];
            assert!(
                pixel.iter().zip(expected).all(|(&a, b)| a.abs_diff(b) < 35),
                "{exe:?} {hz} Hz, frame {i}: {pixel:?} expected {expected:?}"
            );
        }
        let log = fs::read_to_string(dir.path().join("screen.txt")).unwrap();
        let sep = "─".repeat(80) + "\n";
        let last = log.trim_end_matches(&sep).rsplit(&sep).next().unwrap();
        assert_eq!(
            last,
            "READY\nrow     16\nrow     17\nrow     18\nrow     19\nrow     20\n\nDONE\n"
        );
        eprintln!("{exe:?}: {hz} Hz, {samples} samples, {frames} frames");
    };
    for (hz, first, second) in [
        (50, &*reference, native),
        (25, native, &*reference),
        (10, &*reference, native),
        (60, native, &*reference),
        (50, &*reference, native),
    ] {
        capture(first, hz);
        capture(second, hz);
    }
}
