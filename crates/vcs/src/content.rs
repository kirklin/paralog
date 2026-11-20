use std::path::Path;

use anyhow::{Context as _, Result};
use gix::ObjectId;

/// The bytes of blob `id`.
pub fn blob(repo: &gix::Repository, id: ObjectId) -> Result<Vec<u8>> {
    let mut blob = repo
        .find_blob(id)
        .with_context(|| format!("blob {id} can be read"))?;
    Ok(std::mem::take(&mut blob.data))
}

/// The bytes of `path` in the working tree at `root`, or `None` when the file is gone.
pub fn worktree_file(root: &Path, path: &str) -> Result<Option<Vec<u8>>> {
    let full = root.join(path);
    match std::fs::symlink_metadata(&full) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            let target = std::fs::read_link(&full)
                .with_context(|| format!("{} can be read", full.display()))?;
            Ok(Some(target.to_string_lossy().into_owned().into_bytes()))
        }
        Ok(metadata) if metadata.is_dir() => Ok(None),
        Ok(_) => {
            Ok(Some(std::fs::read(&full).with_context(|| {
                format!("{} can be read", full.display())
            })?))
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("{} can be read", full.display())),
    }
}
