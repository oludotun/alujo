//! Windows test host for the two pinned, trusted gain examples only.
//! The parent never loads a plug-in DLL.
use super::{Block, Effect};
use clack_host::{factory::plugin::PluginFactory, prelude::*};
use std::{path::Path, ptr};
use vst3::{
    ComPtr, Interface,
    Steinberg::{Vst::*, *},
};

struct Handlers;
struct Shared;
impl SharedHandler<'_> for Shared {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {}
}
impl HostHandlers for Handlers {
    type Shared<'a> = Shared;
    type MainThread<'a> = ();
    type AudioProcessor<'a> = ();
}

struct Clap {
    processor: Option<StartedPluginAudioProcessor<Handlers>>,
    instance: PluginInstance<Handlers>,
    inputs: AudioPorts,
    outputs: AudioPorts,
    events: EventBuffer,
    produced: EventBuffer,
}
impl Clap {
    fn load(path: &Path, n: usize) -> Self {
        // SAFETY: the harness builds the known gain fixture and loads it only in a child.
        let entry = unsafe { PluginEntry::load(path) }.unwrap();
        let factory = entry.get_factory::<PluginFactory>().unwrap();
        let desc = factory.plugin_descriptor(0).unwrap();
        let info = HostInfo::new("Alujo", "Alujo", "", "0.1").unwrap();
        let mut instance =
            PluginInstance::new(|_| Shared, |_| (), &entry, desc.id().unwrap(), &info).unwrap();
        let processor = instance
            .activate(
                |_, _| (),
                PluginAudioConfiguration {
                    sample_rate: 48000.,
                    min_frames_count: n as u32,
                    max_frames_count: n as u32,
                },
            )
            .unwrap()
            .start_processing()
            .unwrap();
        Self {
            instance,
            processor: Some(processor),
            inputs: AudioPorts::with_capacity(2, 1),
            outputs: AudioPorts::with_capacity(2, 1),
            events: EventBuffer::with_capacity(1),
            produced: EventBuffer::with_capacity(16),
        }
    }
}
impl Effect for Clap {
    fn process(&mut self, b: &mut Block, n: usize) {
        let input = self.inputs.with_input_buffers([AudioPortBuffer {
            channels: AudioPortBufferType::f32_input_only(
                b.input
                    .iter_mut()
                    .map(|x| InputChannel::variable(&mut x[..n])),
            ),
            latency: 0,
        }]);
        let mut output = self.outputs.with_output_buffers([AudioPortBuffer {
            channels: AudioPortBufferType::f32_output_only(
                b.output.iter_mut().map(|x| &mut x[..n]),
            ),
            latency: 0,
        }]);
        self.produced.clear();
        self.processor
            .as_mut()
            .unwrap()
            .process(
                &input,
                &mut output,
                &self.events.as_input(),
                &mut self.produced.as_output(),
                None,
                None,
            )
            .unwrap();
    }
}
impl Drop for Clap {
    fn drop(&mut self) {
        self.instance
            .deactivate(self.processor.take().unwrap().stop_processing());
    }
}

struct Vst {
    processor: ComPtr<IAudioProcessor>,
    component: ComPtr<IComponent>,
    // Drop after all COM references to this DLL.
    _library: libloading::Library,
}
impl Vst {
    fn load(path: &Path, n: usize) -> Self {
        // SAFETY: pinned Windows VST3 gain fixture, class zero is the component.
        // All pointer outputs start null, and successful COM calls transfer one ref.
        unsafe {
            let library = libloading::Library::new(path).unwrap();
            let init = library
                .get::<unsafe extern "system" fn() -> bool>(b"InitDll")
                .unwrap();
            assert!(init());
            let get = library
                .get::<unsafe extern "system" fn() -> *mut IPluginFactory>(b"GetPluginFactory")
                .unwrap();
            let factory = ComPtr::from_raw(get()).unwrap();
            let mut class: PClassInfo = std::mem::zeroed();
            assert_eq!(factory.getClassInfo(0, &mut class), kResultOk);
            let mut raw = ptr::null_mut();
            assert_eq!(
                factory.createInstance(
                    class.cid.as_ptr(),
                    IComponent::IID.as_ptr().cast(),
                    &mut raw
                ),
                kResultOk
            );
            let component = ComPtr::<IComponent>::from_raw(raw.cast()).unwrap();
            assert_eq!(component.initialize(ptr::null_mut()), kResultOk);
            let processor = component.cast::<IAudioProcessor>().unwrap();
            let mut setup = ProcessSetup {
                processMode: 0,
                symbolicSampleSize: 0,
                maxSamplesPerBlock: n as i32,
                sampleRate: 48000.,
            };
            assert_eq!(processor.setupProcessing(&mut setup), kResultOk);
            assert_eq!(component.setActive(1), kResultOk);
            assert_eq!(processor.setProcessing(1), kResultOk);
            Self {
                processor,
                component,
                _library: library,
            }
        }
    }
}
impl Effect for Vst {
    fn process(&mut self, b: &mut Block, n: usize) {
        let mut src = b.input.each_mut().map(|c| c.as_mut_ptr());
        let mut dst = b.output.each_mut().map(|c| c.as_mut_ptr());
        let bus = |channels| AudioBusBuffers {
            numChannels: 2,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 {
                channelBuffers32: channels,
            },
        };
        let mut input = bus(src.as_mut_ptr());
        let mut output = bus(dst.as_mut_ptr());
        let mut data = ProcessData {
            processMode: 0,
            symbolicSampleSize: 0,
            numSamples: n as i32,
            numInputs: 1,
            numOutputs: 1,
            inputs: &mut input,
            outputs: &mut output,
            inputParameterChanges: ptr::null_mut(),
            outputParameterChanges: ptr::null_mut(),
            inputEvents: ptr::null_mut(),
            outputEvents: ptr::null_mut(),
            processContext: ptr::null_mut(),
        };
        // SAFETY: both planar stereo arrays live until process returns, n <= 128.
        unsafe {
            assert_eq!(self.processor.process(&mut data), kResultOk);
        }
    }
}
impl Drop for Vst {
    fn drop(&mut self) {
        // SAFETY: instance is active and owns the library, no concurrent processing.
        unsafe {
            self.processor.setProcessing(0);
            self.component.setActive(0);
            self.component.terminate();
        }
    }
}

pub fn chain(path: &Path, n: usize, count: usize) -> Vec<Box<dyn Effect>> {
    (0..count)
        .map(|_| -> Box<dyn Effect> {
            if path.extension().unwrap() == "clap" {
                Box::new(Clap::load(path, n))
            } else {
                Box::new(Vst::load(path, n))
            }
        })
        .collect()
}
