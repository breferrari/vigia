//! The directory of the process listening on a session's socket.
//!
//! The socket names the process, so no pid is kept and none can be reused. The
//! connection sends nothing and is closed at once. It is made wherever sessions
//! are listed, so it must not wait.

use std::path::PathBuf;

use vigia_core::Directories;

/// Where each session's process is, as this platform can tell it.
#[must_use]
pub fn directories() -> Directories {
    Directories::new(directory_of)
}

/// The directory of the process listening on `socket`, or `None` where nothing
/// answers or the platform cannot say.
#[must_use]
pub fn directory_of(socket: &str) -> Option<PathBuf> {
    read(socket)
}

std::cfg_select! {
    target_os = "linux" => {
        fn read(socket: &str) -> Option<PathBuf> {
            use rustix::net::{
                AddressFamily, SocketAddrUnix, SocketFlags, SocketType, connect, socket_with,
                sockopt::socket_peercred,
            };

            // Not std's connect, which waits while the listener's queue is full.
            let flags = SocketFlags::NONBLOCK | SocketFlags::CLOEXEC;
            let stream = socket_with(AddressFamily::UNIX, SocketType::STREAM, flags, None).ok()?;
            connect(&stream, &SocketAddrUnix::new(socket).ok()?).ok()?;
            let pid = socket_peercred(&stream).ok()?.pid;
            std::fs::read_link(format!("/proc/{}/cwd", pid.as_raw_nonzero())).ok()
        }
    }
    target_os = "macos" => {
        #[expect(unsafe_code, reason = "a libc call")]
        fn read(socket: &str) -> Option<PathBuf> {
            use std::os::fd::AsRawFd as _;
            use std::os::unix::ffi::OsStringExt as _;

            // A full queue refuses here rather than waiting, as on every BSD.
            let stream = std::os::unix::net::UnixStream::connect(socket).ok()?;

            let mut pid: libc::pid_t = 0;
            let mut len = size_of::<libc::pid_t>() as libc::socklen_t;
            // SAFETY: the descriptor is open for as long as `stream` lives, past the
            // call. `pid` and `len` are live locals, and `len` is the size of `pid`,
            // so the call cannot write past it. Nothing is retained.
            let got = unsafe {
                libc::getsockopt(
                    stream.as_raw_fd(),
                    libc::SOL_LOCAL,
                    libc::LOCAL_PEERPID,
                    (&raw mut pid).cast(),
                    &raw mut len,
                )
            };
            if got != 0 || pid <= 0 {
                return None;
            }

            let mut info = std::mem::MaybeUninit::<libc::proc_vnodepathinfo>::zeroed();
            let size = size_of::<libc::proc_vnodepathinfo>() as libc::c_int;
            // SAFETY: `proc_pidinfo` writes at most `size` bytes into the buffer,
            // which is a live local of exactly that size. A pid that is gone or is
            // another user's makes it return short. Nothing is retained.
            let written = unsafe {
                libc::proc_pidinfo(
                    pid,
                    libc::PROC_PIDVNODEPATHINFO,
                    0,
                    info.as_mut_ptr().cast(),
                    size,
                )
            };
            if written != size {
                return None;
            }
            // SAFETY: the call filled the whole struct, and the struct is integers
            // and bytes, for which every value is valid.
            let info = unsafe { info.assume_init() };
            let path: Vec<u8> = info
                .pvi_cdir
                .vip_path
                .as_flattened()
                .iter()
                .map(|c| c.cast_unsigned())
                .take_while(|byte| *byte != 0)
                .collect();
            (!path.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_vec(path)))
        }
    }
    _ => {
        fn read(_: &str) -> Option<PathBuf> {
            None
        }
    }
}
