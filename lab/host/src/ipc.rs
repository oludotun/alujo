//! Single writer at a time. A request transfers ownership to the child, its
//! response transfers ownership back. Hung helpers time out on the control thread.
use super::{Block, Effect};
use std::{
    ffi::CString,
    path::Path,
    process::{Child, Command},
    ptr,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{Memory::*, Threading::*},
};

struct Shared {
    map: HANDLE,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    request: HANDLE,
    reply: HANDLE,
}
impl Shared {
    fn open(key: &str, create: bool) -> Self {
        let name = |part: &str| CString::new(format!("Local\\alujo-{key}-{part}")).unwrap();
        // SAFETY: use the same fixed layout in both copies of this executable.
        // Handles are private to the process. Reject collisions when creating.
        unsafe {
            let m = name("block");
            let p = m.as_ptr().cast();
            let size = size_of::<Block>();
            let map = if create {
                CreateFileMappingA(
                    INVALID_HANDLE_VALUE,
                    ptr::null(),
                    PAGE_READWRITE,
                    0,
                    size as u32,
                    p,
                )
            } else {
                OpenFileMappingA(FILE_MAP_ALL_ACCESS, 0, p)
            };
            assert!(!map.is_null() && (!create || GetLastError() != ERROR_ALREADY_EXISTS));
            let view = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, size);
            assert!(!view.Value.is_null());
            let event = |part| {
                let s = name(part);
                let h = if create {
                    CreateEventA(ptr::null(), 0, 0, s.as_ptr().cast())
                } else {
                    OpenEventA(
                        EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
                        0,
                        s.as_ptr().cast(),
                    )
                };
                assert!(!h.is_null() && (!create || GetLastError() != ERROR_ALREADY_EXISTS));
                h
            };
            Self {
                map,
                view,
                request: event("request"),
                reply: event("reply"),
            }
        }
    }
    fn signal(&self, h: HANDLE) {
        // SAFETY: both handles remain live until drop.
        assert_ne!(unsafe { SetEvent(h) }, 0);
    }
    fn wait(&self, h: HANDLE) {
        // SAFETY: waits never run on the device callback.
        assert_eq!(unsafe { WaitForSingleObject(h, 10000) }, WAIT_OBJECT_0);
    }
    fn read(&self) -> Block {
        // SAFETY: a signalled peer will not modify the view until the next event.
        unsafe { ptr::read_volatile(self.view.Value.cast()) }
    }
    fn write(&mut self, b: Block) {
        // SAFETY: only called while this process owns the block.
        unsafe { ptr::write_volatile(self.view.Value.cast(), b) }
    }
}
impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: no references to the mapped bytes escape read/write.
        unsafe {
            UnmapViewOfFile(self.view);
            CloseHandle(self.request);
            CloseHandle(self.reply);
            CloseHandle(self.map);
        }
    }
}

pub struct Remote {
    shared: Shared,
    child: Child,
}
impl Remote {
    pub fn new(path: &Path, n: usize, count: usize) -> Self {
        let key = format!(
            "{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let shared = Shared::open(&key, true);
        let child = Command::new(std::env::current_exe().unwrap())
            .arg("child")
            .arg(key)
            .arg(path)
            .arg(n.to_string())
            .arg(count.to_string())
            .spawn()
            .unwrap();
        let remote = Self { shared, child };
        remote.shared.wait(remote.shared.reply);
        remote
    }
    pub fn id(&self) -> u32 {
        self.child.id()
    }
    pub fn interrupt(&mut self, b: Block, entered: impl FnOnce()) -> std::process::ExitStatus {
        self.shared.write(b);
        self.shared.signal(self.shared.request);
        entered();
        assert!(self.child.try_wait().unwrap().is_none());
        self.child.kill().unwrap();
        let exit = self.child.wait().unwrap();
        // SAFETY: the parent owns this event until Shared is dropped.
        assert_eq!(
            unsafe { WaitForSingleObject(self.shared.reply, 0) },
            WAIT_TIMEOUT,
            "helper returned audio before termination"
        );
        exit
    }
    pub fn kill(&mut self) {
        self.child.kill().unwrap();
        assert!(!self.child.wait().unwrap().success());
    }
}
impl Drop for Remote {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Effect for Remote {
    fn process(&mut self, b: &mut Block, _: usize) {
        self.shared.write(*b);
        self.shared.signal(self.shared.request);
        self.shared.wait(self.shared.reply);
        *b = self.shared.read();
    }
}
pub fn child(key: &str, path: &Path, n: usize, count: usize) {
    assert!(matches!(n, 64 | 128) && (1..=50).contains(&count));
    let mut shared = Shared::open(key, false);
    let mut chain = super::direct::chain(path, n, count);
    shared.signal(shared.reply);
    loop {
        shared.wait(shared.request);
        let mut b = shared.read();
        let original = b.input;
        for (i, fx) in chain.iter_mut().enumerate() {
            if i > 0 {
                b.input = b.output;
            }
            b.output = [[0.; 128]; 2];
            fx.process(&mut b, n);
        }
        b.input = original;
        shared.write(b);
        shared.signal(shared.reply);
    }
}
