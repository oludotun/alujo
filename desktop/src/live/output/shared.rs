//! WASAPI shared mode. Keep Windows' existing mix format and engine period.
//! Write one period plus a quarter period of slack, instead of filling every
//! free frame of the endpoint buffer with audio which can no longer be edited.
use super::*;
use wasapi::{DeviceEnumerator, Direction, SampleType, StreamMode};
type ResultBox<T> = Result<T, Box<dyn std::error::Error>>;

pub fn open(id: String, rate: u32, bus: &Arc<Bus>) -> Result<exclusive::Driver, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let closed = stop.clone();
    let (tx, rx) = mpsc::channel();
    let bus = bus.clone();
    let thread = thread::spawn(move || {
        if let Err(e) = run(&id, rate, &bus, &closed, &tx) {
            if bus.shared.load(Acquire) {
                bus.failed.store(true, Release);
            }
            let _ = tx.send(Err(e.to_string()));
        }
    });
    let driver = exclusive::Driver {
        stop,
        thread: Some(thread),
    };
    rx.recv().map_err(|_| "Shared output stopped")??;
    Ok(driver)
}

fn run(
    id: &str,
    rate: u32,
    bus: &Bus,
    stop: &AtomicBool,
    ready: &mpsc::Sender<Result<(), String>>,
) -> ResultBox<()> {
    windows_core::init_mta()?;
    let device = DeviceEnumerator::new()?.get_device(id)?;
    let mut client = device.get_iaudioclient()?;
    let format = client.get_mixformat()?;
    if format.get_samplespersec() != rate
        || format.get_blockalign() != 8
        || format.get_bitspersample() != 32
        || !matches!(format.get_subformat()?, SampleType::Float)
    {
        return Err("Use the general output adapter for format conversion".into());
    }
    let (period, _) = client.get_device_period()?;
    let n = ((period * rate as i64 + 5_000_000) / 10_000_000) as usize;
    client.initialize_client(
        &format,
        Direction::Render,
        StreamMode::EventsShared {
            autoconvert: false,
            buffer_duration_hns: 0,
        },
        None,
    )?;
    let capacity = client.get_buffer_size()? as usize;
    let target = n + n.div_ceil(4);
    if n == 0 || target > capacity || target > DEPTH * FRAMES {
        return Err("Unsupported shared period".into());
    }
    let event = client.set_get_eventhandle()?;
    let render = client.get_audiorenderclient()?;
    let clock = client.get_audioclock()?;
    let frequency = clock.get_frequency()?;
    if frequency == 0 {
        return Err("Invalid endpoint clock".into());
    }
    let reported = (client.get_stream_latency()?.max(0) as usize).div_ceil(10);
    let mut output = vec![0f32; target * 2];
    let mut bytes = vec![0u8; target * 8];
    let mut reader = Reader::default();
    let _priority = super::super::priority::ProAudio::enter();
    render.write_to_device(&bytes, None)?;
    let mut written = target as u64;
    client.start_stream()?;
    bus.shared.store(true, Release);
    bus.stream_us.store(reported, Release);
    bus.buffer.store(n, Release);
    ready.send(Ok(()))?;
    while !stop.load(Acquire) {
        event.wait_for_event(500)?;
        let start = Instant::now();
        let padding = client.get_current_padding()? as usize;
        let frames = target.saturating_sub(padding);
        if frames == 0 {
            continue;
        }
        // Same clock and stream delay as CPAL's output timestamp. Include
        // frames no longer counted by padding but still ahead of the DAC.
        let (pos, _) = clock.get_position()?;
        let pending = (written as u128 * 1_000_000 / rate as u128)
            .saturating_sub(pos as u128 * 1_000_000 / frequency as u128)
            as usize;
        bus.latency.store(
            reported + pending.max(padding * 1_000_000 / rate as usize),
            Release,
        );
        if padding == 0 && bus.playing.load(Acquire) && !bus.done.load(Acquire) {
            bus.deadlines.fetch_add(1, Relaxed);
        }
        let mut result = Ok(());
        let allocations = audit(|| {
            let data = &mut output[..frames * 2];
            reader.read(bus, data, 2);
            for (chunk, sample) in bytes.chunks_exact_mut(4).zip(data.iter()) {
                chunk.copy_from_slice(&sample.to_le_bytes());
            }
            result = render.write_to_device(&bytes[..frames * 8], None);
        });
        bus.observe(start, allocations, frames, rate);
        result?;
        written += frames as u64;
    }
    client.stop_stream()?;
    Ok(())
}
