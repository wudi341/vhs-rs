use std::env;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail, ensure};
use russh::{
    ChannelMsg, client,
    keys::{self, PrivateKeyWithHashAlg, PublicKeyOrCertificate, known_hosts},
};
use tokio::time::timeout;

struct Host {
    name: String,
    port: u16,
    known: PathBuf,
}

impl client::Handler for Host {
    type Error = anyhow::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> Result<bool> {
        let key = key.public_key();
        if keys::check_known_hosts_path(&self.name, self.port, &key, &self.known)? {
            return Ok(true);
        }
        // A key for a new algorithm must not replace a known host silently.
        ensure!(
            known_hosts::known_host_keys_path(&self.name, self.port, &self.known)?.is_empty(),
            "SSH host key changed"
        );
        known_hosts::learn_known_hosts_path(&self.name, self.port, &key, &self.known)?;
        Ok(true)
    }
}

fn data_dir() -> Result<PathBuf> {
    let home = env::home_dir().context("home directory unavailable")?;
    let data = if cfg!(windows) {
        env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join("AppData/Local"))
    } else if cfg!(target_os = "macos") {
        home.join("Library/Application Support")
    } else {
        env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"))
    };
    Ok(data.join("vhs"))
}

pub async fn publish(file: File) -> Result<String> {
    timeout(
        Duration::from_secs(120),
        upload(file, "ghost.charm.sh", 22, &data_dir()?),
    )
    .await
    .context("publishing timed out")?
}

async fn upload(file: File, host: &str, port: u16, dir: &Path) -> Result<String> {
    let key = super::identity(&dir.join("vhs_ed25519"))?;
    let verifier = Host {
        name: host.into(),
        port,
        known: dir.join("known_hosts"),
    };
    let mut session = client::connect(Arc::new(client::Config::default()), (host, port), verifier)
        .await
        .context("cannot connect to VHS publishing service")?;
    let result = session
        .authenticate_publickey("vhs", PrivateKeyWithHashAlg::new(Arc::new(key), None))
        .await?;
    ensure!(result.success(), "publishing service rejected the SSH key");
    let mut channel = session.channel_open_session().await?;
    channel.exec(true, "").await?;
    channel.data(tokio::fs::File::from_std(file)).await?;
    channel.eof().await?;
    let mut output = Vec::new();
    let mut errors = Vec::new();
    let mut status = None;
    while let Some(msg) = channel.wait().await {
        match msg {
            ChannelMsg::Data { data } => output.extend_from_slice(&data),
            ChannelMsg::ExtendedData { data, .. } => errors.extend_from_slice(&data),
            ChannelMsg::Failure => bail!("publishing request refused"),
            ChannelMsg::ExitStatus { exit_status } => status = Some(exit_status),
            _ => (),
        }
        ensure!(
            output.len() + errors.len() <= 65536,
            "publishing response too large"
        );
    }
    ensure!(
        status.is_none_or(|s| s == 0),
        "publishing failed: {}",
        String::from_utf8_lossy(&errors).trim().escape_debug()
    );
    response_url(&output)
}

fn response_url(output: &[u8]) -> Result<String> {
    let url = std::str::from_utf8(output)?.trim_end_matches(['\r', '\n']);
    let authority = url
        .strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .unwrap_or_default();
    ensure!(
        !authority.is_empty()
            && !authority.contains('@')
            && !url.contains(['<', '>', '"', '\'', '\\', '(', ')'])
            && !url.contains(|c: char| c.is_whitespace() || c.is_control()),
        "unexpected response from publishing service"
    );
    Ok(url.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use russh::client::Handler as _;
    use russh::server::{self, Msg, Session};
    use russh::{Channel, ChannelId};
    use tokio::net::TcpListener;

    #[test]
    fn publishing_response_must_be_one_printable_https_link() {
        assert_eq!(
            response_url(b"https://example.org/a.gif?play=1\r\n").unwrap(),
            "https://example.org/a.gif?play=1"
        );
        for invalid in [
            "https://",
            "https:///a.gif",
            "http://example.org",
            "https://example.org@other.invalid/",
            "https://example.org/\x1b[2J",
            "https://example.org/a.gif\nextra",
            "https://example.org/)\u{1b}",
        ] {
            assert!(response_url(invalid.as_bytes()).is_err());
        }
    }

    struct LocalPublisher {
        user_key: keys::PublicKey,
        expected: Vec<u8>,
    }

    impl server::Handler for LocalPublisher {
        type Error = anyhow::Error;

        async fn auth_publickey(
            &mut self,
            user: &str,
            key: server::VerifiedPublicKey<'_>,
        ) -> Result<server::Auth> {
            assert_eq!(user, "vhs");
            assert_eq!(key.public_key.key_data(), self.user_key.key_data());
            Ok(server::Auth::Accept)
        }

        async fn channel_open_session(
            &mut self,
            mut channel: Channel<Msg>,
            reply: server::ChannelOpenHandle,
            _: &mut Session,
        ) -> Result<()> {
            reply.accept().await;
            let expected = std::mem::take(&mut self.expected);
            tokio::spawn(async move {
                let mut got = Vec::new();
                let mut exec = false;
                while let Some(msg) = channel.wait().await {
                    match msg {
                        ChannelMsg::Exec { command, .. } => {
                            assert!(command.is_empty());
                            exec = true;
                        }
                        ChannelMsg::Data { data } => got.extend_from_slice(&data),
                        ChannelMsg::Eof => break,
                        _ => {}
                    }
                }
                assert!(exec);
                assert_eq!(got, expected);
                channel
                    .data_bytes("https://example.invalid/video.gif\n")
                    .await
                    .unwrap();
                channel.exit_status(0).await.unwrap();
                channel.eof().await.unwrap();
                channel.close().await.unwrap();
            });
            Ok(())
        }

        async fn exec_request(
            &mut self,
            channel: ChannelId,
            command: &[u8],
            session: &mut Session,
        ) -> Result<()> {
            assert!(command.is_empty());
            session.channel_success(channel)?;
            Ok(())
        }
    }

    #[tokio::test]
    async fn local_publish_stream_and_host_key_pinning() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let path = dir.join("case.gif");
        let data = b"GIF89a".repeat(12000);
        std::fs::write(&path, &data)?;
        let file = super::super::open_gif(&path)?;
        std::fs::rename(&path, dir.join("earlier.gif"))?;
        std::fs::write(&path, b"replaced")?;
        assert!(super::super::open_gif(&path).is_err());
        let key = super::super::identity(&dir.join("vhs_ed25519"))?;
        let host = super::super::identity(&dir.join("server"))?;
        let handler = LocalPublisher {
            user_key: key.public_key().clone(),
            expected: data,
        };
        let mut config = server::Config::default();
        config.keys.push(host.clone());
        let socket = TcpListener::bind("127.0.0.1:0").await?;
        let port = socket.local_addr()?.port();
        let task = tokio::spawn(async move {
            let (stream, _) = socket.accept().await.unwrap();
            let session = server::run_stream(Arc::new(config), stream, handler)
                .await
                .unwrap();
            let _ = session.await;
        });
        let url = timeout(
            Duration::from_secs(10),
            upload(file, "127.0.0.1", port, dir),
        )
        .await??;
        assert_eq!(url, "https://example.invalid/video.gif");
        task.abort();
        let mut verifier = Host {
            name: "127.0.0.1".into(),
            port,
            known: dir.join("known_hosts"),
        };
        let public = |k: &keys::PrivateKey| PublicKeyOrCertificate::PublicKey {
            key: k.public_key().clone(),
            hash_alg: None,
        };
        assert!(verifier.check_server_key(&public(&host)).await?);
        assert!(verifier.check_server_key(&public(&key)).await.is_err());
        Ok(())
    }
}
