//! Unix calls not already covered by `jcode-sys`.

use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

fn c_path(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes())
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "path contains a NUL byte"))
}

fn check(rc: libc::c_int) -> io::Result<()> {
    if rc == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Effective group id of this process.
pub fn getegid() -> u32 {
    // SAFETY: getegid takes no arguments, always succeeds, and touches no memory.
    unsafe { libc::getegid() }
}

/// Whether the effective user may write `path` (`access(W_OK)`).
pub fn access_writable(path: &Path) -> bool {
    let Ok(path) = c_path(path) else {
        return false;
    };
    // SAFETY: path is NUL-terminated and outlives the call.
    unsafe { libc::access(path.as_ptr(), libc::W_OK) == 0 }
}

/// Create a FIFO at `path` with `mode`.
pub fn mkfifo(path: &Path, mode: u32) -> io::Result<()> {
    let path = c_path(path)?;
    // SAFETY: path is NUL-terminated and outlives the call.
    check(unsafe { libc::mkfifo(path.as_ptr(), mode as libc::mode_t) })
}

/// Rename `from` to `to`, failing instead of replacing an existing `to`.
#[cfg(target_os = "linux")]
pub fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    let from = c_path(from)?;
    let to = c_path(to)?;
    // SAFETY: both paths are NUL-terminated and outlive the call.
    check(unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writable_and_fifo() {
        let dir = tempfile::tempdir().unwrap();
        assert!(access_writable(dir.path()));
        assert!(!access_writable(&dir.path().join("missing")));
        let fifo = dir.path().join("fifo");
        mkfifo(&fifo, 0o600).unwrap();
        use std::os::unix::fs::FileTypeExt;
        assert!(std::fs::metadata(&fifo).unwrap().file_type().is_fifo());
        assert!(mkfifo(&fifo, 0o600).is_err());
        assert_eq!(getegid(), std::fs::metadata(dir.path()).map(|_| getegid()).unwrap());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn rename_noreplace_refuses_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();
        assert!(rename_noreplace(&a, &b).is_err());
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "b");
        std::fs::remove_file(&b).unwrap();
        rename_noreplace(&a, &b).unwrap();
        assert_eq!(std::fs::read_to_string(&b).unwrap(), "a");
    }
}
