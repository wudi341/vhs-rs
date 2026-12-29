//! Concurrent recorders share neither terminal state nor open output files.
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

fn record(dir: &Path, tape: &str) {
    let result = Command::new(env!("CARGO_BIN_EXE_vhs"))
        .current_dir(dir)
        .env_remove("VHS_PUBLISH")
        .env_remove("PS1")
        .env_remove("PROMPT_COMMAND")
        .args(["-q", tape])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}: {}",
        tape,
        String::from_utf8_lossy(&result.stderr)
    );
}

fn check_gif(path: &Path) -> (u16, usize) {
    let mut reader = gif::DecodeOptions::new()
        .read_info(std::io::BufReader::new(fs::File::open(path).unwrap()))
        .unwrap();
    let mut frames = 0;
    while let Some(frame) = reader.read_next_frame().unwrap() {
        assert_eq!(frame.delay, 4);
        frames += 1;
    }
    assert!(frames > 0);
    (reader.width(), frames)
}

#[test]
fn concurrent_encoders_leave_one_complete_file() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let widths = [360, 420, 480];
    std::thread::scope(|scope| {
        for width in widths {
            let tape = format!("writer-{width}.tape");
            let script = format!(
                "Output result.gif Set Width {width} Set Height 200 Set Padding 8 Sleep 300ms"
            );
            fs::write(dir.join(&tape), script).unwrap();
            scope.spawn(move || record(dir, &tape));
        }
    });
    let (width, _) = check_gif(&dir.join("result.gif"));
    assert!(widths.contains(&width));
    assert_eq!(fs::read_dir(dir).unwrap().count(), widths.len() + 1);
}

#[cfg(unix)]
#[test]
#[ignore = "continuous PTY redraws, requires Bash and python3"]
fn sustained_redraws_keep_sessions_separate_and_decode_after_spilling() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let seconds = std::env::var("VHS_STABILITY_SECONDS")
        .map_or(120, |s| s.parse::<u32>().expect("expected whole seconds"));
    assert!(seconds > 0);
    let timeout = u64::from(seconds) + 30;
    // Every row changes. At 12 Hz these screens outgrow the grid cache.
    fs::write(
        dir.join("redraw.py"),
        r#"import os, sys, time
tag = os.environ['VHS_SESSION']
start = time.monotonic()
for i in range(12 * int(sys.argv[1])):
    rows = ['%s %04d %02d %s' % (tag, i, y, chr(65 + i % 26) * 44) for y in range(14)]
    print('\x1b[H' + '\n'.join(rows), end='', flush=True)
    time.sleep(max(0, start + (i + 1) / 12 - time.monotonic()))
print('\x1b[2J\x1b[HFINISHED-' + tag, flush=True)"#,
    )
    .unwrap();
    std::thread::scope(|scope| {
        for tag in ["green", "amber"] {
            let tape = format!("{tag}.tape");
            let script = format!(
                r#"Output {tag}.gif Output {tag}.txt
                Set Shell bash Set Width 640 Set Height 320 Set Padding 8
                Set FontFamily "DejaVu Sans Mono" Set FontSize 14 Set Framerate 12
                Set TypingSpeed 0ms Set CursorBlink false
                Require python3 Env VHS_SESSION "{tag}"
                Type "exec python3 -I redraw.py {seconds}" Enter
                Wait+Screen@{timeout}s /(?m)^FINISHED-{tag}$/
                Sleep 300ms"#
            );
            fs::write(dir.join(&tape), script).unwrap();
            scope.spawn(move || record(dir, &tape));
        }
    });
    for (tag, other) in [("green", "amber"), ("amber", "green")] {
        let trace = fs::read_to_string(dir.join(format!("{tag}.txt"))).unwrap();
        assert!(trace.contains(&format!("FINISHED-{tag}")));
        assert!(!trace.contains(other));
        let (width, frames) = check_gif(&dir.join(format!("{tag}.gif")));
        assert_eq!(width, 640);
        // At 25 FPS allow the same fraction of missed samples as in a
        // two-minute run (more than 2,500 frames out of about 3,000).
        assert!(
            frames as u64 > u64::from(seconds) * 2500 / 120,
            "lost too many samples ({frames} frames in {seconds}s)"
        );
        eprintln!("{tag}: decoded {frames} frames");
    }
}
