//! IBStream for private, bounded VST3 component and controller states.
use super::*;
use alujo_plugin_bridge::MAX_STATE;
use std::sync::Mutex;

#[derive(Default)]
struct Buffer {
    data: Vec<u8>,
    offset: usize,
    failed: bool,
}
struct Stream(Mutex<Buffer>, bool);
impl Class for Stream {
    type Interfaces = (IBStream,);
}
impl IBStreamTrait for Stream {
    unsafe fn read(&self, dst: *mut c_void, n: i32, done: *mut i32) -> tresult {
        if n < 0 || dst.is_null() {
            return kInvalidArgument;
        }
        let mut b = self.0.lock().unwrap();
        let count = (n as usize).min(b.data.len().saturating_sub(b.offset));
        // SAFETY: the caller supplies a writable buffer of n bytes and an optional count.
        unsafe {
            if count > 0 {
                ptr::copy_nonoverlapping(b.data.as_ptr().add(b.offset), dst.cast(), count)
            }
            if !done.is_null() {
                *done = count as i32
            }
        }
        b.offset += count;
        // Chunk readers can consume the last partial block when they receive
        // its length. Never imply a fixed-size read succeeded at EOF.
        if count == n as usize || (count > 0 && !done.is_null()) {
            kResultOk
        } else {
            kResultFalse
        }
    }
    unsafe fn write(&self, src: *mut c_void, n: i32, done: *mut i32) -> tresult {
        let mut b = self.0.lock().unwrap();
        if !self.1 || n < 0 || src.is_null() || n as usize > MAX_STATE - b.offset {
            b.failed = true;
            return kInvalidArgument;
        }
        let end = b.offset + n as usize;
        if end > b.data.len() {
            b.data.resize(end, 0)
        }
        // SAFETY: the plugin owns n input bytes and the optional count. The destination is private.
        unsafe {
            ptr::copy_nonoverlapping(src.cast(), b.data.as_mut_ptr().add(b.offset), n as usize);
            if !done.is_null() {
                *done = n
            }
        }
        b.offset = end;
        kResultOk
    }
    unsafe fn seek(&self, pos: i64, mode: i32, out: *mut i64) -> tresult {
        let mut b = self.0.lock().unwrap();
        let base = match mode {
            0 => 0,
            1 => b.offset,
            2 => b.data.len(),
            _ => return kInvalidArgument,
        };
        let at = (base as i64).saturating_add(pos);
        if !(0..=MAX_STATE as i64).contains(&at) {
            return kInvalidArgument;
        }
        b.offset = at as usize;
        if !out.is_null() {
            unsafe { *out = at }
        }
        kResultOk
    }
    unsafe fn tell(&self, out: *mut i64) -> tresult {
        if out.is_null() {
            return kInvalidArgument;
        }
        unsafe { *out = self.0.lock().unwrap().offset as i64 }
        kResultOk
    }
}
pub(super) fn save(call: impl FnOnce(*mut IBStream) -> tresult) -> io::Result<Vec<u8>> {
    let s = ComWrapper::new(Stream(Mutex::default(), true));
    let result = call(s.to_com_ptr::<IBStream>().unwrap().as_ptr());
    if result == kNotImplemented {
        return Ok(vec![]);
    }
    check(result)?;
    let mut b = s.0.lock().unwrap();
    if b.failed {
        return Err(error("oversized VST3 state"));
    }
    Ok(std::mem::take(&mut b.data))
}
pub(super) fn restore(bytes: &[u8], call: impl FnOnce(*mut IBStream) -> tresult) -> io::Result<()> {
    if bytes.is_empty() {
        return Ok(());
    }
    let s = ComWrapper::new(Stream(
        Mutex::new(Buffer {
            data: bytes.into(),
            ..Buffer::default()
        }),
        false,
    ));
    check(call(s.to_com_ptr::<IBStream>().unwrap().as_ptr()))
}

#[test]
fn short_reads_report_progress_and_stop_at_eof() {
    restore(&[1, 2, 3], |raw| {
        // SAFETY: restore owns the stream throughout this call. dst is four bytes.
        unsafe {
            let stream = ComRef::from_raw(raw).unwrap();
            let mut dst = [99u8; 4];
            let mut n = -1;
            let p = dst.as_mut_ptr().cast();
            assert_eq!(stream.read(p, 4, &mut n), kResultOk);
            assert_eq!((dst, n), ([1, 2, 3, 99], 3));
            assert_eq!(stream.read(p, 4, &mut n), kResultFalse);
            assert_eq!(n, 0);
            assert_eq!(stream.read(p, 0, &mut n), kResultOk);
            assert_eq!(stream.seek(0, 0, ptr::null_mut()), kResultOk);
            assert_eq!(stream.read(p, 1, ptr::null_mut()), kResultOk);
            assert_eq!(stream.read(p, 3, ptr::null_mut()), kResultFalse);
            kResultOk
        }
    })
    .unwrap();
}
