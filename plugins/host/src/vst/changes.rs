//! One queue per stable ID. The component borrows these for one process call.
use super::*;
use std::sync::Mutex;
struct Points {
    id: u32,
    points: Vec<(i32, f64)>,
}
struct Queue(Mutex<Points>);
impl Class for Queue {
    type Interfaces = (IParamValueQueue,);
}
impl IParamValueQueueTrait for Queue {
    unsafe fn getParameterId(&self) -> u32 {
        self.0.lock().unwrap().id
    }
    unsafe fn getPointCount(&self) -> i32 {
        self.0.lock().unwrap().points.len() as i32
    }
    unsafe fn getPoint(&self, i: i32, offset: *mut i32, value: *mut f64) -> tresult {
        if offset.is_null() || value.is_null() {
            return kInvalidArgument;
        }
        let data = self.0.lock().unwrap();
        let Some(&(at, v)) = data.points.get(i as usize) else {
            return kInvalidArgument;
        };
        // SAFETY: non-null out arguments are writable for the duration of this callback.
        unsafe {
            *offset = at;
            *value = v
        }
        kResultOk
    }
    unsafe fn addPoint(&self, at: i32, v: f64, i: *mut i32) -> tresult {
        let mut data = self.0.lock().unwrap();
        if data.points.len() >= MAX_EVENTS || at < 0 || !(0.0..=1.0).contains(&v) {
            return kInvalidArgument;
        }
        if !i.is_null() {
            unsafe { *i = data.points.len() as i32 }
        }
        data.points.push((at, v));
        kResultOk
    }
}
#[derive(Default)]
pub(super) struct Changes(Mutex<Vec<ComWrapper<Queue>>>);
impl Class for Changes {
    type Interfaces = (IParameterChanges,);
}
impl IParameterChangesTrait for Changes {
    unsafe fn getParameterCount(&self) -> i32 {
        self.0.lock().unwrap().len() as i32
    }
    unsafe fn getParameterData(&self, i: i32) -> *mut IParamValueQueue {
        self.0
            .lock()
            .unwrap()
            .get(i as usize)
            .map_or(ptr::null_mut(), |q| {
                q.to_com_ptr::<IParamValueQueue>().unwrap().as_ptr()
            })
    }
    unsafe fn addParameterData(&self, id: *const u32, index: *mut i32) -> *mut IParamValueQueue {
        if id.is_null() {
            return ptr::null_mut();
        }
        let id = unsafe { *id };
        let mut list = self.0.lock().unwrap();
        let i = list
            .iter()
            .position(|q| q.0.lock().unwrap().id == id)
            .unwrap_or(list.len());
        if i >= MAX_EVENTS {
            return ptr::null_mut();
        }
        if i == list.len() {
            list.push(ComWrapper::new(Queue(Mutex::new(Points {
                id,
                points: vec![],
            }))))
        }
        if !index.is_null() {
            unsafe { *index = i as i32 }
        }
        list[i].to_com_ptr::<IParamValueQueue>().unwrap().as_ptr()
    }
}
impl Changes {
    pub(super) fn push(&self, e: &Parameter) -> io::Result<()> {
        // SAFETY: the wrapper retains the queue until process returns.
        unsafe {
            let q = self.addParameterData(&e.id, ptr::null_mut());
            let q = ComRef::from_raw(q).ok_or_else(|| error("invalid VST3 parameter"))?;
            check(q.addPoint(e.frame as i32, e.value, ptr::null_mut()))
        }
    }
    pub(super) fn collect(&self, stage: u32, out: &mut Vec<Parameter>) -> io::Result<()> {
        for q in self.0.lock().unwrap().iter() {
            let data = q.0.lock().unwrap();
            for &(at, value) in &data.points {
                if out.len() >= MAX_EVENTS {
                    return Err(error("VST3 feedback overflow"));
                }
                let i = out.partition_point(|p| p.frame <= at as u32);
                out.insert(
                    i,
                    Parameter {
                        stage,
                        frame: at as u32,
                        id: data.id,
                        value,
                    },
                )
            }
        }
        Ok(())
    }
}
