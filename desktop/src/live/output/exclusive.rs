//! Optional Windows event-driven output. Exclusive endpoints are never
//! opened by automatic selection or by capability inspection.
use super::*;
use wasapi::{AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

pub const PREFIX: &str = "WASAPI exclusive · ";
type Res<T> = Result<T, Box<dyn std::error::Error>>;
fn negotiate(client: &AudioClient, rate: u32, frames: u32) -> Res<(WaveFormat, bool, i64)> {
    for (stored, valid, float) in [
        (32, 32, true),
        (32, 24, false),
        (24, 24, false),
        (16, 16, false),
        (32, 32, false),
    ] {
        let format = WaveFormat::new(
            stored,
            valid,
            if float {
                SampleType::Float
            } else {
                SampleType::Int
            },
            rate as usize,
            2,
            None,
        );
        if let Ok(found) = client.is_supported_exclusive_with_quirks(&format) {
            let period = client.calculate_aligned_period_near(
                (i64::from(frames) * 10_000_000 + rate as i64 / 2) / rate as i64,
                Some(128),
                &found,
            )?;
            let is_float = matches!(found.get_subformat()?, SampleType::Float);
            return Ok((found, is_float, period));
        }
    }
    Err("No supported stereo format at the project sample rate".into())
}
/// Read-only endpoint query. Does not call Initialize, Start or SetVolume.
pub fn capabilities(rate: u32) -> Vec<Value> {
    thread::spawn(move||{
        let mut devices=Vec::new();
        if windows_core::init_mta().is_err(){return devices}
        let Ok(enumerator)=DeviceEnumerator::new()else{return devices};
        let Ok(outputs)=enumerator.get_device_collection(Direction::Render)else{return devices};
        for d in (&outputs).into_iter().flatten(){
            let Ok(name)=d.get_friendlyname()else{continue};
            let Ok(client)=d.get_iaudioclient()else{continue};
            let Ok((_,min))=client.get_device_period()else{continue};
            let aligned=negotiate(&client,rate,FRAMES as u32).ok().map(|(_,_,period)|(period*rate as i64+5_000_000)/10_000_000);
            devices.push(json!({"name":format!("{PREFIX}{name}"),"minimum_frames":(min*rate as i64+9_999_999)/10_000_000,"aligned_frames":aligned,"rate":rate}))
        }
        devices
    }).join().unwrap_or_default()
}
pub struct Driver {
    pub(super) stop: Arc<AtomicBool>,
    pub(super) thread: Option<thread::JoinHandle<()>>,
}
impl Drop for Driver {
    fn drop(&mut self) {
        self.stop.store(true, Release);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}
pub fn open(name: &str, rate: u32, frames: u32, bus: &Arc<Bus>) -> Result<Driver, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let closed = stop.clone();
    let (tx, rx) = mpsc::channel();
    let endpoint = name.to_string();
    let bus = bus.clone();
    let thread = thread::spawn(move || {
        if let Err(e) = run(&endpoint, rate, frames, &bus, &closed, &tx) {
            bus.failed.store(true, Release);
            let _ = tx.send(Err(format!("Exclusive output failed. {e}")));
        }
    });
    let driver = Driver {
        stop,
        thread: Some(thread),
    };
    rx.recv().map_err(|_| "Exclusive output stopped")??;
    Ok(driver)
}
fn run(
    name: &str,
    rate: u32,
    frames: u32,
    bus: &Bus,
    stop: &AtomicBool,
    ready: &mpsc::Sender<Result<(), String>>,
) -> Res<()> {
    windows_core::init_mta()?;
    let device = DeviceEnumerator::new()?
        .get_device_collection(Direction::Render)?
        .get_device_with_name(name)?;
    let mut client = device.get_iaudioclient()?;
    let (format, float, period_hns) = negotiate(&client, rate, frames)?;
    client.initialize_client(
        &format,
        Direction::Render,
        StreamMode::EventsExclusive { period_hns },
        None,
    )?;
    let n = client.get_buffer_size()? as usize;
    let width = format.get_blockalign() as usize / 2;
    if !(2..=4).contains(&width) || (float && width != 4) || n == 0 || n > FRAMES * DEPTH {
        return Err("Invalid output format".into());
    }
    let event = client.set_get_eventhandle()?;
    let render = client.get_audiorenderclient()?;
    let mut samples = vec![0f32; n * 2];
    let mut bytes = vec![0u8; n * width * 2];
    let mut reader = Reader::default();
    let _priority = super::super::priority::ProAudio::enter();
    render.write_to_device(&bytes, None)?;
    // GetStreamLatency reports a stream maximum in 100 ns units. Use
    // at least one period for this event-driven double-buffered stream.
    let reported = (client.get_stream_latency().unwrap_or(0).max(0) as usize).div_ceil(10);
    let period = (n * 1_000_000).div_ceil(rate as usize);
    bus.stream_us.store(reported, Release);
    bus.latency.store(reported.max(period), Release);
    bus.buffer.store(n, Release);
    client.start_stream()?;
    ready.send(Ok(()))?;
    while !stop.load(Acquire) {
        event.wait_for_event(500)?;
        let now = Instant::now();
        let mut result = Ok(());
        let allocation = audit(|| {
            reader.read(bus, &mut samples, 2);
            for (dst, s) in bytes.chunks_exact_mut(width).zip(samples.iter()) {
                if float {
                    dst.copy_from_slice(&s.to_le_bytes());
                } else {
                    let word = (*s * 2147483648.) as i32;
                    dst.copy_from_slice(&word.to_le_bytes()[4 - width..]);
                }
            }
            result = render.write_to_device(&bytes, None);
        });
        bus.observe(now, allocation, n, rate);
        result?;
    }
    client.stop_stream()?;
    Ok(())
}
