use super::*;
pub(super) struct Notes(pub Vec<Event>);
impl Class for Notes {
    type Interfaces = (IEventList,);
}
impl IEventListTrait for Notes {
    unsafe fn getEventCount(&self) -> i32 {
        self.0.len() as i32
    }
    unsafe fn getEvent(&self, index: i32, out: *mut Event) -> tresult {
        let Some(event) = self.0.get(index as usize) else {
            return kInvalidArgument;
        };
        if out.is_null() {
            return kInvalidArgument;
        }
        // SAFETY: the ABI supplies a writable event slot for this call.
        unsafe { *out = *event }
        kResultOk
    }
    unsafe fn addEvent(&self, _e: *mut Event) -> tresult {
        kNotImplemented
    }
}
impl Notes {
    pub fn new(params: &[Parameter], stage: u32) -> Self {
        Self(
            params
                .iter()
                .filter(|e| e.stage == stage)
                .filter_map(|e| {
                    let (key, on, v, id) = e.as_note()?;
                    let pitch = i16::from(key);
                    let velocity = v as f32;
                    let payload = if on {
                        Event__type0 {
                            noteOn: NoteOnEvent {
                                channel: 0,
                                pitch,
                                tuning: 0.,
                                velocity,
                                length: 0,
                                noteId: id as i32,
                            },
                        }
                    } else {
                        Event__type0 {
                            noteOff: NoteOffEvent {
                                channel: 0,
                                pitch,
                                tuning: 0.,
                                velocity,
                                noteId: id as i32,
                            },
                        }
                    };
                    Some(Event {
                        busIndex: 0,
                        sampleOffset: e.frame as i32,
                        ppqPosition: 0.,
                        flags: 0,
                        r#type: u16::from(!on),
                        __field0: payload,
                    })
                })
                .collect(),
        )
    }
}
