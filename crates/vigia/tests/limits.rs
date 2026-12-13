//! The open-file limit raised at start, on macOS. Its own test binary, because
//! the test lowers the limit for the whole process first.

#![cfg(target_os = "macos")]

#[test]
fn open_files_raised() {
    let (_, hard) = soft_and_hard();
    set_soft(256);
    vigia::limits::raise_open_files();
    let most = files_per_process();
    let (soft, _) = soft_and_hard();
    assert_eq!(
        soft,
        hard.min(most),
        "the soft limit on open files is {soft} after the raise from 256, with hard {hard} \
         and kern.maxfilesperproc {most}"
    );
}

fn soft_and_hard() -> (libc::rlim_t, libc::rlim_t) {
    let mut limit = std::mem::MaybeUninit::<libc::rlimit>::uninit();
    // SAFETY: `getrlimit` fills the `rlimit` it is given, a live local.
    let failed = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, limit.as_mut_ptr()) };
    assert_eq!(failed, 0, "getrlimit failed");
    // SAFETY: `getrlimit` returned 0, so it wrote the whole struct.
    let limit = unsafe { limit.assume_init() };
    (limit.rlim_cur, limit.rlim_max)
}

fn set_soft(soft: libc::rlim_t) {
    let (_, hard) = soft_and_hard();
    let limit = libc::rlimit {
        rlim_cur: soft,
        rlim_max: hard,
    };
    // SAFETY: the pointer is to a live, initialised `rlimit`, read and not kept.
    let failed = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit) };
    assert_eq!(failed, 0, "setrlimit to {soft} failed");
}

fn files_per_process() -> libc::rlim_t {
    let mut most: libc::c_int = 0;
    let mut size = size_of::<libc::c_int>();
    // SAFETY: a NUL-terminated name and a live `c_int` whose size is in `size`.
    let failed = unsafe {
        libc::sysctlbyname(
            c"kern.maxfilesperproc".as_ptr(),
            (&raw mut most).cast(),
            &raw mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    assert_eq!(failed, 0, "kern.maxfilesperproc could not be read");
    most as libc::rlim_t
}
