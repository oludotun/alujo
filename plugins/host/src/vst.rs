//! Windows VST3 ABI boundary. All calls run serially inside the child.
//! A module must remain loaded until the last plugin COM pointer is released.
use super::{
    Descriptor, MAX_EVENTS, ParamInfo, Parameter, Plan, Plugin, RESTORE, SAVE, Stage, error,
};
use libloading::Library;
use std::{
    collections::BTreeMap,
    ffi::{c_char, c_void},
    io,
    path::Path,
    ptr,
    rc::Rc,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
use vst3::{Class, ComPtr, ComRef, ComWrapper, Interface, Steinberg::Vst::*, Steinberg::*};
mod changes;
mod notes;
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
                        instrument: false,
                        latency: 0,
                        outputs: 1,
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

#[derive(Default)]
struct Application {
    reconfigure: AtomicBool,
    refresh: AtomicBool,
    edits: Mutex<BTreeMap<u32, f64>>,
}
impl IComponentHandlerTrait for Application {
    unsafe fn beginEdit(&self, _id: u32) -> tresult {
        kResultOk
    }
    unsafe fn performEdit(&self, id: u32, value: f64) -> tresult {
        if !(0.0..=1.0).contains(&value) {
            return kResultFalse;
        }
        let Ok(mut edits) = self.edits.lock() else {
            return kResultFalse;
        };
        if edits.len() >= MAX_EVENTS && !edits.contains_key(&id) {
            return kResultFalse;
        }
        edits.insert(id, value);
        kResultOk
    }
    unsafe fn endEdit(&self, _id: u32) -> tresult {
        kResultOk
    }
    unsafe fn restartComponent(&self, flags: i32) -> tresult {
        // A controller value notification alone doesn't change the graph.
        // Never clear a previously latched restart or swallow combined flags.
        if flags == RestartFlags_::kParamValuesChanged {
            self.refresh.store(true, Ordering::Release);
        } else {
            self.reconfigure.store(true, Ordering::Release);
        }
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

fn visible_parameters(c: &ComPtr<IEditController>) -> io::Result<Vec<ParameterInfo>> {
    use ParameterInfo_::ParameterFlags_::*;
    let mut params = Vec::new();
    // SAFETY: the COM reference remains live and each SDK record is writable.
    unsafe {
        let count = c.getParameterCount();
        if !(0..=4096).contains(&count) {
            return Err(error("invalid VST3 parameter count"));
        }
        for i in 0..count {
            let mut p: ParameterInfo = std::mem::zeroed();
            check(c.getParameterInfo(i, &mut p))?;
            if p.flags & kIsProgramChange != 0 || p.flags & (kIsHidden | kIsReadOnly) == 0 {
                params.push(p);
            }
        }
    }
    Ok(params)
}

fn editor_values(c: &ComPtr<IEditController>) -> io::Result<BTreeMap<u32, f64>> {
    let mut values = BTreeMap::new();
    for p in visible_parameters(c)? {
        // SAFETY: the live controller supplied this parameter ID.
        let v = unsafe { c.getParamNormalized(p.id) };
        if !(0.0..=1.0).contains(&v) || values.insert(p.id, v).is_some() {
            return Err(error("invalid VST3 controller values"));
        }
    }
    Ok(values)
}

#[test]
fn only_a_pure_value_refresh_can_continue() {
    use RestartFlags_::*;
    for flag in [
        0,
        kLatencyChanged,
        kIoChanged,
        kParamValuesChanged | kLatencyChanged,
        -1,
    ] {
        let app = Application::default();
        // SAFETY: the callback takes only scalar flags on a live handler.
        unsafe {
            app.restartComponent(kParamValuesChanged);
            assert!(app.refresh.load(Ordering::Acquire));
            assert!(!app.reconfigure.load(Ordering::Acquire));
            app.restartComponent(flag);
            app.restartComponent(kParamValuesChanged);
            assert!(app.reconfigure.load(Ordering::Acquire));
        }
    }
}

struct Instance {
    latency: u32,
    instrument: bool,
    outputs: usize,
    bus: usize,
    buffers: Vec<f32>,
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
    fn start(module: Rc<Module>, id: TUID, plan: &Plan, p: &Plugin) -> io::Result<Self> {
        if plan.channels != 2 {
            return Err(error("VST3 requires stereo"));
        }
        let component = module.create::<IComponent>(id)?;
        let processor = component
            .cast::<IAudioProcessor>()
            .ok_or_else(|| error("missing processor"))?;
        let app = ComWrapper::new(Application::default());
        let context = app
            .to_com_ptr::<IHostApplication>()
            .unwrap()
            .as_ptr()
            .cast();
        // SAFETY: all pointers refer to owned COM objects or stack buffers for the call.
        unsafe {
            check(component.initialize(context))?;
            let mut x = Self {
                latency: 0,
                instrument: false,
                outputs: 1,
                bus: p.bus,
                buffers: vec![],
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
            x.instrument = x.component.getBusCount(0, 0) == 0;
            x.outputs = x.component.getBusCount(0, 1) as usize;
            if x.component.getBusCount(0, 0) > 1 || x.outputs > 32 || x.bus >= x.outputs {
                return Err(error("unsupported VST3 bus layout"));
            }
            if x.instrument {
                if x.component.getBusCount(1, 0) < 1 {
                    return Err(error("no VST3 note input"));
                }
                check(x.component.activateBus(1, 0, 0, 1))?;
            }
            let mut stereo = SpeakerArr::kStereo;
            let mut outputs = [stereo; 32];
            check(x.processor.setBusArrangements(
                &mut stereo,
                i32::from(!x.instrument),
                outputs.as_mut_ptr(),
                x.outputs as i32,
            ))?;
            x.buffers = vec![0.; x.outputs * 2 * plan.frames];
            check(x.processor.canProcessSampleSize(0))?;
            let mut setup = ProcessSetup {
                processMode: 0,
                symbolicSampleSize: 0,
                maxSamplesPerBlock: plan.frames as i32,
                sampleRate: plan.rate as f64,
            };
            check(x.processor.setupProcessing(&mut setup))?;
            if !x.instrument {
                check(x.component.activateBus(0, 0, 0, 1))?
            }
            for bus in 0..x.outputs {
                check(x.component.activateBus(0, 1, bus as i32, 1))?
            }
            check(x.component.setActive(1))?;
            x.active = true;
            x.latency = x.processor.getLatencySamples();
            if p.expected_latency.is_some_and(|v| x.latency != v) {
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
    fn check_latency(&self) -> io::Result<()> {
        self.check_restart()?;
        // SAFETY: processor is active, called serially on the host thread.
        if unsafe { self.processor.getLatencySamples() } != self.latency {
            return Err(error("VST3 latency changed during processing"));
        }
        Ok(())
    }
    fn check_restart(&self) -> io::Result<()> {
        if self.app.reconfigure.load(Ordering::Acquire) {
            return Err(error("VST3 reconfiguration required"));
        }
        Ok(())
    }
    fn describe(&self, d: &mut Descriptor) -> io::Result<()> {
        d.instrument = self.instrument;
        d.outputs = self.outputs;
        d.latency = unsafe { self.processor.getLatencySamples() };
        d.state = self.save()?.len() > 4;
        let Some(c) = &self.controller else {
            return Ok(());
        };
        // SAFETY: records and UTF-16 title reads are bounded by SDK array sizes.
        unsafe {
            for p in visible_parameters(c)? {
                let program = p.flags & ParameterInfo_::ParameterFlags_::kIsProgramChange != 0;
                let end = p
                    .title
                    .iter()
                    .position(|&v| v == 0)
                    .unwrap_or(p.title.len());
                let text = |value| {
                    let mut s = [0u16; 128];
                    if c.getParamStringByValue(p.id, value, &mut s) != kResultOk {
                        return String::new();
                    }
                    String::from_utf16_lossy(
                        &s[..s.iter().position(|&x| x == 0).unwrap_or(s.len())],
                    )
                };
                let mut programs = vec![];
                if program && p.stepCount > 0 {
                    for n in 0..=p.stepCount.min(1023) {
                        let v = f64::from(n) / f64::from(p.stepCount);
                        let name = text(v);
                        programs.push((
                            if name.is_empty() {
                                format!("Program {}", n + 1)
                            } else {
                                name
                            },
                            v,
                        ));
                    }
                }
                d.params.push(ParamInfo {
                    programs,
                    display: text(p.defaultNormalizedValue),
                    unit: String::from_utf16_lossy(
                        &p.units[..p
                            .units
                            .iter()
                            .position(|&x| x == 0)
                            .unwrap_or(p.units.len())],
                    ),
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
        self.check_restart()
    }
    fn control(&mut self, kind: u32, data: &[u8]) -> io::Result<Vec<u8>> {
        if kind == alujo_plugin_bridge::EDITOR {
            self.app.edits.lock().unwrap().clear();
            let c = self
                .controller
                .as_ref()
                .ok_or_else(|| error("no controller"))?;
            // Only the editor caches controller values. During rendering the
            // processor owns its state and automation stays authoritative.
            self.app.refresh.store(false, Ordering::Release);
            let before = editor_values(c)?;
            // SAFETY: the view is owned by this controller session. It detaches
            // while its parent and the module are both alive.
            unsafe {
                let view = ComPtr::from_raw(c.createView(c"editor".as_ptr()))
                    .ok_or_else(|| error("no VST3 editor"))?;
                let mut rect: ViewRect = std::mem::zeroed();
                check(view.getSize(&mut rect))?;
                let resize = view.canResize() == kResultTrue;
                let window = super::window::Parent::new(
                    rect.right.saturating_sub(rect.left),
                    rect.bottom.saturating_sub(rect.top),
                    resize,
                )?;
                check(view.attached(window.hwnd(), c"HWND".as_ptr()))?;
                let result = window.run(|w, h| {
                    if resize && (w != rect.right - rect.left || h != rect.bottom - rect.top) {
                        rect = ViewRect {
                            left: 0,
                            top: 0,
                            right: w,
                            bottom: h,
                        };
                        view.checkSizeConstraint(&mut rect);
                        view.onSize(&mut rect);
                    }
                    Ok(())
                });
                view.removed();
                result?;
            }
            let mut changes = self.app.edits.lock().unwrap().clone();
            if self.app.refresh.swap(false, Ordering::AcqRel) {
                for (id, value) in editor_values(c)? {
                    if before.get(&id) != Some(&value) {
                        changes.insert(id, value);
                    }
                }
            }
            self.check_latency()?;
            if changes.len() > MAX_EVENTS {
                return Err(error("too many VST3 editor changes"));
            }
            let changes: Vec<_> = changes.into_iter().collect();
            return Ok(serde_json::to_vec(&changes)?);
        }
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
        self.check_latency()?;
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
        let notes = ComWrapper::new(notes::Notes::new(params, stage));
        let events = ComWrapper::new(changes::Changes::default());
        let replies = ComWrapper::new(changes::Changes::default());
        for e in params
            .iter()
            .filter(|p| p.stage == stage && p.as_note().is_none())
        {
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
        self.buffers.fill(0.);
        let mut dst = [[ptr::null_mut(); 2]; 32];
        for (pair, block) in dst.iter_mut().zip(self.buffers.chunks_exact_mut(2 * n)) {
            *pair = planes(block)
        }
        let mut input = bus(src.as_mut_ptr());
        let mut output: [AudioBusBuffers; 32] = std::array::from_fn(|i| bus(dst[i].as_mut_ptr()));
        let mut block = ProcessData {
            processMode: 0,
            symbolicSampleSize: 0,
            numSamples: n as i32,
            numInputs: i32::from(!self.instrument),
            numOutputs: self.outputs as i32,
            inputs: &mut input,
            outputs: output.as_mut_ptr(),
            inputParameterChanges: events.to_com_ptr::<IParameterChanges>().unwrap().as_ptr(),
            outputParameterChanges: replies.to_com_ptr::<IParameterChanges>().unwrap().as_ptr(),
            inputEvents: notes.to_com_ptr::<IEventList>().unwrap().as_ptr(),
            outputEvents: ptr::null_mut(),
            processContext: ptr::null_mut(),
        };
        // SAFETY: both wrappers and both independent stereo buffers live through process.
        unsafe { check(self.processor.process(&mut block))? }
        self.check_latency()?;
        replies.collect(stage, feedback)?;
        scratch.copy_from_slice(&self.buffers[self.bus * 2 * n..(self.bus + 1) * 2 * n]);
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
        if let Ok(plugin) = Instance::start(module.clone(), id, plan, p)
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
    Ok(Box::new(Instance::start(module, id, plan, p)?))
}
