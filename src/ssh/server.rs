use std::env;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use russh::{
    Channel, ChannelId, ChannelMsg, ChannelOpenFailure,
    keys::PublicKey,
    server::{self, Msg, Server as _, Session},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::{
    CANCELLED,
    config::{Outputs, Plan},
    tape::{self, Op},
};

#[derive(Clone)]
struct Service {
    keys: Arc<Vec<PublicKey>>,
    slots: Arc<Semaphore>,
}

pub fn serve(quiet: bool) -> Result<()> {
    let host = env::var("VHS_HOST").unwrap_or_else(|_| "localhost".into());
    let port = number("VHS_PORT", 1976)?
        .try_into()
        .context("invalid VHS_PORT")?;
    let listener = std::net::TcpListener::bind((host.as_str(), port))?;
    listener.set_nonblocking(true)?;
    let address = listener.local_addr()?;
    let keys = authorized_keys()?;
    if keys.is_empty() {
        ensure!(
            address.ip().is_loopback(),
            "VHS_AUTHORIZED_KEYS_PATH is required outside loopback"
        );
        if !quiet {
            eprintln!(
                "Warning: anyone who can access {address} can run shell commands as this user. Set VHS_AUTHORIZED_KEYS_PATH to restrict access."
            );
        }
    }
    let path = env::var_os("VHS_KEY_PATH")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| ".ssh/vhs_ed25519".into());
    let key = super::identity(&path)?;
    drop_privileges()?;
    ctrlc::set_handler(|| CANCELLED.store(true, Ordering::Relaxed))?;
    let mut config = server::Config::default();
    config.keys = vec![key];
    config.inactivity_timeout = Some(Duration::from_secs(3600));
    config.auth_rejection_time_initial = Some(Duration::ZERO);
    if !quiet {
        eprintln!("Starting SSH server on {address}");
    }
    super::runtime()?.block_on(async move {
        let socket = tokio::net::TcpListener::from_std(listener)?;
        let mut service = Service {
            keys: Arc::new(keys),
            slots: Arc::new(Semaphore::new(4)),
        };
        let server = service.run_on_socket(Arc::new(config), &socket);
        let handle = server.handle();
        tokio::spawn(async move {
            while !CANCELLED.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            handle.shutdown("Stopping SSH server".into());
        });
        server.await?;
        Ok(())
    })
}

fn number(name: &str, default: u32) -> Result<u32> {
    match env::var(name) {
        Ok(v) => v.parse().with_context(|| format!("invalid {name}")),
        Err(env::VarError::NotPresent) => Ok(default),
        Err(e) => Err(e.into()),
    }
}

fn drop_privileges() -> Result<()> {
    let (uid, gid) = (number("VHS_UID", 0)?, number("VHS_GID", 0)?);
    if uid == 0 && gid == 0 {
        return Ok(());
    }
    ensure!(
        uid != 0 && gid != 0,
        "VHS_UID and VHS_GID must both be set to non-zero IDs"
    );
    #[cfg(unix)]
    {
        use nix::unistd::{self, Gid, Uid};
        if unistd::geteuid().is_root() {
            #[cfg(not(target_vendor = "apple"))]
            unistd::setgroups(&[])?;
            #[cfg(target_vendor = "apple")]
            {
                // nix does not expose setgroups on Apple. Keep just the
                // requested primary group before permanently dropping root.
                // SAFETY: gid is a live gid_t and the group count is one.
                if unsafe { nix::libc::setgroups(1, &gid) } != 0 {
                    return Err(std::io::Error::last_os_error().into());
                }
            }
        }
        unistd::setgid(Gid::from_raw(gid))?;
        unistd::setuid(Uid::from_raw(uid))?;
        Ok(())
    }
    #[cfg(not(unix))]
    bail!("VHS_UID and VHS_GID require Unix");
}

fn authorized_keys() -> Result<Vec<PublicKey>> {
    let Some(path) = env::var_os("VHS_AUTHORIZED_KEYS_PATH").filter(|p| !p.is_empty()) else {
        return Ok(Vec::new());
    };
    let mut keys = Vec::new();
    for (i, line) in std::fs::read_to_string(&path)?.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        keys.push(
            PublicKey::from_openssh(line).with_context(|| {
                format!("expected a plain SSH public key at {:?}:{}", path, i + 1)
            })?,
        );
    }
    ensure!(!keys.is_empty(), "authorized keys file is empty");
    Ok(keys)
}

impl server::Server for Service {
    type Handler = Self;
    fn new_client(&mut self, _: Option<SocketAddr>) -> Self {
        self.clone()
    }
}

impl server::Handler for Service {
    type Error = anyhow::Error;

    async fn auth_none(&mut self, _: &str) -> Result<server::Auth> {
        Ok(if self.keys.is_empty() {
            server::Auth::Accept
        } else {
            server::Auth::reject()
        })
    }

    async fn auth_publickey(
        &mut self,
        _: &str,
        key: server::VerifiedPublicKey<'_>,
    ) -> Result<server::Auth> {
        Ok(
            if self.keys.is_empty()
                || self
                    .keys
                    .iter()
                    .any(|k| k.key_data() == key.public_key.key_data())
            {
                server::Auth::Accept
            } else {
                server::Auth::reject()
            },
        )
    }

    async fn channel_open_session(
        &mut self,
        mut channel: Channel<Msg>,
        reply: server::ChannelOpenHandle,
        _: &mut Session,
    ) -> Result<()> {
        // Bound partial uploads as well as renders. Otherwise each unfinished
        // request can keep its own 8 MiB buffer without occupying a slot.
        let Ok(slot) = self.slots.clone().try_acquire_owned() else {
            reply.reject(ChannelOpenFailure::ResourceShortage).await;
            return Ok(());
        };
        reply.accept().await;
        tokio::spawn(async move {
            let status = match request(&mut channel, slot).await {
                Ok(()) => 0,
                Err(e) => {
                    let _ = channel.extended_data_bytes(1, format!("{e:#}\n")).await;
                    1
                }
            };
            let _ = channel.exit_status(status).await;
            let _ = channel.eof().await;
            let _ = channel.close().await;
        });
        Ok(())
    }

    async fn shell_request(&mut self, channel: ChannelId, session: &mut Session) -> Result<()> {
        session.channel_success(channel)?;
        Ok(())
    }

    async fn exec_request(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<()> {
        if data.is_empty() {
            session.channel_success(channel)?;
        } else {
            session.channel_failure(channel)?;
        }
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _: &str,
        _: u32,
        _: u32,
        _: u32,
        _: u32,
        _: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<()> {
        session.channel_failure(channel)?;
        Ok(())
    }
}

async fn request(channel: &mut Channel<Msg>, slot: OwnedSemaphorePermit) -> Result<()> {
    let mut input = Vec::new();
    let mut started = false;
    loop {
        match channel.wait().await {
            Some(ChannelMsg::RequestShell { .. }) => started = true,
            Some(ChannelMsg::Exec { command, .. }) if command.is_empty() => started = true,
            Some(ChannelMsg::RequestPty { .. }) => bail!("PTY is not supported"),
            Some(ChannelMsg::Exec { .. } | ChannelMsg::RequestSubsystem { .. }) => {
                bail!("send a tape on stdin")
            }
            Some(ChannelMsg::Data { data }) => {
                ensure!(
                    input.len() + data.len() <= 8 * 1024 * 1024,
                    "tape exceeds 8 MiB"
                );
                input.extend_from_slice(&data);
            }
            Some(ChannelMsg::Eof) => break,
            None | Some(ChannelMsg::Close) => return Ok(()),
            _ => {}
        }
    }
    ensure!(started, "expected a shell request");
    let cancelled = Arc::new(AtomicBool::new(false));
    let stop = cancelled.clone();
    // A cancelled blocking job can outlive this future. Keep its slot until
    // it exits, or until the completed video has been sent to the client.
    let mut job = tokio::task::spawn_blocking(move || render(&input, stop).map(|r| (slot, r)));
    let (_slot, (_dir, path)) = loop {
        tokio::select! {
            result = &mut job => break result??,
            msg = channel.wait() => if matches!(msg,None|Some(ChannelMsg::Close|ChannelMsg::Signal{..})) {
                cancelled.store(true,Ordering::Relaxed);
                return Ok(());
            }
        }
    };
    channel.data(tokio::fs::File::open(path).await?).await?;
    Ok(())
}

fn render(input: &[u8], cancel: Arc<AtomicBool>) -> Result<(tempfile::TempDir, PathBuf)> {
    let commands = tape::parse(Path::new("<ssh>"), std::str::from_utf8(input)?)?;
    let mut plan = Plan::build(commands, &[], true)?;
    plan.cancelled = cancel;
    let dir = tempfile::tempdir()?;
    let file = if plan.outputs.mp4.is_some() {
        "out.mp4"
    } else if plan.outputs.webm.is_some() {
        "out.webm"
    } else {
        "out.gif"
    };
    let path = dir.path().join(file);
    plan.outputs = Outputs::default();
    plan.outputs.set(&path, true)?;
    // The SSH protocol returns one video, with no incidental writes to
    // client-specified screenshot, transcript or frame destinations.
    plan.actions.retain(|a| !matches!(a.op, Op::Screenshot(_)));
    crate::render_plan(&plan, true)?;
    Ok((dir, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::client;
    use russh::keys::{Algorithm, PrivateKey, PublicKeyOrCertificate};

    struct TestClient(PublicKey);

    impl client::Handler for TestClient {
        type Error = anyhow::Error;

        async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool> {
            Ok(key.public_key().key_data() == self.0.key_data())
        }
    }

    #[tokio::test]
    async fn unfinished_upload_occupies_a_slot_until_the_channel_closes() -> Result<()> {
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
        let client = TestClient(key.public_key().clone());
        let mut config = server::Config::default();
        config.keys.push(key);
        let slots = Arc::new(Semaphore::new(1));
        let service = Service {
            keys: Arc::default(),
            slots: slots.clone(),
        };
        let (local, remote) = tokio::io::duplex(65536);
        let server = tokio::spawn(async move {
            let _ = server::run_stream(Arc::new(config), remote, service)
                .await?
                .await;
            Ok::<_, anyhow::Error>(())
        });
        tokio::time::timeout(Duration::from_secs(10), async {
            let mut conn = client::connect_stream(Arc::default(), local, client).await?;
            assert!(conn.authenticate_none("tester").await?.success());
            let first = conn.channel_open_session().await?;
            first.request_shell(true).await?;
            first.data_bytes("Sleep ").await?;
            assert!(matches!(
                conn.channel_open_session().await,
                Err(russh::Error::ChannelOpenFailure(
                    ChannelOpenFailure::ResourceShortage
                ))
            ));
            first.close().await?;
            drop(slots.acquire().await?);
            conn.channel_open_session().await?.close().await?;
            Ok::<_, anyhow::Error>(())
        })
        .await??;
        server.abort();
        Ok(())
    }
}
