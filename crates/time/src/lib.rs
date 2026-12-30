//! Musical time. Beat positions are measured in quarter notes.
use alujo_dsp::math::wide::{expm1, floor, log1p};

pub const PPQ: i64 = 15_360;

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Tick(pub i64);
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Frame(pub i64);
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct MicroBpm(pub i64);

impl MicroBpm {
    pub fn from_bpm(value: f64) -> Self {
        Self((value * 1_000_000.0 + 0.5) as i64)
    }
    pub fn as_bpm(self) -> f64 {
        self.0 as f64 / 1_000_000.0
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Curve {
    Step,
    Linear,
}

#[derive(Debug, Copy, Clone)]
pub struct TempoPoint {
    pub at: Tick,
    pub bpm: MicroBpm,
    /// Curve from this point to the next. The final tempo holds indefinitely.
    pub curve: Curve,
}

#[derive(Debug, PartialEq, Eq)]
pub enum MapError {
    ZeroRate,
    MissingOrigin,
    NonPositiveTempo(usize),
    Unordered(usize),
}

struct Segment {
    start: Tick,
    seconds: f64,
    bpm: f64,
    slope: f64,
}

impl Segment {
    fn time_at(&self, tick: Tick) -> f64 {
        let beats = (tick.0 - self.start.0) as f64 / PPQ as f64;
        // log1p and expm1 retain precision for ramps close to a constant.
        self.seconds
            + if self.slope == 0.0 || beats < 0.0 {
                60.0 * beats / self.bpm
            } else {
                60.0 / self.slope * log1p(self.slope * beats / self.bpm)
            }
    }

    fn tick_at(&self, seconds: f64) -> Tick {
        let elapsed = seconds - self.seconds;
        let beats = if self.slope == 0.0 || elapsed < 0.0 {
            elapsed * self.bpm / 60.0
        } else {
            self.bpm / self.slope * expm1(self.slope * elapsed / 60.0)
        };
        Tick(self.start.0.saturating_add(half_up(beats * PPQ as f64)))
    }
}

fn half_up(x: f64) -> i64 {
    let base = floor(x);
    (if x - base >= 0.5 { base + 1.0 } else { base }) as i64
}

pub struct TempoMap {
    rate: u32,
    segments: Vec<Segment>,
}

impl TempoMap {
    /// Require an origin and strictly increasing points. Pre-roll uses the initial tempo.
    pub fn new(rate: u32, points: &[TempoPoint]) -> Result<Self, MapError> {
        if rate == 0 {
            return Err(MapError::ZeroRate);
        }
        if points.first().map(|p| p.at) != Some(Tick(0)) {
            return Err(MapError::MissingOrigin);
        }
        for (i, p) in points.iter().enumerate() {
            if p.bpm.0 <= 0 {
                return Err(MapError::NonPositiveTempo(i));
            }
            if i > 0 && p.at <= points[i - 1].at {
                return Err(MapError::Unordered(i));
            }
        }
        let mut segments: Vec<Segment> = Vec::with_capacity(points.len());
        for (i, p) in points.iter().enumerate() {
            let seconds = segments.last().map_or(0.0, |s| s.time_at(p.at));
            let mut slope = 0.0;
            if let (Curve::Linear, Some(next)) = (p.curve, points.get(i + 1)) {
                let beats = (next.at.0 - p.at.0) as f64 / PPQ as f64;
                let k = (next.bpm.0 - p.bpm.0) as f64 / 1e6 / beats;
                if !(-1e-9 < k && k < 1e-9) {
                    slope = k;
                }
            }
            segments.push(Segment {
                start: p.at,
                seconds,
                bpm: p.bpm.0 as f64 / 1e6,
                slope,
            });
        }
        Ok(Self { rate, segments })
    }

    pub fn frame_at(&self, tick: Tick) -> Frame {
        let i = self
            .segments
            .partition_point(|s| s.start <= tick)
            .saturating_sub(1);
        Frame(half_up(self.segments[i].time_at(tick) * self.rate as f64))
    }

    pub fn tick_at(&self, frame: Frame) -> Tick {
        let seconds = frame.0 as f64 / self.rate as f64;
        let i = self
            .segments
            .partition_point(|s| s.seconds <= seconds)
            .saturating_sub(1);
        self.segments[i].tick_at(seconds)
    }
}
