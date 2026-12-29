//! A standalone window can live in another process and hold previews or
//! pending catalog reads. Require a single workspace for destructive edits.
use std::{fs::File, io, path::Path, sync::Arc};

pub(super) struct Reader {
    file: File,
    gate: File,
}

pub(super) struct Exclusive(Arc<Reader>);

impl Reader {
    pub(super) fn open(home: &Path) -> io::Result<Arc<Self>> {
        let dir = home.join("session-locks");
        jcode_base::storage::ensure_dir(&dir).map_err(io::Error::other)?;
        if !dir.symlink_metadata()?.is_dir() {
            return Err(io::Error::other("Invalid session lock directory"));
        }
        let open = |name: &str| {
            File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(dir.join(name))
        };
        let file = open("desktop-readers.lock")?;
        let gate = open("desktop-upgrade.lock")?;
        file.lock_shared()?;
        Ok(Arc::new(Self { file, gate }))
    }

    pub(super) fn exclusive(self: &Arc<Self>) -> io::Result<Exclusive> {
        // Serialize upgrades so two readers cannot both drop their shared
        // locks and incorrectly conclude that the other window is closed.
        self.gate.try_lock().map_err(io::Error::from)?;
        self.file.unlock()?;
        if let Err(error) = self.file.try_lock() {
            self.file.lock_shared()?;
            self.gate.unlock()?;
            return Err(error.into());
        }
        Ok(Exclusive(self.clone()))
    }
}

impl Drop for Exclusive {
    fn drop(&mut self) {
        let _ = self.0.file.unlock();
        let _ = self.0.file.lock_shared();
        let _ = self.0.gate.unlock();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn another_window_blocks_delete_until_closed() {
        let home = tempfile::tempdir().unwrap();
        let first = Reader::open(home.path()).unwrap();
        let second = Reader::open(home.path()).unwrap();
        assert!(first.exclusive().is_err());
        assert!(second.exclusive().is_err());
        drop(second);
        let guard = first.exclusive().unwrap();
        drop(guard);
        assert!(first.exclusive().is_ok());
    }
}
