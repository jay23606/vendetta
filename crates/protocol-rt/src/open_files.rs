//! How many files a process may have open.

/// The open-files limit raised to its hard limit: a soft one starts at 256 on macOS and
/// 1024 on Linux, too few for a burst of connections. Children inherit it.
pub fn raise_open_files() {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: getrlimit writes one rlimit into `limit`; setrlimit reads it.
    unsafe {
        if libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) == 0 && limit.rlim_cur < ceiling(&limit)
        {
            limit.rlim_cur = ceiling(&limit);
            if libc::setrlimit(libc::RLIMIT_NOFILE, &limit) != 0 {
                eprintln!(
                    "Could not raise the open-files limit: {}",
                    std::io::Error::last_os_error()
                );
            }
        }
    }
}

/// The highest soft limit: the hard one, which on macOS is at most
/// `OPEN_MAX` (`<sys/syslimits.h>`), since it refuses an unlimited one.
fn ceiling(limit: &libc::rlimit) -> libc::rlim_t {
    #[cfg(target_os = "macos")]
    return limit.rlim_max.min(10_240);
    #[cfg(not(target_os = "macos"))]
    limit.rlim_max
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_low_limit_is_raised_to_the_highest_allowed() {
        // nextest runs each test in its own process: the limit is this test's alone.
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: getrlimit writes one rlimit into `limit`; setrlimit reads it.
        unsafe {
            assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit), 0);
            limit.rlim_cur = 64;
            assert_eq!(libc::setrlimit(libc::RLIMIT_NOFILE, &limit), 0);
            raise_open_files();
            assert_eq!(libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit), 0);
        }
        assert_eq!(limit.rlim_cur, ceiling(&limit));
        assert!(limit.rlim_cur > 64);
    }
}
