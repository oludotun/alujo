//! Compile a solo listen path and stereo gain matrix. Control signals stay
//! available to processors even when they are excluded from the monitor mix.
use super::*;
use alujo_dsp::math::wide::{cos, sin};
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_4};

#[derive(Clone, Copy)]
pub(super) enum Pan {
    Legacy,
    Power,
    Stereo,
    Dual,
}
#[derive(Clone, Copy)]
pub(super) enum Matrix {
    Diagonal([f64; 2]),
    Stereo { left: [f64; 2], right: [f64; 2] },
}
fn power(position: f64) -> [f64; 2] {
    if position <= -1. {
        return [1., 0.];
    }
    if position >= 1. {
        return [0., 1.];
    }
    if position == 0. {
        return [FRAC_1_SQRT_2; 2];
    }
    let angle = (1. + position) * FRAC_PI_4;
    [cos(angle), sin(angle)]
}
impl Pan {
    pub fn new(p: &Project, track: Option<&Track>) -> Self {
        match track.map(|t| t.pan_mode.as_str()) {
            Some("dual") => Self::Dual,
            Some("stereo") => Self::Stereo,
            Some(_) if p.pan_law == "constant_power" => Self::Power,
            // A stereo master bus remains unity at centre.
            _ => Self::Legacy,
        }
    }
    pub fn matrix(self, pan: f64, right: f64, gain: f64) -> Matrix {
        let scale = |p: f64| power(p).map(|x| x * gain);
        match self {
            Self::Legacy => Matrix::Diagonal(balance(pan).map(|v| v * gain)),
            Self::Power => Matrix::Diagonal(scale(pan)),
            Self::Stereo => Matrix::Stereo {
                left: scale(2. * pan - 1.),
                right: scale(2. * pan + 1.),
            },
            Self::Dual => Matrix::Stereo {
                left: scale(pan),
                right: scale(right),
            },
        }
    }
}
impl Matrix {
    pub fn interpolate(self, b: Self, t: f64) -> Self {
        if t >= 1. {
            return b;
        }
        let lerp = |a: [f64; 2], b: [f64; 2]| [0, 1].map(|i| blend(a[i], b[i], t));
        match (self, b) {
            (Self::Diagonal(a), Self::Diagonal(b)) => Self::Diagonal(lerp(a, b)),
            (Self::Stereo { left: l, right: r }, Self::Stereo { left, right }) => Self::Stereo {
                left: lerp(l, left),
                right: lerp(r, right),
            },
            _ => b,
        }
    }
    pub fn process(self, x: Stereo) -> Stereo {
        match self {
            Self::Diagonal(g) => [0, 1].map(|i| (x[i] as f64 * g[i]) as f32),
            Self::Stereo { left, right } => {
                [0, 1].map(|i| (x[0] as f64 * left[i] + x[1] as f64 * right[i]) as f32)
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct Listen {
    audible: BTreeSet<String>,
    buses: BTreeSet<String>,
}
impl Listen {
    pub fn new(p: &Project) -> Self {
        let inputs: BTreeSet<String> = p
            .tracks
            .iter()
            .filter(|(_, t)| t.solo)
            .map(|(id, _)| id.clone())
            .collect();
        Self::from_tracks(p, inputs, true)
    }
    fn from_tracks(p: &Project, mut inputs: BTreeSet<String>, monitor: bool) -> Self {
        if inputs.is_empty() {
            return Self {
                audible: p.tracks.keys().cloned().chain(["master".into()]).collect(),
                buses: inputs,
            };
        }
        // Soloing a group includes its children. A parent retained only as
        // a signal route must not bring its other children into the mix.
        loop {
            let n = inputs.len();
            for (id, t) in &p.tracks {
                if inputs.contains(&t.output) {
                    inputs.insert(id.clone());
                }
            }
            if n == inputs.len() {
                break;
            }
        }
        let mut audible = inputs.clone();
        audible.insert("master".into());
        if !monitor {
            // Sampler regions routed to another strip bypass the ordinary
            // track output, so they need their own path to the master.
            for id in &inputs {
                for device in p.tracks[id]
                    .chain
                    .iter()
                    .filter_map(|k| p.devices.get(k))
                    .filter(|d| !d.bypass)
                {
                    audible.extend(device.regions.iter().filter_map(|r| r.bus.clone()));
                }
            }
        }
        audible.extend(
            p.tracks
                .iter()
                .filter(|(_, t)| monitor && t.solo_safe)
                .map(|(k, _)| k.clone()),
        );
        loop {
            let n = audible.len();
            for (id, t) in &p.tracks {
                if audible.contains(id) {
                    audible.insert(t.output.clone());
                }
            }
            for send in p.sends.values() {
                if audible.contains(&send.from) {
                    audible.insert(send.to.clone());
                }
            }
            if n == audible.len() {
                break;
            }
        }
        Self {
            audible,
            buses: inputs,
        }
    }
    pub fn heard(&self, id: &str) -> bool {
        self.audible.contains(id)
    }
    pub fn carries(&self, dst: &str, edge: &Edge) -> bool {
        // Hidden sources can feed a detector but cannot leak onto an audible
        // main or return. Explicit return solo keeps wet feeds without dry.
        !self.heard(dst)
            || self.heard(&edge.from)
            || matches!(edge.kind, Route::Side(_))
            || (self.buses.contains(dst) && matches!(edge.kind, Route::Send(_)))
    }
}

/// A selection constrains the existing listen path without editing the
/// project (in particular mute, solo, and the identity of frozen prints).
#[derive(Clone)]
pub struct ExportRouting<'a> {
    project: &'a Project,
    monitor: Listen,
    masks: Vec<Listen>,
    requested: BTreeSet<String>,
}
impl<'a> ExportRouting<'a> {
    pub fn new(project: &'a Project, tracks: &[String]) -> Result<Self> {
        project.validate()?;
        for id in tracks {
            if !project.tracks.contains_key(id) {
                return Err(Error::new("E_UNKNOWN_ID", "tracks", id));
            }
        }
        let requested: BTreeSet<_> = tracks.iter().cloned().collect();
        let mut masks = Vec::new();
        if !tracks.is_empty() {
            masks.push(Listen::from_tracks(project, requested.clone(), false));
        }
        Ok(Self {
            project,
            monitor: Listen::new(project),
            requested,
            masks,
        })
    }
    pub(super) fn requested(&self, id: &str) -> bool {
        self.requested.is_empty() || self.requested.contains(id)
    }
    pub fn stem_count(&self) -> usize {
        if self.requested.is_empty() {
            self.project.tracks.len()
        } else {
            self.requested.len()
        }
    }
    /// Intersect a through-master stem with the original selection.
    pub fn stem(&self, id: &str) -> Result<Self> {
        if !self.requested(id) || !self.project.tracks.contains_key(id) {
            return Err(Error::new("E_UNKNOWN_ID", "tracks", id));
        }
        let mut path = self.clone();
        path.requested = BTreeSet::from([id.to_owned()]);
        path.masks.push(Listen::from_tracks(
            self.project,
            path.requested.clone(),
            false,
        ));
        Ok(path)
    }
    pub fn render(&self, root: &Path, stems: bool, quick: Option<[i64; 2]>) -> Result<Render> {
        Graph::compile_routed(
            self.project,
            root,
            stems,
            quick,
            CompileMode {
                selection: Some(self),
                ..Default::default()
            },
        )?
        .finish()
    }
    pub fn heard(&self, id: &str) -> bool {
        self.monitor.heard(id) && self.masks.iter().all(|m| m.heard(id))
    }
    /// Trace the same edges as rendering. Each source records whether
    /// processing downstream can carry earlier audio into a range. The dry
    /// tap bypasses its own strip mute and inserts, but not upstream mutes.
    pub fn contributors(&self, target: &str, dry: bool) -> Map<bool> {
        let mut sources = Map::new();
        if !dry && !self.heard(target) {
            return sources;
        }
        let p = self.project;
        let graph = routes(p);
        let mut seen = BTreeSet::new();
        let mut pending = vec![(target.to_owned(), dry, false)];
        while let Some((dst, pre_fx, history)) = pending.pop() {
            if !seen.insert((dst.clone(), pre_fx, history)) {
                continue;
            }
            let track = p.tracks.get(&dst);
            if track.is_some_and(|t| t.mute) && !(dry && dst == target) {
                continue;
            }
            let chain = track.map_or(&p.master, |t| &t.chain);
            // Effect memory and prints have no general finite tail bound.
            let history = history || (!pre_fx && chain.iter().any(|id| !p.devices[id].bypass));
            if self.source(&dst, &dst) {
                *sources.entry(dst.clone()).or_default() |= history;
            }
            for edge in graph.get(&dst).into_iter().flatten() {
                if !self.monitor.carries(&dst, edge)
                    || !self.carries(&dst, edge)
                    || (pre_fx && matches!(edge.kind, Route::Side(_)))
                {
                    continue;
                }
                let before = matches!(&edge.kind, Route::Send(id) if p.sends[id].before_fx);
                pending.push((edge.from.clone(), before, history));
            }
            // Sampler bus sends are scheduled directly at the destination.
            for (id, t) in &p.tracks {
                if !t.mute
                    && self.source(id, &dst)
                    && t.chain.iter().map(|k| &p.devices[k]).any(|d| {
                        !d.bypass && d.regions.iter().any(|r| r.bus.as_ref() == Some(&dst))
                    })
                {
                    *sources.entry(id.clone()).or_default() |= history;
                }
            }
        }
        sources
    }

    pub(super) fn carries(&self, dst: &str, edge: &Edge) -> bool {
        self.masks.iter().all(|m| m.carries(dst, edge))
    }
    // A downstream bus is a transit path, not a request for its own clips.
    // Hidden sources must still run when they drive a detector or wet feed.
    pub(in crate::engine) fn source(&self, from: &str, dst: &str) -> bool {
        self.masks.iter().all(|m| {
            !m.heard(dst) || m.buses.contains(from) || (from != dst && m.buses.contains(dst))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn power_balance_and_stereo_matrix() {
        for i in -100..=100 {
            let [l, r] = power(i as f64 / 100.);
            assert!(abs(l * l + r * r - 1.) < 1e-14);
        }
        let sample = [0.25, 0.5];
        let mix = |kind: Pan, p, q| kind.matrix(p, q, 1.).process(sample);
        assert_eq!(mix(Pan::Legacy, 0., 1.), sample);
        assert_eq!(
            mix(Pan::Power, 0., 1.),
            sample.map(|x| x * FRAC_1_SQRT_2 as f32)
        );
        assert_eq!(mix(Pan::Power, -1., 1.), [0.25, 0.]);
        assert_eq!(mix(Pan::Power, 1., 1.), [0., 0.5]);
        assert_eq!(mix(Pan::Stereo, 0., 1.), sample);
        assert_eq!(mix(Pan::Stereo, -1., 1.), [0.75, 0.]);
        assert_eq!(mix(Pan::Stereo, 1., 1.), [0., 0.75]);
        assert_eq!(mix(Pan::Dual, 1., -1.), [0.5, 0.25]);
    }
    #[test]
    fn solo_group_return_safe_and_key_matrix() {
        // Every subset of solo flags on a two-track group and wet return.
        // Speaker A also drives a detector in B.
        for solo in 0..16 {
            for safe in [false, true] {
                for pre in [false, true] {
                    let mut p = Project::default();
                    for (i, id) in ["a", "b", "g", "r"].iter().enumerate() {
                        p.tracks.insert(
                            id.to_string(),
                            Track {
                                output: if i < 2 { "g" } else { "master" }.into(),
                                solo: solo & (1 << i) != 0,
                                solo_safe: safe && i == 1,
                                ..Default::default()
                            },
                        );
                    }
                    p.sends.insert(
                        "wet".into(),
                        Send {
                            from: "a".into(),
                            to: "r".into(),
                            pre,
                            ..Default::default()
                        },
                    );
                    let m = Listen::new(&p);
                    let route = |from: &str, to: &str, kind| {
                        m.carries(
                            to,
                            &Edge {
                                from: from.into(),
                                kind,
                            },
                        )
                    };
                    let a = solo == 0 || solo & 5 != 0;
                    let b = solo == 0 || solo & 6 != 0 || safe;
                    assert_eq!(m.heard("a"), a);
                    assert_eq!(m.heard("b"), b);
                    assert_eq!(m.heard("g"), a || b);
                    assert_eq!(m.heard("r"), a || solo & 8 != 0);
                    assert_eq!(route("g", "master", Route::Main), a || b);
                    assert_eq!(route("r", "master", Route::Main), a || solo & 8 != 0);
                    assert!(route("a", "b", Route::Side("detector".into())));
                    if m.heard("g") {
                        assert_eq!(route("a", "g", Route::Main), a);
                        assert_eq!(route("b", "g", Route::Main), b);
                    }
                    if m.heard("r") {
                        assert!(route("a", "r", Route::Send("wet".into())));
                    }
                }
            }
        }
    }
}
