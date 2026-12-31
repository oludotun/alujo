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
        let handles = [self.receive.as_raw_handle(), peer];
        let ms = timeout
            .as_nanos()
            .div_ceil(1_000_000)
            .min(u128::from(u32::MAX - 1));
        // SAFETY: event and process handles stay open through the call.
        match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, ms as u32) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            WAIT_FAILED => Err(io::Error::last_os_error()),
            _ => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
}
