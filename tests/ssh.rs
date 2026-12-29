//! Exercise the public server protocol with a real OpenSSH client.
#![cfg(all(unix, feature = "ssh"))]

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Server(Child);

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn openssh_streams_one_video_and_checks_identity() {
    if which::which("ssh").is_err() || which::which("ssh-keygen").is_err() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    assert!(
        Command::new("ssh-keygen")
            .current_dir(path)
            .args([
                "-q", "-t", "ed25519", "-N", "", "-f", "client", "-C", "vhs-test"
            ])
            .status()
            .unwrap()
            .success()
    );
    let mut server = Server(
        Command::new(env!("CARGO_BIN_EXE_vhs"))
            .current_dir(path)
            .env_remove("VHS_UID")
            .env_remove("VHS_GID")
            .env("VHS_HOST", "127.0.0.1")
            .env("VHS_PORT", "0")
            .env("VHS_KEY_PATH", "host")
            .env("VHS_AUTHORIZED_KEYS_PATH", "client.pub")
            .arg("serve")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut log = BufReader::new(server.0.stderr.take().unwrap());
    let mut line = String::new();
    log.read_line(&mut line).unwrap();
    let port = line
        .trim()
        .strip_prefix("Starting SSH server on 127.0.0.1:")
        .unwrap_or_else(|| panic!("{line}"));
    let request = |tape: &str, authorized: bool| {
        let mut client = Command::new("ssh");
        client.current_dir(path).env_remove("SSH_AUTH_SOCK").args([
            "-F",
            "none",
            "-T",
            "-o",
            "BatchMode=yes",
            "-o",
            "ConnectTimeout=5",
            "-o",
            "IdentitiesOnly=yes",
            "-o",
            "UserKnownHostsFile=./known_hosts",
            "-o",
            "StrictHostKeyChecking=accept-new",
            "-p",
            port,
        ]);
        if authorized {
            client.args(["-i", "./client"]);
        } else {
            client.args(["-o", "PubkeyAuthentication=no"]);
        }
        let mut p = client
            .arg("vhs@127.0.0.1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        p.stdin.take().unwrap().write_all(tape.as_bytes()).unwrap();
        let start = Instant::now();
        while p.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(12) {
                let _ = p.kill();
                let _ = p.wait();
                panic!("SSH recording timed out");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        p.wait_with_output().unwrap()
    };
    let err = request("Sleep 100ms", false);
    assert!(!err.status.success());
    let err = request("BrokenCommand", true);
    assert!(!err.status.success());
    assert!(String::from_utf8_lossy(&err.stderr).contains("invalid command"));
    let out = request(
        "Output demo.gif Output log.txt Set Width 340 Set Height 170 Set Padding 15 Set CursorBlink false Sleep 150ms",
        true,
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut gif = gif::DecodeOptions::new()
        .read_info(out.stdout.as_slice())
        .unwrap();
    assert_eq!((gif.width(), gif.height()), (340, 170));
    assert!(gif.read_next_frame().unwrap().is_some());
    assert!(!path.join("demo.gif").exists());
    assert!(!path.join("log.txt").exists());
    use nix::{
        sys::signal::{Signal, kill},
        unistd::Pid,
    };
    kill(Pid::from_raw(server.0.id() as i32), Signal::SIGTERM).unwrap();
    let start = Instant::now();
    loop {
        if let Some(status) = server.0.try_wait().unwrap() {
            assert!(status.success());
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "server did not terminate"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}
