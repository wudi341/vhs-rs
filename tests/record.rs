//! Drive the real `vhs record` binary through an outer PTY, then replay the
//! generated file. Keep shell startup files and history in a temporary HOME.
#![cfg(unix)]
use std::io::{Read, Write};
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use std::{fs, process::Command, thread};

use portable_pty::{CommandBuilder, PtySize, native_pty_system};

fn record(root: &Path, input: &[u8]) -> String {
    let exe = env!("CARGO_BIN_EXE_vhs");
    let mut cmd = CommandBuilder::new("bash");
    cmd.args([
        "--noprofile",
        "--norc",
        "-c",
        "exec \"$TEST_VHS\" record -s bash > take.tape",
    ]);
    cmd.env("TEST_VHS", exe);
    cmd.env("HOME", root);
    cmd.env("HISTFILE", "/dev/null");
    cmd.env("BASH_SILENCE_DEPRECATION_WARNING", "1");
    cmd.env("TERM", "xterm-256color");
    cmd.cwd(root);
    let pty = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .unwrap();
    let mut child = pty.slave.spawn_command(cmd).unwrap();
    drop(pty.slave);
    let mut reader = pty.master.try_clone_reader().unwrap();
    let mut writer = pty.master.take_writer().unwrap();
    let (ready, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut data = Vec::new();
        let mut bytes = [0; 1024];
        while let Ok(n) = reader.read(&mut bytes) {
            if n == 0 {
                break;
            }
            data.extend_from_slice(&bytes[..n]);
            if data.windows(8).any(|window| window == b"RECORD> ") {
                let _ = ready.send(());
                data.clear();
            }
        }
    });
    if rx.recv_timeout(Duration::from_secs(8)).is_err() {
        let _ = child.kill();
        let _ = child.wait();
        panic!("the recording shell did not show its prompt");
    }
    writer.write_all(input).unwrap();
    writer.flush().unwrap();
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        if start.elapsed() > Duration::from_secs(8) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("recording did not stop after exit");
        }
        thread::sleep(Duration::from_millis(15));
    }
    fs::read_to_string(root.join("take.tape")).unwrap()
}

fn replay(root: &Path, script: String) {
    fs::write(root.join("play.tape"), script).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_vhs"))
        .current_dir(root)
        .env_remove("VHS_PUBLISH")
        .env_remove("PS1")
        .env_remove("PROMPT_COMMAND")
        .env("HOME", root)
        .args(["-q", "play.tape"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn interactive_record_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join(".bashrc"),
        "PS1='RECORD> '\nunset PROMPT_COMMAND\n",
    )
    .unwrap();
    let tape = record(root, b"echo axc\x1b[D\x7fb\x1b[C\rexit\r");
    assert!(
        tape.contains("Left\nBackspace\nType \"b\"\nRight\nEnter"),
        "{tape}"
    );
    assert!(!tape.contains("exit"));
    replay(root, format!("Output replay.txt\n{tape}\nWait@3s\n"));
    assert!(
        fs::read_to_string(root.join("replay.txt"))
            .unwrap()
            .contains("> echo abc\nabc\n>")
    );
}

#[test]
fn raw_input_survives_quoting_and_key_translation() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    // Every Tape delimiter, UTF-8, modifiers, and the local Home/End keys.
    let mut bytes = "abc'\"`123`\"'hello-风筝🍵한글".as_bytes().to_vec();
    bytes.extend(
        b"\x1b[A\x1b[B\x1b[C\x1b[D\x1b[Z\x1b[2~\x1b[3~\x1b[5~\x1b[6~\x1b[1;5D\x1b1\x1b.\x1bs\x1bm",
    );
    // BS and LF are aliases for Backspace and Enter. ESC starts a sequence.
    bytes.extend((0..32).filter(|b| !matches!(b, 8 | 10 | 27)));
    bytes.extend(b"\x7f!abc\x1b[Hdef\x1b[F!");
    fs::write(
        root.join("raw.sh"),
        format!(
            r#"set -eu
stty raw -echo min 0 time 40
printf 'RECORD> '
dd bs=1 count={} of=pressed.bin 2>/dev/null
printf '\r\nDONE\r\n'
"#,
            bytes.len()
        ),
    )
    .unwrap();
    fs::write(root.join(".bashrc"), "exec bash raw.sh\n").unwrap();
    let tape = record(root, &bytes);
    assert_eq!(fs::read(root.join("pressed.bin")).unwrap(), bytes);
    fs::remove_file(root.join("pressed.bin")).unwrap();
    fs::remove_file(root.join(".bashrc")).unwrap();
    replay(
        root,
        format!(
            r#"Output replay.txt Set Shell bash Set TypingSpeed 10ms
Type "exec bash raw.sh" Enter
Wait+Screen@4s /(?m)^RECORD>$/
{tape}
Wait+Screen@6s /(?m)^DONE$/
Sleep 100ms"#
        ),
    );
    assert_eq!(fs::read(root.join("pressed.bin")).unwrap(), bytes, "{tape}");
}
