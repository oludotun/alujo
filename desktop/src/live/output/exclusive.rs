//! Optional Windows padding-driven output. Exclusive endpoints are never
//! opened by automatic selection or by capability inspection.
use super::*;
use wasapi::{AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode, WaveFormat};

pub const PREFIX: &str = "WASAPI exclusive · ";
type Res<T> = Result<T, Box<dyn std::error::Error>>;
fn can_write(target: usize, padding: usize, period: usize) -> bool {
    target.saturating_sub(padding) >= period
}

fn wait_for_space(
    client: &AudioClient,
    target: usize,
    n: usize,
    stop: &AtomicBool,
) -> Res<Option<usize>> {
    let start = Instant::now();
    while !stop.load(Acquire) {
        let padding = client.get_current_padding()? as usize;
        if can_write(target, padding, n) {
            return Ok(Some(padding));
        }
        if start.elapsed() > Duration::from_millis(500) {
            return Err("Exclusive output stalled".into());
        }
        thread::sleep(Duration::from_micros(500));
    }
    Ok(None)
}

#[test]
fn bursts_cannot_consume_more_than_the_endpoint_has_drained() {
    let mut padding = 576usize;
    let mut writes = 0;
    for drained in [0, 16, 48, 80, 0, 0, 0, 0, 0, 0, 0, 0, 300, 0, 0] {
        padding -= drained;
        if can_write(576, padding, 144) {
            writes += 1;
            padding += 144;
        }
        assert!(padding <= 576);
    }
    assert_eq!(writes, 3);
    assert_eq!(padding, 564);
    assert!(!can_write(576, 600, 144));
}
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
    if period_hns <= 0 || period_hns > 10_000_000 {
        return Err("Invalid exclusive period".into());
    }
    // Event-mode drivers can issue a train of notifications only tens of
    // microseconds apart. Use the endpoint's actual free space as the clock.
    let n = ((period_hns * i64::from(rate) + 5_000_000) / 10_000_000) as usize;
    if n == 0 || n > FRAMES * DEPTH {
        return Err("Invalid output period".into());
    }
    let periods = exclusive_periods(rate as usize, n);
    client.initialize_client(
        &format,
        Direction::Render,
        StreamMode::PollingExclusive {
            period_hns,
            buffer_duration_hns: periods as i64 * period_hns,
        },
        None,
    )?;
    let capacity = client.get_buffer_size()? as usize;
    let width = format.get_blockalign() as usize / 2;
    if !(2..=4).contains(&width) || (float && width != 4) || capacity < 2 * n {
        return Err("Invalid output format".into());
    }
    let target = capacity.min(periods * n);
    let render = client.get_audiorenderclient()?;
    let mut samples = vec![0f32; n * 2];
    let mut bytes = vec![0u8; n * width * 2];
    let mut reader = Reader::default();
    let _priority = super::super::priority::ProAudio::enter();
    render.write_to_device(&vec![0u8; target * width * 2], None)?;
    let reported = (client.get_stream_latency().unwrap_or(0).max(0) as usize).div_ceil(10);
    let period = (n * 1_000_000).div_ceil(rate as usize);
    bus.stream_us.store(reported, Release);
    bus.latency.store(reported.max(period), Release);
    bus.buffer.store(n, Release);
    client.start_stream()?;
    ready.send(Ok(()))?;
    while !stop.load(Acquire) {
        let padding = wait_for_space(&client, target, n, stop)?;
        let Some(padding) = padding else { break };
        if padding == 0 && bus.playing.load(Acquire) && !bus.done.load(Acquire) {
            bus.deadlines.fetch_add(1, Relaxed);
        }
        bus.latency.store(
            reported.max(period) + (padding * 1_000_000).div_ceil(rate as usize),
            Release,
        );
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
