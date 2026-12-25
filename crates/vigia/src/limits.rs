//! The process's own limits, raised where the platform's default is too low.

/// Raise the soft limit on open files to the most this process may have, on
/// macOS, where launchd starts it at 256. Call before any watcher exists: notify
/// refuses a new `FSEvents` root past a twelfth of the soft limit.
pub fn raise_open_files() {
    raise();
}

std::cfg_select! {
    target_os = "macos" => {
        #[expect(unsafe_code, reason = "a libc call")]
        fn raise() {
            let Some(most) = files_per_process() else {
                return;
            };
            let mut limit = libc::rlimit { rlim_cur: 0, rlim_max: 0 };
            // SAFETY: `getrlimit` fills the `rlimit` it is given, and the pointer is
            // to a live local of that type.
            if unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &raw mut limit) } != 0 {
                return;
            }
            // macOS refuses a soft limit above `kern.maxfilesperproc`, even under an
            // unlimited hard one.
            let wanted = limit.rlim_max.min(most);
            if wanted <= limit.rlim_cur {
                return;
            }
            limit.rlim_cur = wanted;
            // SAFETY: the pointer is to a live, initialised `rlimit`, read and not kept.
            let _ = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &raw const limit) };
        }

        /// `kern.maxfilesperproc`, the most files one process may hold open.
        #[expect(unsafe_code, reason = "a libc call")]
        fn files_per_process() -> Option<libc::rlim_t> {
            let mut most: libc::c_int = 0;
            let mut size = size_of::<libc::c_int>();
            // SAFETY: the name is a NUL-terminated literal, and `most` is a live
            // `c_int` whose size is passed in `size`, which the call may only lower.
            // No new value is set, so the last two arguments are null and zero.
            let failed = unsafe {
                libc::sysctlbyname(
                    c"kern.maxfilesperproc".as_ptr(),
                    (&raw mut most).cast(),
                    &raw mut size,
                    std::ptr::null_mut(),
                    0,
                )
            };
            (failed == 0 && most > 0).then_some(most as libc::rlim_t)
        }
    }
    _ => {
        fn raise() {}
    }
}
