//! Multimedia class scheduling for Windows audio threads. Registration is
//! scoped to this thread, reverted on shutdown and never changes system policy.
#[cfg(windows)]
#[allow(unsafe_code)]
mod windows {
    use std::ffi::c_void;
    type Handle = *mut c_void;
    #[link(name = "avrt")]
    unsafe extern "system" {
        fn AvSetMmThreadCharacteristicsW(name: *const u16, index: *mut u32) -> Handle;
        fn AvRevertMmThreadCharacteristics(handle: Handle) -> i32;
    }
    pub struct ProAudio(Handle);
    impl ProAudio {
        pub fn enter() -> Self {
            const NAME: [u16; 10] = [80, 114, 111, 32, 65, 117, 100, 105, 111, 0]; // Pro Audio
            let mut index = 0;
            // SAFETY: NAME is NUL-terminated UTF-16. Both pointers remain
            // valid for the call. The resulting handle is thread-affine.
            let handle = unsafe { AvSetMmThreadCharacteristicsW(NAME.as_ptr(), &mut index) };
            if handle.is_null() {
                use thread_priority::{
                    ThreadPriority, WinAPIThreadPriority, set_current_thread_priority,
                };
                let _ = set_current_thread_priority(ThreadPriority::Os(
                    WinAPIThreadPriority::AboveNormal.into(),
                ));
            }
            Self(handle)
        }
        pub fn registered(&self) -> bool {
            !self.0.is_null()
        }
    }
    impl Drop for ProAudio {
        fn drop(&mut self) {
            if self.registered() {
                // SAFETY: non-null successful registration, reverted once on
                // the original thread (the guard contains a non-Send raw pointer).
                unsafe {
                    AvRevertMmThreadCharacteristics(self.0);
                }
            }
        }
    }
}
#[cfg(windows)]
pub use windows::ProAudio;
#[cfg(windows)]
thread_local! {static GUARD:ProAudio=ProAudio::enter();}
pub fn promote() -> bool {
    #[cfg(windows)]
    {
        GUARD.with(|guard| guard.registered())
    }
    #[cfg(not(windows))]
    {
        false
    }
}
