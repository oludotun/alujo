//! Headless CLAP effect chain. All library entry points live in this binary.
#![deny(unsafe_code)]
use alujo_plugin_bridge::{MAX_EVENTS, Parameter, Plan, Plugin, Processor, serve};
use clack_extensions::audio_ports::{AudioPortInfoBuffer, PluginAudioPorts};
use clack_host::{
    events::{
        event_types::ParamValueEvent,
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

struct Effect {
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
        for input in [true, false] {
            let mut buf = AudioPortInfoBuffer::new();
            if ports.count(&handle, input) != 1
                || ports
                    .get(&handle, 0, input, &mut buf)
                    .is_none_or(|p| p.channel_count as usize != plan.channels)
            {
                return Err(error(
                    "this host requires one matching input and output bus",
                ));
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
        Ok(Self {
            processor: Some(processor),
            instance,
            inputs: AudioPorts::with_capacity(plan.channels, 1),
            outputs: AudioPorts::with_capacity(plan.channels, 1),
            automation: EventBuffer::with_capacity(MAX_EVENTS),
        })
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
            self.automation.push(&ParamValueEvent::new(
                e.frame,
                ClapId::new(e.id),
                Pckn::match_all(),
                e.value,
            ));
        }
        scratch.fill(0.);
        let input = self.inputs.with_input_buffers([AudioPortBuffer {
            channels: AudioPortBufferType::f32_input_only(
                audio.chunks_exact_mut(n).map(InputChannel::variable),
            ),
            latency: 0,
        }]);
        let mut out = self.outputs.with_output_buffers([AudioPortBuffer {
            channels: AudioPortBufferType::f32_output_only(scratch.chunks_exact_mut(n)),
            latency: 0,
        }]);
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

struct Chain {
    effects: Vec<Effect>,
    frames: usize,
    scratch: Vec<f32>,
}
impl Chain {
    fn load(plan: &Plan) -> io::Result<Self> {
        let effects = plan
            .chain
            .iter()
            .map(|p| Effect::load(p, plan))
            .collect::<io::Result<_>>()?;
        Ok(Self {
            effects,
            frames: plan.frames,
            scratch: vec![0.; plan.frames * plan.channels],
        })
    }
}
impl Processor for Chain {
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
