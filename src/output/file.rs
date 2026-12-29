use std::fs::{self, File};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use tempfile::NamedTempFile;

/// Write beside the destination, so a failed encoder never truncates a valid output.
pub struct Staged {
    destination: PathBuf,
    tmp: NamedTempFile,
}

impl Staged {
    pub fn new(path: &Path) -> Result<Self> {
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
        let tmp = NamedTempFile::new_in(parent)
            .with_context(|| format!("cannot write {}", path.display()))?;
        Ok(Self {
            destination: path.to_owned(),
            tmp,
        })
    }

    pub fn file(&self) -> Result<File> {
        Ok(self.tmp.as_file().try_clone()?)
    }

    pub fn temp_path(&self) -> &Path {
        self.tmp.path()
    }

    pub fn commit(self) -> Result<()> {
        self.tmp
            .persist(&self.destination)
            .with_context(|| format!("cannot save {}", self.destination.display()))?;
        Ok(())
    }
}
