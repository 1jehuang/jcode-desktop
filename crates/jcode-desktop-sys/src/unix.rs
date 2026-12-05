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

/// Run `setsid()` in a spawned child, so it survives this process exiting
/// and owns a fresh process group.
pub fn detach_on_spawn(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the closure runs between fork and exec and only calls setsid,
    // which is async-signal-safe and affects nothing but the child.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
}

/// Lower a spawned child's scheduling priority to `nice` before exec.
pub fn nice_on_spawn(command: &mut std::process::Command, nice: i32) {
    use std::os::unix::process::CommandExt;
    // SAFETY: the closure runs between fork and exec and only calls
    // setpriority on the child itself, which is async-signal-safe.
    unsafe {
        command.pre_exec(move || {
            libc::setpriority(libc::PRIO_PROCESS, 0, nice);
            Ok(())
        });
    }
}

/// Whether child `pid` has exited, without reaping it (`waitid` with
/// `WNOHANG | WNOWAIT`). Keeping the zombie pins the PID and process group.
#[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
pub fn child_exited_nowait(pid: u32) -> io::Result<bool> {
    // SAFETY: siginfo_t is plain data for which all-zero is a valid value.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is a valid, writable siginfo_t for the duration of the call.
    let result = unsafe {
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
        )
    };
    if result < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: waitid succeeded, so `info` is initialised; with WNOHANG and no
    // state change si_pid stays zero.
    Ok(unsafe { info.si_pid() } != 0)
}

/// `(pid, uid)` of the peer of a connected Unix socket (`SO_PEERCRED`).
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn peer_credentials(socket: impl std::os::fd::AsFd) -> io::Result<(i32, u32)> {
    use std::os::fd::AsRawFd;
    let mut peer = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut length = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: `peer` and `length` are valid and writable, and `length` holds
    // exactly the size of `peer`.
    let result = unsafe {
        libc::getsockopt(
            socket.as_fd().as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut peer as *mut libc::ucred).cast(),
            &mut length,
        )
    };
    check(result)?;
    Ok((peer.pid, peer.uid))
}

/// Set this process's transparent-huge-page opt-out flag.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn set_thp_disabled(disabled: bool) -> io::Result<()> {
    // SAFETY: PR_SET_THP_DISABLE takes integer arguments and only sets a
    // per-process mm flag.
    let rc = unsafe { libc::prctl(libc::PR_SET_THP_DISABLE, libc::c_ulong::from(disabled), 0, 0, 0) };
    check(rc)
}

/// Whether this process opted out of transparent huge pages.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn thp_disabled() -> io::Result<bool> {
    // SAFETY: PR_GET_THP_DISABLE takes no pointers and only reads a flag.
    let rc = unsafe { libc::prctl(libc::PR_GET_THP_DISABLE, 0, 0, 0, 0) };
    if rc < 0 { Err(io::Error::last_os_error()) } else { Ok(rc == 1) }
}

/// Point this process's stderr (fd 2) at `file`. The file may be dropped
/// afterwards: fd 2 keeps its own reference to the open file description.
pub fn redirect_stderr_to(file: &impl std::os::fd::AsFd) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // SAFETY: the source descriptor is borrowed and valid for the call, and
    // STDERR_FILENO is a fixed descriptor number dup2 may atomically replace.
    if unsafe { libc::dup2(file.as_fd().as_raw_fd(), libc::STDERR_FILENO) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Kernel clock ticks per second (`sysconf(_SC_CLK_TCK)`), if known.
pub fn clock_ticks_per_second() -> Option<u64> {
    // SAFETY: sysconf takes an integer name and touches no memory.
    let ticks = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    u64::try_from(ticks).ok().filter(|ticks| *ticks > 0)
}

/// This process's `(resident_size, phys_footprint)` in bytes from
/// `proc_pid_rusage(RUSAGE_INFO_V2)`, or the raw error code.
#[cfg(target_os = "macos")]
pub fn own_rusage_memory() -> Result<(u64, u64), i32> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
    // SAFETY: V2 selects exactly rusage_info_v2. libproc's historical
    // pointer-to-void-pointer signature takes the struct buffer itself, not a
    // pointer to a separately allocated pointer. Querying our own PID needs no
    // elevated privileges.
    let result = unsafe {
        libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V2,
            usage.as_mut_ptr().cast::<libc::rusage_info_t>(),
        )
    };
    if result != 0 {
        return Err(result);
    }
    // SAFETY: the successful V2 call initialised the provided buffer.
    let usage = unsafe { usage.assume_init() };
    Ok((usage.ri_resident_size, usage.ri_phys_footprint))
}

/// Cap glibc malloc arenas (`mallopt(M_ARENA_MAX, max)`). Returns whether
/// glibc accepted the value.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub fn set_malloc_arena_max(max: i32) -> bool {
    // SAFETY: mallopt takes two integers, touches no caller memory, and is
    // thread-safe in glibc (it takes the arena locks itself).
    unsafe { libc::mallopt(libc::M_ARENA_MAX, max) == 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn detached_child_leads_its_own_session() {
        let mut command = Command::new("sh");
        command.args(["-c", "ps -o sid= -p $$; echo $$"]);
        detach_on_spawn(&mut command);
        nice_on_spawn(&mut command, 5);
        let out = command.output().unwrap();
        let text = String::from_utf8(out.stdout).unwrap();
        let mut lines = text.split_whitespace();
        let (sid, pid) = (lines.next().unwrap(), lines.next().unwrap());
        assert_eq!(sid, pid);
    }

    #[cfg(any(target_os = "linux", target_os = "android", target_os = "macos"))]
    #[test]
    fn exited_child_is_seen_but_not_reaped() {
        let mut child = Command::new("true").spawn().unwrap();
        let pid = child.id();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !child_exited_nowait(pid).unwrap() {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // Still reapable: WNOWAIT left the zombie in place.
        assert!(child.wait().unwrap().success());
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn peer_credentials_are_our_own() {
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        let (pid, uid) = peer_credentials(&a).unwrap();
        assert_eq!(pid as u32, std::process::id());
        assert_eq!(uid, jcode_sys::geteuid());
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn thp_flag_round_trips() {
        let before = thp_disabled().unwrap();
        set_thp_disabled(true).unwrap();
        assert!(thp_disabled().unwrap());
        set_thp_disabled(before).unwrap();
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn arena_max_is_accepted() {
        assert!(set_malloc_arena_max(8));
    }

    #[test]
    fn clock_ticks_are_positive() {
        assert!(clock_ticks_per_second().unwrap() > 0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn own_memory_is_nonzero() {
        let (resident, footprint) = own_rusage_memory().unwrap();
        assert!(resident > 0 && footprint > 0);
    }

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
