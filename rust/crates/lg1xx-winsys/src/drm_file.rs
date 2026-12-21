use core::ffi::{c_int, c_long};
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd};
use std::sync::{Arc, Mutex, Weak};

use crate::device::{HandleTable, fcntl, lock};

// Linux v6.10 include/uapi/linux/fcntl.h and include/uapi/linux/kcmp.h.
const F_DUPFD_QUERY: c_int = 1027;
const KCMP_FILE: c_long = 0;
// Linux v6.6 arch/x86/entry/syscalls/syscall_64.tbl and include/uapi/asm-generic/unistd.h.
#[cfg(target_arch = "x86_64")]
const SYS_KCMP: c_long = 312;
#[cfg(target_arch = "loongarch64")]
const SYS_KCMP: c_long = 272;

// SAFETY: This matches the libc declaration in unistd.h.
unsafe extern "C" {
    fn syscall(number: c_long, ...) -> c_long;
}

fn query(a: BorrowedFd<'_>, b: BorrowedFd<'_>) -> io::Result<bool> {
    // SAFETY: Linux v6.10 fs/fcntl.c takes another live fd as the integer argument.
    let result = unsafe { fcntl(a.as_raw_fd(), F_DUPFD_QUERY, b.as_raw_fd()) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result == 1)
    }
}

fn kcmp(a: BorrowedFd<'_>, b: BorrowedFd<'_>) -> io::Result<bool> {
    let pid = c_long::from(std::process::id());
    let first = c_long::from(a.as_raw_fd());
    let second = c_long::from(b.as_raw_fd());
    // SAFETY: Linux v6.6 kernel/kcmp.c takes two pids, KCMP_FILE and two live fd indices.
    let result = unsafe { syscall(SYS_KCMP, pid, pid, KCMP_FILE, first, second) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result == 0)
    }
}

fn same_file(a: BorrowedFd<'_>, b: BorrowedFd<'_>) -> io::Result<bool> {
    compare_file(a, b, query, kcmp)
}

fn compare_file(
    a: BorrowedFd<'_>,
    b: BorrowedFd<'_>,
    query: fn(BorrowedFd<'_>, BorrowedFd<'_>) -> io::Result<bool>,
    kcmp: fn(BorrowedFd<'_>, BorrowedFd<'_>) -> io::Result<bool>,
) -> io::Result<bool> {
    query(a, b)
        .or_else(|_| kcmp(a, b))
        .or_else(|error| distinct_nodes(a, b, error))
}

fn distinct_nodes(a: BorrowedFd<'_>, b: BorrowedFd<'_>, error: io::Error) -> io::Result<bool> {
    let first = rustix::fs::fstat(a)?;
    let second = rustix::fs::fstat(b)?;
    if first.st_dev != second.st_dev || first.st_ino != second.st_ino {
        Ok(false)
    } else {
        Err(error)
    }
}

struct Entry {
    fd: Weak<OwnedFd>,
    handles: Weak<HandleTable>,
}

pub(crate) fn handles(fd: &Arc<OwnedFd>) -> io::Result<Arc<HandleTable>> {
    static FILES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    register(&mut lock(&FILES), fd, same_file)
}

fn register(
    files: &mut Vec<Entry>,
    fd: &Arc<OwnedFd>,
    compare: impl Fn(BorrowedFd<'_>, BorrowedFd<'_>) -> io::Result<bool>,
) -> io::Result<Arc<HandleTable>> {
    let mut found = Ok(None);
    files.retain(|entry| {
        let (Some(other), Some(table)) = (entry.fd.upgrade(), entry.handles.upgrade()) else {
            return false;
        };
        if !matches!(found, Ok(Some(_))) {
            match compare(fd.as_fd(), other.as_fd()) {
                Ok(true) => found = Ok(Some(table)),
                Ok(false) => {}
                Err(error) => found = Err(error),
            }
        }
        true
    });
    let table = found?.unwrap_or_default();
    files.push(Entry {
        fd: Arc::downgrade(fd),
        handles: Arc::downgrade(&table),
    });
    Ok(table)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::Device;

    fn open(path: &str) -> Arc<OwnedFd> {
        Arc::new(std::fs::File::open(path).unwrap().into())
    }

    #[test]
    fn linux_header_values() {
        assert_eq!(F_DUPFD_QUERY, 1027);
        assert_eq!(KCMP_FILE, 0);
        #[cfg(target_arch = "x86_64")]
        assert_eq!(SYS_KCMP, 312);
        #[cfg(target_arch = "loongarch64")]
        assert_eq!(SYS_KCMP, 272);
    }

    #[test]
    #[cfg_attr(miri, ignore = "requires Linux file identity checks")]
    fn compare_open_descriptions() {
        let fd = open("/dev/null");
        let dup = fd.try_clone().unwrap();
        let independent = open("/dev/null");
        let a = fd.as_fd();
        for (b, expected) in [(dup.as_fd(), true), (independent.as_fd(), false)] {
            if let Ok(same) = query(a, b) {
                assert_eq!(same, expected);
            }
            if let Ok(same) = kcmp(a, b) {
                assert_eq!(same, expected);
            }
            assert_eq!(same_file(a, b).unwrap(), expected);
        }
    }

    #[test]
    #[cfg_attr(miri, ignore = "requires Linux file identity checks")]
    fn stat_can_only_prove_distinct_nodes() {
        let fd = open("/dev/null");
        let unavailable =
            |_: BorrowedFd<'_>, _: BorrowedFd<'_>| Err(io::ErrorKind::Unsupported.into());
        let compare = |other| compare_file(fd.as_fd(), other, unavailable, unavailable);
        let dup = fd.try_clone().unwrap();
        let independent = open("/dev/null");
        let zero = open("/dev/zero");
        for other in [dup.as_fd(), independent.as_fd()] {
            assert_eq!(
                compare(other).unwrap_err().kind(),
                io::ErrorKind::Unsupported
            );
        }
        assert!(!compare(zero.as_fd()).unwrap());
    }

    #[test]
    #[cfg_attr(miri, ignore = "requires Linux file identity checks")]
    fn registry_requires_a_definite_answer() {
        let mut files = Vec::new();
        let first = open("/dev/null");
        let second = open("/dev/null");
        let original = register(&mut files, &first, |_, _| panic!("first open")).unwrap();
        let unknown = |_: BorrowedFd<'_>, _: BorrowedFd<'_>| Err(io::ErrorKind::Unsupported.into());
        assert!(register(&mut files, &second, unknown).is_err());
        assert_eq!(files.len(), 1);
        let separate = register(&mut files, &second, same_file).unwrap();
        assert!(!Arc::ptr_eq(&original, &separate));
        let dup = Arc::new(second.try_clone().unwrap());
        let shared = register(&mut files, &dup, |a, b| {
            if b.as_raw_fd() == first.as_raw_fd() {
                unknown(a, b)
            } else {
                same_file(a, b)
            }
        })
        .unwrap();
        assert!(Arc::ptr_eq(&shared, &separate));
    }

    #[test]
    #[cfg_attr(miri, ignore = "requires Linux file identity checks")]
    fn registry_tracks_each_live_duplicate() {
        let mut files = Vec::new();
        let first = open("/dev/null");
        let second = Arc::new(first.try_clone().unwrap());
        let third = Arc::new(first.try_clone().unwrap());
        let original = register(&mut files, &first, same_file).unwrap();
        let shared = register(&mut files, &second, same_file).unwrap();
        assert!(Arc::ptr_eq(&original, &shared));
        drop(first);
        drop(original);
        assert!(files[0].fd.upgrade().is_none());
        let next = register(&mut files, &third, same_file).unwrap();
        assert!(Arc::ptr_eq(&next, &shared));
        assert_eq!(files.len(), 2);
    }

    #[test]
    #[cfg_attr(miri, ignore = "requires Linux file identity checks")]
    fn concurrent_devices_share_only_one_open_description() {
        let fd = open("/dev/null");
        let (first, second) = std::thread::scope(|scope| {
            let thread = scope.spawn(|| Device::new(&fd).unwrap());
            let second = Device::new(&fd).unwrap();
            (thread.join().unwrap(), second)
        });
        assert_ne!(first.fd(), second.fd());
        assert!(Arc::ptr_eq(&first.handles, &second.handles));
        let independent = Device::new(open("/dev/null")).unwrap();
        assert!(!Arc::ptr_eq(&first.handles, &independent.handles));
    }
}
