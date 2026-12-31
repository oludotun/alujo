//! Tempo in sample space. A ramp linear in beats is exponential in time.
//! Cut intervals at automation anchors even inside a 16-sample period.
use crate::dsp::blend;
use alujo_dsp::math::wide::{exp, expm1};
use alujo_model::model::Project;
use alujo_time::{TempoMap, Tick};
use std::sync::Arc;

#[derive(Clone, Default)]
pub struct TempoClock(Arc<[Segment]>);
struct Segment {
    start: usize,
    beat: f64,
    bpm: f64,
    slope: f64,
    per_frame: f64,
}
impl TempoClock {
    pub fn new(p: &Project, map: &TempoMap) -> Self {
        let ppq = alujo_time::PPQ as f64;
        Self(
            p.tempo
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    let bpm = t.bpm.as_bpm();
                    let slope = if t.linear
                        && let Some(next) = p.tempo.get(i + 1)
                    {
                        (next.bpm.as_bpm() - bpm) * ppq / ((next.at - t.at) as f64)
                    } else {
                        0.
                    };
                    Segment {
                        start: map.frame_at(Tick(t.at)).0 as usize,
                        beat: t.at as f64 / ppq,
                        bpm,
                        slope,
                        per_frame: 1. / (60. * p.sample_rate as f64),
                    }
                })
                .collect(),
        )
    }
    fn segment(&self, frame: usize) -> &Segment {
        &self.0[self
            .0
            .partition_point(|s| s.start <= frame)
            .saturating_sub(1)]
    }
    pub fn bpm(&self, frame: usize) -> f64 {
        let s = self.segment(frame);
        if s.slope == 0. {
            s.bpm
        } else {
            s.bpm * exp((frame - s.start) as f64 * s.per_frame * s.slope)
        }
    }
    pub fn beats(&self, frame: usize) -> f64 {
        let s = self.segment(frame);
        let dt = (frame - s.start) as f64 * s.per_frame;
        s.beat
            + s.bpm
                * if s.slope == 0. {
                    dt
                } else {
                    expm1(dt * s.slope) / s.slope
                }
    }
    pub fn dynamic(&self) -> bool {
        self.0.len() > 1
    }
    pub fn horizon(&self, time: usize, end: usize) -> usize {
        let i = self.0.partition_point(|s| s.start <= time);
        if let Some(next) = self.0.get(i) {
            // Approach the old BPM up to the last sample before a step.
            if next.start <= end && self.0[i - 1].slope == 0. {
                return (next.start - 1).max(time + 1);
            }
            end.min(next.start)
        } else {
            end
        }
    }
}
pub fn horizon(lanes: &[Curve], time: usize) -> usize {
    let mut end = time + 16 - time % 16;
    for l in lanes {
        let next = l.points.partition_point(|(at, _)| *at <= time);
        if let Some(&(at, _)) = l.points.get(next) {
            end = end.min(at)
        }
    }
    end
}
#[derive(Clone, PartialEq)]
pub struct Curve {
    pub key: String,
    points: Vec<(usize, f64)>,
}
impl Curve {
    pub fn anchors(&self) -> &[(usize, f64)] {
        &self.points
    }
    pub fn value(&self, time: usize) -> f64 {
        let i = self.points.partition_point(|&(frame, _)| frame <= time);
        let (a, x) = self.points[i.saturating_sub(1)];
        if i == 0 || i == self.points.len() {
            return x;
        }
        let (b, y) = self.points[i];
        blend(x, y, (time - a) as f64 / (b - a) as f64)
    }
}
pub fn lanes(p: &Project, map: &TempoMap, id: &str) -> Vec<Curve> {
    p.lanes
        .values()
        .filter(|l| l.target == id)
        .map(|l| Curve {
            key: l.param.clone(),
            points: l
                .points
                .iter()
                .map(|a| (map.frame_at(Tick(a.at)).0 as usize, a.value))
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::abs;
    use alujo_model::model::Tempo;
    use alujo_time::PPQ;
    #[test]
    fn exponential_clock_reaches_musical_midpoint_and_endpoint() {
        let mut p = Project::default();
        p.tempo[0].linear = true;
        p.tempo.push(Tempo {
            at: PPQ * 2,
            bpm: alujo_time::MicroBpm::from_bpm(240.),
            linear: false,
            ..Default::default()
        });
        let map = p.tempo_map().unwrap();
        let clock = TempoClock::new(&p, &map);
        let midpoint = map.frame_at(Tick(PPQ)).0 as usize;
        assert!(abs(clock.bpm(midpoint) - 180.) < 0.01);
        assert!(abs(clock.beats(midpoint) - 1.) < 0.0001);
        assert_eq!(clock.bpm(33271), 240.);
        assert_eq!(clock.beats(33271), 2.);
    }
}
