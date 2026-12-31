//! Compiled into each disposable gain example. All callbacks run on its UI thread.
use std::ffi::c_void;

type Hwnd = *mut c_void;
#[link(name = "user32")]
unsafe extern "system" {
    fn SetWindowPos(w: Hwnd, after: Hwnd, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
    fn PostMessageW(w: Hwnd, msg: u32, wp: usize, lp: isize) -> i32;
}
thread_local! {
    static WINDOW: std::cell::Cell<Hwnd> = const {std::cell::Cell::new(std::ptr::null_mut())};
}

pub fn attach(hwnd: Hwnd) {
    assert!(!hwnd.is_null());
    WINDOW.set(hwnd);
    // SAFETY: the caller owns this new parent. Resize without moving, raising or activating.
    unsafe {
        assert_ne!(
            SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 620, 470, 0x16),
            0
        );
    }
}

pub fn resized(w: u32, h: u32, fail: bool, format: &str) {
    assert!(w > 240 && h > 100);
    let hwnd = WINDOW.get();
    assert!(!hwnd.is_null());
    if fail {
        let home = std::path::PathBuf::from(std::env::var_os("ALUJO_HOME").unwrap());
        std::fs::write(home.join(format!("crashed-{format}")), b"resize").unwrap();
        std::process::exit(96);
    }
    // SAFETY: post WM_CLOSE only to the attached parent before the view detaches.
    unsafe {
        assert_ne!(PostMessageW(hwnd, 0x10, 0, 0), 0);
    }
}
