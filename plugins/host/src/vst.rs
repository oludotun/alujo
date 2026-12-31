//! Windows VST3 ABI boundary. All calls run serially inside the child.
//! A module must remain loaded until the last plugin COM pointer is released.
use super::{
    Descriptor, MAX_EVENTS, ParamInfo, Parameter, Plan, Plugin, RESTORE, SAVE, Stage, error,
};
use libloading::Library;
use std::{
    ffi::{c_char, c_void},
    io,
    path::Path,
    ptr,
    rc::Rc,
};
use vst3::{Class, ComPtr, ComRef, ComWrapper, Interface, Steinberg::Vst::*, Steinberg::*};
mod changes;
mod stream;

pub fn matches(p: &Plugin) -> bool {
    p.path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("vst3"))
}
fn check(r: tresult) -> io::Result<()> {
    if r == kResultOk {
        Ok(())
    } else {
        Err(io::Error::other(format!("VST3 call failed ({r})")))
    }
}
fn text(s: &[c_char]) -> String {
    String::from_utf8_lossy(
        &s.iter()
            .take_while(|&&x| x != 0)
            .map(|&x| x as u8)
            .collect::<Vec<_>>(),
    )
    .into_owned()
}
struct Dll(Library);
impl Drop for Dll {
    fn drop(&mut self) {
        // SAFETY: called once after all COM references have been released.
        unsafe {
            if let Ok(exit) = self
                .0
                .get::<unsafe extern "system" fn() -> bool>(b"ExitDll")
            {
                exit();
            }
        }
    }
}
struct Module {
    factory: ComPtr<IPluginFactory>,
    _dll: Dll,
}
impl Module {
    fn open(path: &Path) -> io::Result<Rc<Self>> {
        // SAFETY: only selected native VST3 modules may supply these ABI entry points.
        unsafe {
            let lib = Library::new(path).map_err(io::Error::other)?;
            let init = lib
                .get::<unsafe extern "system" fn() -> bool>(b"InitDll")
                .map_err(io::Error::other)?;
            if !init() {
                return Err(error("InitDll failed"));
            }
            let dll = Dll(lib);
            let factory = dll
                .0
                .get::<unsafe extern "system" fn() -> *mut IPluginFactory>(b"GetPluginFactory")
                .map_err(io::Error::other)?;
            let factory =
                ComPtr::from_raw(factory()).ok_or_else(|| error("VST3 factory unavailable"))?;
            Ok(Rc::new(Self { factory, _dll: dll }))
        }
    }
    fn classes(&self) -> io::Result<Vec<(TUID, Descriptor)>> {
        // SAFETY: all factory output buffers are fixed-size SDK records.
        unsafe {
            let mut info: PFactoryInfo = std::mem::zeroed();
            check(self.factory.getFactoryInfo(&mut info))?;
            let mut list = vec![];
            for i in 0..self.factory.countClasses().clamp(0, 4096) {
                let mut c: PClassInfo = std::mem::zeroed();
                check(self.factory.getClassInfo(i, &mut c))?;
                if text(&c.category) != "Audio Module Class" {
                    continue;
                }
                let mut vendor = text(&info.vendor);
                let mut version = String::new();
                if let Some(f) = self.factory.cast::<IPluginFactory2>() {
                    let mut extra: PClassInfo2 = std::mem::zeroed();
                    if f.getClassInfo2(i, &mut extra) == kResultOk {
                        version = text(&extra.version);
                        if extra.vendor[0] != 0 {
                            vendor = text(&extra.vendor)
                        }
                    }
                }
                let id = format!("{:032X}", u128::from_be_bytes(c.cid.map(|b| b as u8)));
                list.push((
                    c.cid,
                    Descriptor {
                        id,
                        name: text(&c.name),
                        vendor,
                        version,
                        params: vec![],
                        state: false,
                    },
                ))
            }
            Ok(list)
        }
    }
    fn create<T: Interface>(&self, id: TUID) -> io::Result<ComPtr<T>> {
        // SAFETY: factory returns an owned reference for precisely the requested IID.
        unsafe {
            let mut raw = ptr::null_mut();
            check(
                self.factory
                    .createInstance(id.as_ptr(), T::IID.as_ptr().cast(), &mut raw),
            )?;
            ComPtr::from_raw(raw.cast()).ok_or_else(|| error("null VST3 instance"))
        }
    }
}

struct Application(std::sync::atomic::AtomicBool);
impl IComponentHandlerTrait for Application {
    // The desktop currently owns all gestures. Refuse edits from a plugin UI.
    unsafe fn beginEdit(&self, _id: u32) -> tresult {
        kResultFalse
    }
    unsafe fn performEdit(&self, _id: u32, _value: f64) -> tresult {
        kResultFalse
    }
    unsafe fn endEdit(&self, _id: u32) -> tresult {
        kResultFalse
    }
    unsafe fn restartComponent(&self, _flags: i32) -> tresult {
        self.0.store(true, std::sync::atomic::Ordering::Release);
        kResultOk
    }
}
impl Class for Application {
    type Interfaces = (IHostApplication, IComponentHandler);
}
impl IHostApplicationTrait for Application {
    unsafe fn getName(&self, name: *mut String128) -> tresult {
        if name.is_null() {
            return kInvalidArgument;
        }
        let mut value = [0; 128];
        for (dst, c) in value.iter_mut().zip("Alujo".encode_utf16()) {
            *dst = c
        }
        unsafe { *name = value }
        kResultOk
    }
    unsafe fn createInstance(
        &self,
        _cid: *mut TUID,
        _iid: *mut TUID,
        obj: *mut *mut c_void,
    ) -> tresult {
        if !obj.is_null() {
            unsafe { *obj = ptr::null_mut() }
        }
        kNoInterface
    }
}

struct Instance {
    processor: ComPtr<IAudioProcessor>,
    controller: Option<ComPtr<IEditController>>,
    component: ComPtr<IComponent>,
    separate: bool,
    active: bool,
    processing: bool,
    app: ComWrapper<Application>,
    connection: Option<(ComPtr<IConnectionPoint>, ComPtr<IConnectionPoint>)>,
    _module: Rc<Module>,
}
impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: stop successful lifecycle steps in reverse before unloading.
        unsafe {
            if self.processing {
                self.processor.setProcessing(0);
            }
            if self.active {
                self.component.setActive(0);
            }
            if let Some((a, b)) = self.connection.take() {
                b.disconnect(a.as_ptr());
                a.disconnect(b.as_ptr());
            }
            if let Some(c) = &self.controller {
                c.setComponentHandler(ptr::null_mut());
            }
            if self.separate
                && let Some(c) = &self.controller
            {
                c.terminate();
            }
            self.component.terminate();
        }
    }
}
impl Instance {
    fn start(module: Rc<Module>, id: TUID, plan: &Plan) -> io::Result<Self> {
        if plan.channels != 2 {
            return Err(error("VST3 requires stereo"));
        }
        let component = module.create::<IComponent>(id)?;
        let processor = component
            .cast::<IAudioProcessor>()
            .ok_or_else(|| error("missing processor"))?;
        let app = ComWrapper::new(Application(false.into()));
        let context = app
            .to_com_ptr::<IHostApplication>()
            .unwrap()
            .as_ptr()
            .cast();
        // SAFETY: all pointers refer to owned COM objects or stack buffers for the call.
        unsafe {
            check(component.initialize(context))?;
            let mut x = Self {
                processor,
                component,
                controller: None,
                separate: false,
                active: false,
                processing: false,
                app,
                connection: None,
                _module: module,
            };
            x.controller = x.component.cast::<IEditController>();
            let mut cid = [0; 16];
            if x.controller.is_none()
                && x.component.getControllerClassId(&mut cid) == kResultOk
                && cid != [0; 16]
            {
                let control = x._module.create::<IEditController>(cid)?;
                check(control.initialize(context))?;
                x.controller = Some(control);
                x.separate = true;
            }
            if let Some(c) = &x.controller {
                let handler = x.app.to_com_ptr::<IComponentHandler>().unwrap();
                let result = c.setComponentHandler(handler.as_ptr());
                if result != kNotImplemented {
                    check(result)?
                }
                if x.separate {
                    if let (Some(a), Some(b)) = (
                        x.component.cast::<IConnectionPoint>(),
                        c.cast::<IConnectionPoint>(),
                    ) {
                        check(a.connect(b.as_ptr()))?;
                        let result = b.connect(a.as_ptr());
                        if result != kResultOk {
                            a.disconnect(b.as_ptr());
                            check(result)?
                        }
                        x.connection = Some((a, b));
                    }
                    let initial = stream::save(|s| x.component.getState(s))?;
                    stream::restore(&initial, |s| {
                        let r = c.setComponentState(s);
                        if r == kNotImplemented { kResultOk } else { r }
                    })?;
                }
            }
            for dir in [0, 1] {
                if x.component.getBusCount(0, dir) != 1 {
                    return Err(error("unsupported VST3 bus count"));
                }
            }
            let mut stereo = SpeakerArr::kStereo;
            let mut output = stereo;
            check(
                x.processor
                    .setBusArrangements(&mut stereo, 1, &mut output, 1),
            )?;
            check(x.processor.canProcessSampleSize(0))?;
            let mut setup = ProcessSetup {
                processMode: 0,
                symbolicSampleSize: 0,
                maxSamplesPerBlock: plan.frames as i32,
                sampleRate: plan.rate as f64,
            };
            check(x.processor.setupProcessing(&mut setup))?;
            for dir in [0, 1] {
                check(x.component.activateBus(0, dir, 0, 1))?
            }
            check(x.component.setActive(1))?;
            x.active = true;
            if x.processor.getLatencySamples() != 0 {
                return Err(error("uncompensated VST3 latency"));
            }
            let r = x.processor.setProcessing(1);
            if r != kNotImplemented {
                check(r)?;
                x.processing = true
            }
            Ok(x)
        }
    }
    fn describe(&self, d: &mut Descriptor) -> io::Result<()> {
        d.state = self.save()?.len() > 4;
        let Some(c) = &self.controller else {
            return Ok(());
        };
        // SAFETY: records and UTF-16 title reads are bounded by SDK array sizes.
        unsafe {
            let count = c.getParameterCount();
            if !(0..=4096).contains(&count) {
                return Err(error("invalid VST3 parameter count"));
            }
            for i in 0..count {
                let mut p: ParameterInfo = std::mem::zeroed();
                check(c.getParameterInfo(i, &mut p))?;
                if p.flags
                    & (ParameterInfo_::ParameterFlags_::kIsHidden
                        | ParameterInfo_::ParameterFlags_::kIsReadOnly)
                    != 0
                {
                    continue;
                }
                let end = p
                    .title
                    .iter()
                    .position(|&v| v == 0)
                    .unwrap_or(p.title.len());
                d.params.push(ParamInfo {
                    id: p.id,
                    name: String::from_utf16_lossy(&p.title[..end]),
                    min: 0.,
                    max: 1.,
                    default: p.defaultNormalizedValue,
                    step: if p.stepCount > 0 {
                        1. / f64::from(p.stepCount)
                    } else {
                        0.
                    },
                });
            }
        }
        Ok(())
    }
    fn save(&self) -> io::Result<Vec<u8>> {
        // SAFETY: stream retains its own data during each synchronous COM call.
        unsafe {
            let bytes = stream::save(|s| self.component.getState(s))?;
            let mut data = (bytes.len() as u32).to_le_bytes().to_vec();
            data.extend(bytes);
            if let Some(c) = &self.controller {
                data.extend(stream::save(|s| c.getState(s))?)
            }
            Ok(data)
        }
    }
}
impl Stage for Instance {
    fn service(&mut self) -> io::Result<()> {
        if self.app.0.load(std::sync::atomic::Ordering::Acquire) {
            return Err(error("VST3 reconfiguration required"));
        }
        Ok(())
    }
    fn control(&mut self, kind: u32, data: &[u8]) -> io::Result<Vec<u8>> {
        if kind == SAVE {
            return self.save();
        }
        if kind != RESTORE || data.len() < 4 {
            return Err(error("invalid VST3 state"));
        }
        let size = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
        let (component, controller) = data[4..]
            .split_at_checked(size)
            .ok_or_else(|| error("invalid VST3 component length"))?;
        // SAFETY: each consumer gets an independent stream starting at offset zero.
        unsafe {
            stream::restore(component, |s| self.component.setState(s))?;
            if let Some(c) = &self.controller {
                stream::restore(component, |s| {
                    let r = c.setComponentState(s);
                    if r == kNotImplemented { kResultOk } else { r }
                })?;
                stream::restore(controller, |s| c.setState(s))?;
            }
        }
        Ok(vec![])
    }
    fn process(
        &mut self,
        n: usize,
        stage: u32,
        audio: &mut [f32],
        scratch: &mut [f32],
        params: &[Parameter],
        feedback: &mut Vec<Parameter>,
    ) -> io::Result<()> {
        self.service()?;
        let events = ComWrapper::new(changes::Changes::default());
        let replies = ComWrapper::new(changes::Changes::default());
        for e in params.iter().filter(|p| p.stage == stage) {
            events.push(e)?;
            if let Some(c) = &self.controller {
                unsafe {
                    c.setParamNormalized(e.id, e.value);
                }
            }
        }
        let planes = |data: &mut [f32]| {
            let (l, r) = data.split_at_mut(n);
            [l.as_mut_ptr(), r.as_mut_ptr()]
        };
        let bus = |channel_buffers| AudioBusBuffers {
            numChannels: 2,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 {
                channelBuffers32: channel_buffers,
            },
        };
        scratch.fill(0.);
        let mut src = planes(audio);
        let mut dst = planes(scratch);
        let mut input = bus(src.as_mut_ptr());
        let mut output = bus(dst.as_mut_ptr());
        let mut block = ProcessData {
            processMode: 0,
            symbolicSampleSize: 0,
            numSamples: n as i32,
            numInputs: 1,
            numOutputs: 1,
            inputs: &mut input,
            outputs: &mut output,
            inputParameterChanges: events.to_com_ptr::<IParameterChanges>().unwrap().as_ptr(),
            outputParameterChanges: replies.to_com_ptr::<IParameterChanges>().unwrap().as_ptr(),
            inputEvents: ptr::null_mut(),
            outputEvents: ptr::null_mut(),
            processContext: ptr::null_mut(),
        };
        // SAFETY: both wrappers and both independent stereo buffers live through process.
        unsafe { check(self.processor.process(&mut block))? }
        replies.collect(stage, feedback)?;
        if scratch.iter().any(|x| !x.is_finite()) {
            return Err(error("invalid VST3 output"));
        }
        audio.copy_from_slice(scratch);
        Ok(())
    }
}
pub fn scan(p: &Plugin, plan: &Plan) -> io::Result<Vec<Descriptor>> {
    let module = Module::open(&p.path)?;
    let mut list = vec![];
    for (id, mut d) in module.classes()? {
        if let Ok(plugin) = Instance::start(module.clone(), id, plan)
            && plugin.describe(&mut d).is_ok()
            && d.valid()
        {
            list.push(d)
        }
    }
    Ok(list)
}
pub fn load(p: &Plugin, plan: &Plan) -> io::Result<Box<dyn Stage>> {
    let module = Module::open(&p.path)?;
    let (id, _) = module
        .classes()?
        .into_iter()
        .find(|(_, d)| d.id == p.id)
        .ok_or_else(|| error("no matching VST3 class"))?;
    Ok(Box::new(Instance::start(module, id, plan)?))
}
