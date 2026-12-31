//! Headless CLAP and VST3 effect chain. All library entry points live in this binary.
#![deny(unsafe_code)]
#[cfg(windows)]
#[allow(unsafe_code)]
mod vst;
#[cfg(windows)]
#[allow(unsafe_code)]
mod window;
use alujo_plugin_bridge::{DESCRIBE, Descriptor, ParamInfo, RESTORE, SAVE, SCAN};
use alujo_plugin_bridge::{MAX_EVENTS, Parameter, Plan, Plugin, Processor, serve};
use clack_extensions::audio_ports::{AudioPortInfoBuffer, PluginAudioPorts};
use clack_extensions::{
    latency::PluginLatency,
    note_ports::{NoteDialect, NotePortInfoBuffer, PluginNotePorts},
    params::{ParamInfoBuffer, ParamInfoFlags, PluginParams},
    state::PluginState,
};
use clack_host::{
    events::{
        event_types::{MidiEvent, NoteOffEvent, NoteOnEvent, ParamValueEvent},
        io::{OutputEventBuffer, TryPushError},
        spaces::CoreEventSpace,
    },
    prelude::*,
};
use std::{
    ffi::CString,
    io,
    sync::atomic::{AtomicBool, Ordering::*},
};

fn error(reason: &'static str) -> io::Error {
    io::Error::other(reason)
}

struct Handlers;
#[derive(Default)]
struct Requests {
    callback: AtomicBool,
    restart: AtomicBool,
}

impl SharedHandler<'_> for Requests {
    fn request_process(&self) {} // every submitted block is processed, even after Sleep
    fn request_restart(&self) {
        self.restart.store(true, Release);
    }
    fn request_callback(&self) {
        self.callback.store(true, Release);
    }
}
impl HostHandlers for Handlers {
    type Shared<'a> = Requests;
    type MainThread<'a> = ();
    type AudioProcessor<'a> = ();
}

struct Feedback<'a> {
    stage: u32,
    events: &'a mut Vec<Parameter>,
}
impl OutputEventBuffer for Feedback<'_> {
    fn try_push(&mut self, event: &UnknownEvent) -> Result<(), TryPushError> {
        let Some(CoreEventSpace::ParamValue(v)) = event.as_core_event() else {
            return Err(TryPushError::new());
        };
        if self.events.len() >= MAX_EVENTS
            || v.pckn() != Pckn::match_all()
            || !v.value().is_finite()
        {
            return Err(TryPushError::new());
        }
        // Preserve plugin order for changes to the same ID at one sample.
        let at = self
            .events
            .partition_point(|e| e.frame <= v.header().time());
        self.events.insert(
            at,
            Parameter {
                stage: self.stage,
                frame: v.header().time(),
                id: v.param_id().ok_or_else(TryPushError::new)?.get(),
                value: v.value(),
            },
        );
        Ok(())
    }
}

trait Stage {
    fn service(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn process(
        &mut self,
        n: usize,
        stage: u32,
        audio: &mut [f32],
        scratch: &mut [f32],
        params: &[Parameter],
        output: &mut Vec<Parameter>,
    ) -> io::Result<()>;
    fn control(&mut self, kind: u32, data: &[u8]) -> io::Result<Vec<u8>>;
}

struct Effect {
    mono: bool,
    instrument: bool,
    midi: bool,
    latency: u32,
    output_count: usize,
    bus: usize,
    buffers: Vec<f32>,
    processor: Option<StartedPluginAudioProcessor<Handlers>>,
    instance: PluginInstance<Handlers>,
    inputs: AudioPorts,
    outputs: AudioPorts,
    automation: EventBuffer,
}

impl Effect {
    #[allow(unsafe_code)]
    fn load(plugin: &Plugin, plan: &Plan) -> io::Result<Self> {
        if !plugin
            .path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("clap"))
        {
            return Err(error("expected a CLAP library"));
        }
        // SAFETY: only the disposable child opens the explicitly selected
        // library. It must implement the CLAP ABI. The instance retains its
        // loader through stop, deactivation and destruction.
        let entry =
            unsafe { PluginEntry::load(&plugin.path) }.map_err(|_| error("CLAP load failed"))?;
        let id = CString::new(plugin.id.as_str()).map_err(|_| error("invalid plugin ID"))?;
        let factory = entry
            .get_plugin_factory()
            .ok_or_else(|| error("missing CLAP factory"))?;
        if !factory
            .plugin_descriptors()
            .take(4096)
            .any(|desc| desc.id() == Some(id.as_c_str()))
        {
            return Err(error("no matching CLAP ID"));
        }
        let info = HostInfo::new("Alujo", "Alujo", "", env!("CARGO_PKG_VERSION"))
            .map_err(|_| error("host metadata"))?;
        let mut instance =
            PluginInstance::<Handlers>::new(|_| Requests::default(), |_| (), &entry, &id, &info)
                .map_err(|_| error("plugin initialization"))?;
        let handle = instance.plugin_handle();
        let ports = handle
            .get_extension::<PluginAudioPorts>()
            .ok_or_else(|| error("no audio ports"))?;
        let instrument = ports.count(&handle, true) == 0;
        let output_count = ports.count(&handle, false) as usize;
        if ports.count(&handle, true) > 1 || output_count > 32 || plugin.bus >= output_count {
            return Err(error("unsupported audio layout"));
        }
        let mut mono = false;
        for input in [true, false] {
            for i in 0..ports.count(&handle, input) {
                let mut buf = AudioPortInfoBuffer::new();
                let count = ports
                    .get(&handle, i, input, &mut buf)
                    .ok_or_else(|| error("no bus"))?
                    .channel_count as usize;
                if instrument && output_count == 1 && count == 1 && plan.channels == 2 {
                    mono = true
                } else if count != plan.channels {
                    return Err(error("nonmatching audio bus"));
                }
            }
        }
        let mut midi = false;
        if instrument {
            let extension = handle
                .get_extension::<PluginNotePorts>()
                .ok_or_else(|| error("no note input"))?;
            let mut buf = NotePortInfoBuffer::new();
            let notes = extension
                .get(&handle, 0, true, &mut buf)
                .ok_or_else(|| error("no note port"))?;
            midi = !notes.supported_dialects.supports(NoteDialect::Clap);
            if midi && !notes.supported_dialects.supports(NoteDialect::Midi) {
                return Err(error("unsupported note dialect"));
            }
        }
        let processor = instance
            .activate(
                |_, _| (),
                PluginAudioConfiguration {
                    sample_rate: plan.rate as f64,
                    min_frames_count: plan.frames as u32,
                    max_frames_count: plan.frames as u32,
                },
            )
            .map_err(|_| error("activate"))?
            .start_processing()
            .map_err(|_| error("start processing"))?;
        let h = instance.plugin_handle();
        let latency = h.get_extension::<PluginLatency>().map_or(0, |l| l.get(&h));
        if plugin.expected_latency.is_some_and(|v| v != latency) {
            instance.deactivate(processor.stop_processing());
            return Err(error("uncompensated plugin latency"));
        }
        Ok(Self {
            mono,
            instrument,
            midi,
            latency,
            output_count,
            bus: plugin.bus,
            buffers: vec![0.; output_count * plan.channels * plan.frames],
            processor: Some(processor),
            instance,
            inputs: AudioPorts::with_capacity(plan.channels, 1),
            outputs: AudioPorts::with_capacity(plan.channels * output_count, output_count),
            automation: EventBuffer::with_capacity(MAX_EVENTS),
        })
    }

    fn check_latency(&mut self) -> io::Result<()> {
        let h = self.instance.plugin_handle();
        if h.get_extension::<PluginLatency>().map_or(0, |l| l.get(&h)) != self.latency {
            return Err(error("CLAP latency changed during processing"));
        }
        Ok(())
    }
    fn describe(&mut self, d: &mut Descriptor) -> io::Result<()> {
        let h = self.instance.plugin_handle();
        d.latency = self.latency;
        d.instrument = self.instrument;
        d.outputs = self.output_count;
        d.state = h.get_extension::<PluginState>().is_some();
        if let Some(params) = h.get_extension::<PluginParams>() {
            let mut buf = ParamInfoBuffer::new();
            let n = params.count(&h);
            if n > 4096 {
                return Err(error("too many parameters"));
            }
            for i in 0..n {
                let p = params
                    .get_info(&h, i, &mut buf)
                    .ok_or_else(|| error("parameter descriptor"))?;
                if p.flags
                    .intersects(ParamInfoFlags::IS_HIDDEN | ParamInfoFlags::IS_READONLY)
                    || p.min_value == p.max_value
                {
                    continue;
                }
                let name = String::from_utf8_lossy(p.name).into_owned();
                let text = |value| {
                    params
                        .value_to_text(&h, p.id, value, &mut [0; 128])
                        .map(|s| String::from_utf8_lossy(s).into_owned())
                        .unwrap_or_default()
                };
                let mut programs = vec![];
                if p.flags.contains(ParamInfoFlags::IS_STEPPED)
                    && matches!(
                        name.to_ascii_lowercase().as_str(),
                        "program" | "preset" | "program change"
                    )
                    && (1.0..=1023.0).contains(&(p.max_value - p.min_value))
                {
                    for n in 0..=(p.max_value - p.min_value) as u32 {
                        let v = p.min_value + f64::from(n);
                        let title = text(v);
                        if !title.is_empty() {
                            programs.push((title, v));
                        }
                    }
                }
                d.params.push(ParamInfo {
                    programs,
                    display: text(p.default_value),
                    unit: String::new(),
                    id: p.id.get(),
                    name,
                    min: p.min_value,
                    max: p.max_value,
                    default: p.default_value,
                    step: if p.flags.contains(ParamInfoFlags::IS_STEPPED) {
                        1.
                    } else {
                        0.
                    },
                });
            }
        }
        Ok(())
    }
}
impl Stage for Effect {
    fn control(&mut self, kind: u32, mut data: &[u8]) -> io::Result<Vec<u8>> {
        #[cfg(windows)]
        if kind == alujo_plugin_bridge::EDITOR {
            return window::clap(self);
        }
        let h = self.instance.plugin_handle();
        let state = h
            .get_extension::<PluginState>()
            .ok_or_else(|| error("no plugin state"))?;
        match kind {
            SAVE => {
                let mut bytes = vec![0; alujo_plugin_bridge::MAX_STATE + 1];
                let mut w = io::Cursor::new(bytes.as_mut_slice());
                state.save(&h, &mut w).map_err(|_| error("save failed"))?;
                let len = w.position() as usize;
                if len > alujo_plugin_bridge::MAX_STATE {
                    return Err(error("oversized CLAP state"));
                }
                bytes.truncate(len);
                Ok(bytes)
            }
            RESTORE => {
                state
                    .load(&h, &mut data)
                    .map_err(|_| error("restore failed"))?;
                self.check_latency()?;
                Ok(vec![])
            }
            _ => Err(error("unsupported control")),
        }
    }
    fn service(&mut self) -> io::Result<()> {
        let (callback, restart) = self
            .instance
            .access_shared_handler(|s| (s.callback.swap(false, AcqRel), s.restart.load(Acquire)));
        if restart {
            return Err(error("plugin requested a reconfiguration"));
        }
        if callback {
            self.instance.call_on_main_thread_callback()
        }
        Ok(())
    }
    fn process(
        &mut self,
        n: usize,
        stage: u32,
        audio: &mut [f32],
        scratch: &mut [f32],
        params: &[Parameter],
        output: &mut Vec<Parameter>,
    ) -> io::Result<()> {
        self.service()?;
        self.automation.clear();
        for e in params.iter().filter(|e| e.stage == stage) {
            if let Some((key, on, velocity, id)) = e.as_note() {
                let target = Pckn::new(0u16, 0u16, u16::from(key), id);
                if self.midi {
                    self.automation.push(&MidiEvent::new(
                        e.frame,
                        0,
                        [
                            if on { 144 } else { 128 },
                            key,
                            ((velocity * 127. + 0.5) as u8).max(u8::from(on)),
                        ],
                    ));
                } else if on {
                    self.automation
                        .push(&NoteOnEvent::new(e.frame, target, velocity));
                } else {
                    self.automation
                        .push(&NoteOffEvent::new(e.frame, target, velocity));
                }
                continue;
            }
            self.automation.push(&ParamValueEvent::new(
                e.frame,
                ClapId::new(e.id),
                Pckn::match_all(),
                e.value,
            ));
        }
        scratch.fill(0.);
        let input = self
            .inputs
            .with_input_buffers((!self.instrument).then_some(AudioPortBuffer {
                channels: AudioPortBufferType::f32_input_only(
                    audio.chunks_exact_mut(n).map(InputChannel::variable),
                ),
                latency: 0,
            }));
        self.buffers.fill(0.);
        let mut out = self.outputs.with_output_buffers(
            self.buffers[..if self.mono {
                n
            } else {
                scratch.len() * self.output_count
            }]
                .chunks_exact_mut(if self.mono { n } else { scratch.len() })
                .map(|port| AudioPortBuffer {
                    channels: AudioPortBufferType::f32_output_only(port.chunks_exact_mut(n)),
                    latency: 0,
                }),
        );
        let mut feedback = Feedback {
            stage,
            events: output,
        };
        self.processor
            .as_mut()
            .ok_or_else(|| error("inactive plugin"))?
            .process(
                &input,
                &mut out,
                &self.automation.as_input(),
                &mut OutputEvents::from_buffer(&mut feedback),
                None,
                None,
            )
            .map_err(|_| error("plugin process failed"))?;
        self.check_latency()?;
        let start = self.bus * scratch.len();
        if self.mono {
            scratch[..n].copy_from_slice(&self.buffers[..n]);
            scratch[n..].copy_from_slice(&self.buffers[..n]);
        } else {
            scratch.copy_from_slice(&self.buffers[start..start + audio.len()]);
        }
        if scratch.iter().any(|x| !x.is_finite()) {
            return Err(error("nonfinite plugin output"));
        }
        audio.copy_from_slice(scratch);
        Ok(())
    }
}

impl Drop for Effect {
    fn drop(&mut self) {
        if let Some(processor) = self.processor.take() {
            self.instance.deactivate(processor.stop_processing())
        }
    }
}

#[allow(unsafe_code)]
fn scan(p: &Plugin, plan: &Plan) -> io::Result<Vec<Descriptor>> {
    #[cfg(windows)]
    if vst::matches(p) {
        return vst::scan(p, plan);
    }
    if !p
        .path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("clap"))
    {
        return Err(error("unsupported format"));
    }
    // SAFETY: the disposable scanner has the same ABI requirements as Effect::load.
    let entry = unsafe { PluginEntry::load(&p.path) }.map_err(|_| error("CLAP load failed"))?;
    let factory = entry
        .get_plugin_factory()
        .ok_or_else(|| error("missing CLAP factory"))?;
    let text = |s: Option<&std::ffi::CStr>| {
        s.map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let mut list = vec![];
    for desc in factory.plugin_descriptors().take(4096) {
        let mut d = Descriptor {
            id: text(desc.id()),
            name: text(desc.name()),
            vendor: text(desc.vendor()),
            version: text(desc.version()),
            params: vec![],
            state: false,
            instrument: false,
            latency: 0,
            outputs: 1,
        };
        if let Ok(mut e) = Effect::load(
            &Plugin {
                bus: 0,
                expected_latency: None,
                path: p.path.clone(),
                id: d.id.clone(),
            },
            plan,
        ) && e.describe(&mut d).is_ok()
            && d.valid()
        {
            list.push(d)
        }
    }
    Ok(list)
}
fn stage(p: &Plugin, plan: &Plan) -> io::Result<Box<dyn Stage>> {
    #[cfg(windows)]
    if vst::matches(p) {
        return vst::load(p, plan);
    }
    Ok(Box::new(Effect::load(p, plan)?))
}
struct Chain {
    scan: Option<Vec<Descriptor>>,
    effects: Vec<Box<dyn Stage>>,
    frames: usize,
    scratch: Vec<f32>,
}
impl Chain {
    fn load(plan: &Plan) -> io::Result<Self> {
        if let [p] = plan.chain.as_slice()
            && p.id == SCAN
        {
            return Ok(Self {
                scan: Some(scan(p, plan)?),
                effects: vec![],
                frames: plan.frames,
                scratch: vec![],
            });
        }
        let effects = plan
            .chain
            .iter()
            .map(|p| stage(p, plan))
            .collect::<io::Result<_>>()?;
        Ok(Self {
            scan: None,
            effects,
            frames: plan.frames,
            scratch: vec![0.; plan.frames * plan.channels],
        })
    }
}
impl Processor for Chain {
    fn control(&mut self, kind: u32, data: &[u8]) -> io::Result<Vec<u8>> {
        match (kind, &self.scan, self.effects.as_mut_slice()) {
            (DESCRIBE, Some(list), _) => Ok(serde_json::to_vec(list)?),
            (alujo_plugin_bridge::RESTORE_STAGE..=199, None, stages) => stages
                .get_mut((kind - alujo_plugin_bridge::RESTORE_STAGE) as usize)
                .ok_or_else(|| error("invalid stage"))?
                .control(RESTORE, data),
            (_, None, [e]) => e.control(kind, data),
            _ => Err(error("invalid host command")),
        }
    }
    fn idle(&mut self) -> io::Result<()> {
        for effect in &mut self.effects {
            effect.service()?
        }
        Ok(())
    }
    fn render(
        &mut self,
        audio: &mut [f32],
        params: &[Parameter],
        output: &mut Vec<Parameter>,
    ) -> io::Result<()> {
        for (i, effect) in self.effects.iter_mut().enumerate() {
            effect.process(
                self.frames,
                i as u32,
                audio,
                &mut self.scratch,
                params,
                output,
            )?;
        }

        Ok(())
    }
}
fn main() -> io::Result<()> {
    serve(Chain::load)
}
