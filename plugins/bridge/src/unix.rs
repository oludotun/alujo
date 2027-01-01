//! POSIX shared memory with a private inherited Unix socket for signals.
//! Unlink the shared name and close the descriptors before loading plugins.
use crate::{invalid, wire::BYTES};
// Darwin reports POSIX shared memory length rounded to pages. Request an
// exact multiple of both 4 KiB and 16 KiB on Apple hosts so both peers
// can keep the strict size check. The wire layout excludes the padding.
#[cfg(target_vendor = "apple")]
const OBJECT_BYTES: usize = BYTES.next_multiple_of(16 * 1024);
#[cfg(not(target_vendor = "apple"))]
const OBJECT_BYTES: usize = BYTES;
use std::{
    ffi::CString,
    io::{self, Read, Write},
    os::{
        fd::{AsFd, AsRawFd, FromRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    path::Path,
    process::{Child, Command, Stdio},
    ptr,
    sync::atomic::AtomicU32,
    time::Duration,
};

struct Name(CString);
impl Drop for Name {
    fn drop(&mut self) {
        // SAFETY: valid NUL-terminated name. The other peer may have unlinked first.
        unsafe {
            libc::shm_unlink(self.0.as_ptr());
        }
    }
}
pub(crate) struct Channel {
    base: *mut libc::c_void,
    socket: UnixStream,
    other: Option<UnixStream>,
    _name: Option<Name>,
}
// SAFETY: the mapping transfers with its owner and is accessed only via
// aligned atomic words. No thread affinity is required for the socket.
unsafe impl Send for Channel {}
impl Drop for Channel {
    fn drop(&mut self) {
        // SAFETY: the last owner releases the single successful mapping.
        unsafe {
            libc::munmap(self.base, BYTES);
        }
    }
}

impl Channel {
    pub fn open(key: &str, parent: Option<u32>) -> io::Result<Self> {
        let create = parent.is_none();
        // Keep well below Darwin's 31-byte POSIX shm name limit.
        let id = CString::new(format!("/alj-{}", &key[..24])).expect("hex nonce");
        let (socket, other) = if create {
            let (a, b) = UnixStream::pair()?;
            (a, Some(b))
        } else {
            let s = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
            let null = std::fs::File::open("/dev/null")?;
            // SAFETY: startup is single threaded and the socket was duplicated.
            if unsafe { libc::dup2(null.as_raw_fd(), 0) } < 0 {
                return Err(io::Error::last_os_error());
            }
            (s, None)
        };
        socket.set_nonblocking(true)?;
        let flags = if create {
            libc::O_RDWR | libc::O_CREAT | libc::O_EXCL
        } else {
            libc::O_RDWR
        };
        // SAFETY: names and stat outputs are valid for these calls. Only the
        // creator sizes the object. No file descriptor escapes initialization.
        unsafe {
            let fd = libc::shm_open(id.as_ptr(), flags, 0o600);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let file = std::fs::File::from_raw_fd(fd);
            let name = Name(id);
            if create {
                file.set_len(OBJECT_BYTES as u64)?;
            }
            if file.metadata()?.len() != OBJECT_BYTES as u64 {
                return Err(invalid("invalid mapping size"));
            }
            let base = libc::mmap(
                ptr::null_mut(),
                BYTES,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                0,
            );
            if base == libc::MAP_FAILED {
                return Err(io::Error::last_os_error());
            }
            Ok(Self {
                base,
                socket,
                other,
                _name: create.then_some(name),
            })
        }
    }
    pub fn launch(&mut self, exe: &Path, key: &str) -> io::Result<Child> {
        let remote = self
            .other
            .take()
            .ok_or_else(|| invalid("socket already taken"))?;
        Command::new(exe)
            .arg("--session")
            .arg(key)
            .arg(std::process::id().to_string())
            .stdin(Stdio::from(OwnedFd::from(remote)))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
    }
    pub fn word(&self, index: usize) -> &AtomicU32 {
        assert!(index < BYTES / 4);
        // SAFETY: the fixed-size mapping is page-aligned and only accessed as atomic words.
        unsafe { &*self.base.cast::<AtomicU32>().add(index) }
    }
    pub fn notify(&self) -> io::Result<()> {
        (&self.socket).write_all(&[1])
    }
    pub fn wait(&self, _child: Option<&Child>, timeout: Duration) -> io::Result<bool> {
        let mut fd = libc::pollfd {
            fd: self.socket.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = timeout.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128);
        // SAFETY: single writable pollfd for the lifetime of the socket.
        match unsafe { libc::poll(&mut fd, 1, ms as i32) } {
            -1 => Err(io::Error::last_os_error()),
            0 => Ok(false),
            _ => {
                let mut b = [0];
                (&self.socket).read_exact(&mut b)?;
                if b != [1] {
                    return Err(invalid("invalid signal"));
                }
                Ok(true)
            }
        }
    }
}
