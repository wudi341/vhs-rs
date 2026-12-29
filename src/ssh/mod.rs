//! SSH is isolated behind a feature so local-only builds need no SSH stack.
use anyhow::{Result, ensure};
use std::path::Path;

#[cfg(feature = "ssh")]
mod client;
#[cfg(feature = "ssh")]
mod server;

#[cfg(feature = "ssh")]
fn identity(path: &Path) -> Result<russh::keys::PrivateKey> {
    use anyhow::Context;
    use russh::keys::{Algorithm, PrivateKey, load_secret_key, ssh_key::LineEnding};
    use std::{fs, io::Write};
    if !path.exists() {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519)?;
        tmp.write_all(key.to_openssh(LineEnding::LF)?.as_bytes())?;
        match tmp.persist_noclobber(path) {
            Ok(_) => return Ok(key),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
    }
    load_secret_key(path, None).with_context(|| format!("cannot load SSH key {}", path.display()))
}

#[cfg(feature = "ssh")]
fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?)
}

pub fn publish(path: &Path, quiet: bool) -> Result<()> {
    ensure!(
        path.extension().is_some_and(|ext| ext == "gif"),
        "must pass a GIF file"
    );
    #[cfg(feature = "ssh")]
    {
        use std::io::{IsTerminal, Read};
        let mut header = [0; 6];
        std::fs::File::open(path)?.read_exact(&mut header)?;
        ensure!(
            &header == b"GIF89a" || &header == b"GIF87a",
            "invalid GIF file"
        );
        let url = runtime()?.block_on(client::publish(path))?;
        if !quiet && std::io::stdout().is_terminal() {
            eprintln!(
                "Share with Markdown\n  ![Made with VHS]({url})\nOr HTML\n  <img src=\"{url}\" alt=\"Made with VHS\">"
            );
        }
        println!("{url}");
        Ok(())
    }
    #[cfg(not(feature = "ssh"))]
    {
        let _ = quiet;
        anyhow::bail!("publishing requires a build with --features ssh")
    }
}

pub fn serve(quiet: bool) -> Result<()> {
    #[cfg(feature = "ssh")]
    {
        server::serve(quiet)
    }
    #[cfg(not(feature = "ssh"))]
    {
        let _ = quiet;
        anyhow::bail!("serving requires a build with --features ssh")
    }
}
