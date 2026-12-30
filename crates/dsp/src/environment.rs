//! The guard is thread-affine. Keep it alive for the duration of an audio task.
#[cfg(target_arch = "x86_64")]
const DEFAULT: u64 = 0x1f80;
#[cfg(not(target_arch = "x86_64"))]
const DEFAULT: u64 = 0;
fn get() -> u64 {
    #[cfg(target_arch = "x86_64")]
    {
        let mut word = 0u32;
        // SAFETY: stmxcsr stores exactly four bytes to the live local.
        unsafe {
            core::arch::asm!("stmxcsr [{}]",in(reg) &mut word,options(nostack,preserves_flags))
        };
        word as u64
    }
    #[cfg(target_arch = "aarch64")]
    {
        let word: u64;
        // SAFETY: FPCR access is available to user mode on the supported OSes.
        unsafe { core::arch::asm!("mrs {}, fpcr",out(reg) word,options(nostack,preserves_flags)) };
        word
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        DEFAULT
    }
}
fn set(word: u64) {
    // SAFETY: only the architectural default or a value saved on this thread is used.
    #[cfg(target_arch = "x86_64")]
    unsafe {
        core::arch::asm!("ldmxcsr [{}]",in(reg) &(word as u32),options(nostack,preserves_flags))
    };
    #[cfg(target_arch = "aarch64")]
    unsafe {
        core::arch::asm!("msr fpcr, {}",in(reg) word,options(nostack,preserves_flags))
    };
}
#[must_use]
pub struct AudioFp(u64, std::marker::PhantomData<*mut ()>);
impl AudioFp {
    pub fn enter() -> Self {
        let saved = get();
        set(DEFAULT);
        Self(saved, std::marker::PhantomData)
    }
    pub fn check(&self) {
        Self::check_current();
    }
    pub fn check_current() {
        // MXCSR bits 0..5 are sticky exception flags, not mode bits.
        let mask = if cfg!(target_arch = "x86_64") {
            !63
        } else {
            !0
        };
        debug_assert_eq!(get() & mask, DEFAULT);
    }
}
impl Drop for AudioFp {
    fn drop(&mut self) {
        set(self.0)
    }
}

#[test]
fn restored() {
    let old = get();
    #[cfg(target_arch = "x86_64")]
    set(old | 0x8000);
    let changed = get();
    {
        let guard = AudioFp::enter();
        guard.check();
    }
    assert_eq!(get(), changed);
    set(old);
}
