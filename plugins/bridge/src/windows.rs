//! Page-file backed section and two auto-reset events. Each session gets
//! a fresh 128-bit local name. Never open a pre-existing object as a creator.
use crate::{invalid, wire::BYTES};
use std::{
    ffi::CString,
    io,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::Path,
    process::{Child, Command, Stdio},
    ptr,
    sync::atomic::AtomicU32,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{JobObjects::*, Memory::*, Threading::*},
};

struct View(MEMORY_MAPPED_VIEW_ADDRESS);
// SAFETY: the view is not thread-affine. Only aligned atomic words are
// exposed and the sole owner unmaps them after all borrows expire.
unsafe impl Send for View {}
impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: this is the one successful mapping owned by View.
        unsafe {
            UnmapViewOfFile(self.0);
        }
    }
}

pub(crate) struct Channel {
    view: View,
    _section: OwnedHandle,
    signal: OwnedHandle,
    receive: OwnedHandle,
    parent: Option<OwnedHandle>,
    job: Option<OwnedHandle>,
    deadline: Option<OwnedHandle>,
}

fn owned(handle: HANDLE, create: bool) -> io::Result<OwnedHandle> {
    // SAFETY: inspect thread-local last error immediately after the Win32 call.
    let error = unsafe { GetLastError() };
    if handle.is_null() {
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    // SAFETY: all callers transfer exactly one successful, closable handle.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    if create && error == ERROR_ALREADY_EXISTS {
        return Err(invalid("IPC name collision"));
    }
    Ok(handle)
}

impl Channel {
    pub fn open(key: &str, parent: Option<u32>) -> io::Result<Self> {
        let create = parent.is_none();
        let name =
            |part: &str| CString::new(format!("Local\\alujo-{key}-{part}")).expect("hex nonce");
        let section = name("map");
        // SAFETY: names outlive calls. Open only a fixed-size local mapping.
        // Keep the section handle open so the child can resolve the name.
        unsafe {
            let map = owned(
                if create {
                    CreateFileMappingA(
                        INVALID_HANDLE_VALUE,
                        ptr::null(),
                        PAGE_READWRITE,
                        0,
                        BYTES as u32,
                        section.as_ptr().cast(),
                    )
                } else {
                    OpenFileMappingA(FILE_MAP_ALL_ACCESS, 0, section.as_ptr().cast())
                },
                create,
            )?;
            let addr = MapViewOfFile(map.as_raw_handle(), FILE_MAP_ALL_ACCESS, 0, 0, BYTES);
            if addr.Value.is_null() {
                return Err(io::Error::last_os_error());
            }
            let view = View(addr);
            let event = |part: &str| {
                let id = name(part);
                owned(
                    if create {
                        CreateEventA(ptr::null(), 0, 0, id.as_ptr().cast())
                    } else {
                        OpenEventA(
                            EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
                            0,
                            id.as_ptr().cast(),
                        )
                    },
                    create,
                )
            };
            let parent = parent
                .map(|pid| owned(OpenProcess(PROCESS_SYNCHRONIZE, 0, pid), false))
                .transpose()?;
            Ok(Self {
                view,
                _section: map,
                job: None,
                // One private auto-reset timer per supervisor. Older Windows
                // versions can lack high-resolution timers. Keep the bounded
                // event wait as a fallback without changing system resolution.
                deadline: if create {
                    owned(
                        CreateWaitableTimerExW(
                            ptr::null(),
                            ptr::null(),
                            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                            TIMER_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
                        ),
                        false,
                    )
                    .ok()
                } else {
                    None
                },
                signal: event(if create { "request" } else { "reply" })?,
                receive: event(if create { "reply" } else { "request" })?,
                parent,
            })
        }
    }
    pub fn launch(&mut self, exe: &Path, key: &str) -> io::Result<Child> {
        // The child waits for our first signal before loading code. Closing
        // our private job handle also reaps a stuck helper on engine death.
        // SAFETY: an unnamed, non-inheritable job only for this launch.
        let job = unsafe {
            let job = owned(CreateJobObjectW(ptr::null(), ptr::null()), false)?;
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                ptr::from_ref(&limits).cast(),
                size_of_val(&limits) as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            job
        };
        let mut child = Command::new(exe)
            .arg("--session")
            .arg(key)
            .arg(std::process::id().to_string())
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        // SAFETY: only the child returned by this invocation is enrolled.
        if unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) } == 0 {
            let error = io::Error::last_os_error();
            let _ = child.kill();
            let _ = child.wait();
            return Err(error);
        }
        self.job = Some(job);
        Ok(child)
    }
    pub fn word(&self, index: usize) -> &AtomicU32 {
        assert!(index < BYTES / 4);
        // SAFETY: the OS aligns the entire BYTES view to a page boundary.
        // Both peers use only atomic u32 accesses to this live area.
        unsafe { &*self.view.0.Value.cast::<AtomicU32>().add(index) }
    }
    pub fn notify(&self) -> io::Result<()> {
        // SAFETY: signal is an owned event handle.
        if unsafe { SetEvent(self.signal.as_raw_handle()) } == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
    pub fn wait(&self, child: Option<&Child>, timeout: Duration) -> io::Result<bool> {
        let peer = if let Some(c) = child {
            c.as_raw_handle()
        } else {
            self.parent
                .as_ref()
                .ok_or_else(|| invalid("no parent"))?
                .as_raw_handle()
        };
        self.wait_peer(peer, timeout)
    }
    fn wait_peer(&self, peer: HANDLE, timeout: Duration) -> io::Result<bool> {
        let mut handles = [self.receive.as_raw_handle(), peer, ptr::null_mut()];
        let ms = timeout
            .as_nanos()
            .div_ceil(1_000_000)
            .min(u128::from(u32::MAX - 1));
        // A millisecond wait can occupy a whole scheduler tick. Arm only for
        // short waits. A zero timeout must remain a nonblocking stale poll.
        let mut count = 2;
        if !timeout.is_zero()
            && timeout <= Duration::from_millis(100)
            && let Some(timer) = &self.deadline
        {
            let due = -(timeout.as_nanos().div_ceil(100) as i64);
            handles[2] = timer.as_raw_handle();
            // SAFETY: negative relative time in 100 ns units, no APC, no repeat.
            if unsafe { SetWaitableTimer(handles[2], &due, 0, None, ptr::null(), 0) } != 0 {
                count = 3;
            }
        }
        // SAFETY: all handles remain live. The original timeout also bounds
        // the fallback. A consumed reply must win a simultaneous timer signal.
        let result = unsafe { WaitForMultipleObjects(count, handles.as_ptr(), 0, ms as u32) };
        if result == WAIT_FAILED {
            return Err(io::Error::last_os_error());
        }
        if count == 3 && result != WAIT_OBJECT_0 + 2 {
            // SAFETY: this single-owner channel has no concurrent wait.
            unsafe {
                CancelWaitableTimer(handles[2]);
            }
        }
        match result {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            x if count == 3 && x == WAIT_OBJECT_0 + 2 => Ok(false),
            _ => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
}

#[cfg(test)]
#[allow(clippy::disallowed_types, clippy::disallowed_methods)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn pair() -> (Channel, Channel) {
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).unwrap();
        let key = format!("{:032x}", u128::from_le_bytes(nonce));
        let supervisor = Channel::open(&key, None).unwrap();
        let child = Channel::open(&key, Some(std::process::id())).unwrap();
        (supervisor, child)
    }

    #[test]
    fn timeout_poll_rearm_and_fallback() {
        let (mut supervisor, child) = pair();
        let peer = child.parent.as_ref().unwrap().as_raw_handle();
        for _ in 0..2 {
            let wait = |ms| {
                supervisor
                    .wait_peer(peer, Duration::from_millis(ms))
                    .unwrap()
            };
            assert!(!wait(1));
            child.notify().unwrap();
            assert!(wait(30));
            assert!(!wait(0));
            child.notify().unwrap();
            assert!(wait(0));
            assert!(!wait(2));
            supervisor.deadline = None;
        }
    }

    #[test]
    #[ignore = "wall-clock comparison of Windows reply wait timeouts"]
    fn measure_reply_timeout() {
        let (mut supervisor, child) = pair();
        let peer = child.parent.as_ref().unwrap().as_raw_handle();
        let timer = supervisor
            .deadline
            .take()
            .expect("high-resolution timer unavailable");
        for mode in [None, Some(timer)] {
            supervisor.deadline = mode;
            for ms in [1, 3, 10, 40] {
                let mut samples = [0; 51];
                for us in &mut samples {
                    let start = Instant::now();
                    assert!(
                        !supervisor
                            .wait_peer(peer, Duration::from_millis(ms))
                            .unwrap()
                    );
                    *us = start.elapsed().as_micros();
                }
                samples.sort_unstable();
                println!(
                    "timer={},budget_ms={ms},min_us={},median_us={},max_us={}",
                    supervisor.deadline.is_some(),
                    samples[0],
                    samples[25],
                    samples[50]
                );
            }
        }
    }
}
