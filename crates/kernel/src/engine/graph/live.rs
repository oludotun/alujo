//! Pull adapter to the same node plan and block processor used for export.
//! Prepare on the control thread. No whole-song output, pool creation or file
//! access in pull. Only the outstanding fragment of a 64-frame block survives.
use super::*;
mod history;

/// Optional host taps. The graph never reads a clock. Each tap is called on
/// the pull thread, where observers must avoid blocking and allocating.
pub trait Monitor {
    /// Optional hook to assign worker priority on the first job.
    fn worker_start()
    where
        Self: Sized,
    {
    }
    /// Optional host clock, expressed in monotonic nanoseconds.
    fn clock() -> u64
    where
        Self: Sized,
    {
        0
    }
    fn timings(&mut self, _track: &str, _render_ns: u64, _source_ns: u64) {}
    fn insert_time(&mut self, _id: &str, _ns: u64) {}
    fn begin(&mut self, _id: &str) {}
    fn source(&mut self, _track: &str) {}
    fn insert(&mut self, _id: &str) {}
    fn end(&mut self, _id: &str, _start: usize, _delay: usize, _samples: &[Stereo]) {}
}
impl Monitor for () {}

pub struct Live {
    history: Vec<history::Checkpoint>,
    saved: usize,
    parallel: Option<workers::Parallel>,
    graph: Graph,
    master: usize,
    consumed: usize,
    skip: usize,
    remaining: usize,
    fault: Option<Fault>,
}
impl Live {
    pub fn disk_dropouts(&self) -> usize {
        self.graph.disk.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn prepare(project: &Project, root: &Path) -> Result<Self> {
        Self::window(project, root, [0, project.end_tick()])
    }
    /// Quick-mode seek with the same four-bar chase and latency compensation
    /// as offline previews. The half-open range may end inside a DSP block.
    pub fn window(project: &Project, root: &Path, range: [i64; 2]) -> Result<Self> {
        Self::from_graph(Graph::compile_mode(
            project,
            root,
            false,
            Some(range),
            true,
            None,
            false,
        )?)
    }
    /// Prepare a replacement at an absolute sample without replaying four
    /// bars. Kept voices and FX are supplied by transfer_state at handoff.
    pub fn window_at(
        project: &Project,
        root: &Path,
        start_frame: usize,
        end_tick: i64,
    ) -> Result<Self> {
        let mut live = Self::from_graph(Graph::compile_mode(
            project,
            root,
            false,
            Some([0, end_tick]),
            true,
            Some(start_frame),
            false,
        )?)?;
        // Align partial latency too. The retiring reader has already run
        // the block containing the next audible sample when it is mid-block.
        if live.skip != 0 {
            live.graph.run_window(1, false)?;
            live.consumed = std::mem::take(&mut live.skip)
        }
        Ok(live)
    }
    /// Bind external inserts after validation but before latency priming.
    pub fn hosted(
        project: &Project,
        root: &Path,
        range: [i64; 2],
        start: Option<usize>,
        mut bind: impl FnMut(&str, &Device) -> Option<Box<dyn ExternalInsert>>,
    ) -> Result<Self> {
        let mut graph = Graph::compile_mode(project, root, false, Some(range), true, start, false)?;
        for task in &mut graph.nodes {
            let node = &mut **task;
            for insert in &mut node.chain {
                if let Some(ext) = &mut insert.external {
                    ext.processor = bind(&insert.id, &insert.device);
                    if let Some(processor) = &mut ext.processor
                        && insert.device.plugin.as_ref().is_some_and(|p| p.instrument)
                    {
                        processor.notes(&node.source.plugin_notes)
                    }
                }
            }
        }
        let mut live = Self::from_graph(graph)?;
        if start.is_some() && live.skip != 0 {
            live.graph.run_window(1, false)?;
            live.consumed = std::mem::take(&mut live.skip);
        }
        Ok(live)
    }
    fn from_graph(mut graph: Graph) -> Result<Self> {
        let write = graph.nodes.last().unwrap().write_start;
        let latency = graph.latency() + write - graph.offset;
        // Prime complete compensation blocks before the first device deadline.
        for _ in 0..latency / BLOCK {
            graph.run_window(1, false)?;
        }
        let master = graph.nodes.last().unwrap().slot;
        Ok(Self {
            history: vec![],
            saved: 0,
            parallel: workers::Parallel::new(&graph),
            master,
            consumed: BLOCK,
            skip: latency % BLOCK,
            remaining: graph.frames - write,
            graph,
            fault: None,
        })
    }
    /// Advance a prepared edit to the current project sample.
    pub fn align_to(&mut self, frame: usize) -> bool {
        let start = self.graph.frames - self.remaining;
        if frame < start || frame >= self.graph.frames {
            return false;
        }
        let mut block = [[0.; 2]; BLOCK];
        let mut gap = frame - start;
        while gap > 0 {
            let n = gap.min(BLOCK);
            if self.pull(&mut block[..n]) != n {
                return false;
            }
            gap -= n;
        }
        true
    }
    pub fn transfer_state(&mut self, old: &mut Self) -> usize {
        self.graph.transfer_state(&mut old.graph)
    }
    /// Update only the post-insert strip controls. Caller checks that the
    /// edit did not change the score, automation, devices, or signal paths.
    pub fn patch_mix(&mut self, p: &Project) -> bool {
        if self.graph.nodes.len() != p.tracks.len() + 1
            || self.graph.nodes.iter().any(|n| {
                n.id != "master"
                    && p.tracks
                        .get(&n.id)
                        .is_none_or(|t| (t.solo, t.solo_safe) != n.solo)
            })
        {
            return false;
        }
        let ramp = (self.graph.rate as usize + 100) / 200;
        for n in &mut self.graph.nodes {
            let Some(t) = p.tracks.get(&n.id) else {
                continue;
            };
            if n.mute != t.mute {
                n.mute = t.mute;
                n.mute_left = ramp
            }
            n.mode = mix::Pan::new(p, Some(t));
            n.held = Override::default();
            n.pan = t.pan;
            n.pan_right = t.pan_right;
            n.gesture("gain_db", t.gain_db, false, ramp);
        }
        true
    }
    /// Ephemeral control from a desktop gesture, never written to the project.
    pub fn gesture(&mut self, track: &str, param: &str, value: f64) {
        if value.is_finite()
            && let Some(node) = self.graph.nodes.iter_mut().find(|n| n.id == track)
        {
            node.gesture(param, value, true, (self.graph.rate as usize + 100) / 200)
        }
    }
    /// Restore the stored default and resume any active automation lane.
    pub fn end_gesture(&mut self, track: &str, param: &str, stored_value: f64) {
        if stored_value.is_finite()
            && let Some(node) = self.graph.nodes.iter_mut().find(|n| n.id == track)
        {
            node.gesture(
                param,
                stored_value,
                false,
                (self.graph.rate as usize + 100) / 200,
            )
        }
    }
    pub fn start_workers<M: Monitor>(&mut self) {
        workers::Parallel::priority::<M>();
    }
    pub fn set_workers(&mut self, total: usize) {
        if let Some(parallel) = &mut self.parallel {
            parallel.set_count(total)
        }
    }
    pub fn remaining(&self) -> usize {
        self.remaining
    }
    pub fn blocks_rendered(&self) -> usize {
        self.graph.offset / BLOCK
    }
    pub fn fault_frame(&self) -> Option<usize> {
        self.fault.map(|f| f.frame)
    }

    /// Write up to the end of the project, pad the rest with silence and
    /// return the number of real frames. A fault latches until replacement.
    pub fn pull(&mut self, dst: &mut [Stereo]) -> usize {
        self.pull_monitored(dst, &mut ())
    }
    pub fn latency(&self) -> usize {
        self.graph.latency()
    }
    pub fn pull_monitored(&mut self, dst: &mut [Stereo], meter: &mut impl Monitor) -> usize {
        let mut sent = 0;
        while sent < dst.len() && self.remaining > 0 && self.fault.is_none() {
            if self.consumed == BLOCK {
                let g = &mut self.graph;
                let done = match self.parallel.as_ref().map(|p| p.process(g, meter)) {
                    Some(Err(f)) => {
                        self.fault = Some(f);
                        break;
                    }
                    Some(Ok(n)) => n,
                    None => 0,
                };
                for node in &mut g.nodes[done..] {
                    if let Err(f) = node.process(
                        g.offset,
                        g.rate as f64,
                        &g.scratch,
                        &mut g.staging[0],
                        meter,
                    ) {
                        self.fault = Some(f);
                        break;
                    }
                    // Slots are recycled only after the last reader in compiled
                    // order. Only this serial path may publish a node immediately.
                    std::mem::swap(&mut g.scratch[node.slot], &mut g.staging[0]);
                }
                if self.fault.is_some() {
                    break;
                }
                g.offset += BLOCK;
                self.consumed = std::mem::take(&mut self.skip);
            }
            let n = (BLOCK - self.consumed)
                .min(dst.len() - sent)
                .min(self.remaining);
            dst[sent..sent + n].copy_from_slice(
                &self.graph.scratch[self.master][0].post[self.consumed..self.consumed + n],
            );
            self.consumed += n;
            sent += n;
            self.remaining -= n;
        }
        dst[sent..].fill([0.; 2]);
        sent
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rewind_replays_identical_pcm_through_effects_and_partial_blocks() {
        let mut p = crate::song::generate(419, 5, 2, 48000).unwrap();
        for kind in ["limiter", "reverb", "delay"] {
            let id = format!("dev_{kind}");
            p.devices.insert(
                id.clone(),
                Device {
                    kind: kind.into(),
                    ..Default::default()
                },
            );
            p.master.push(id);
        }
        let mut live = Live::prepare(&p, Path::new(".")).unwrap();
        assert!(!live.prepare_history(8, 100));
        assert!(live.prepare_history(8, 64 * 1024 * 1024));
        live.pull(&mut [[0.; 2]; 37]);
        let mut pcm = vec![[0.; 2]; 128 * 23];
        for block in pcm.chunks_mut(128) {
            live.save_packet();
            assert_eq!(live.pull(block), 128);
        }
        assert_eq!(live.available_history(), 8);
        assert!(!live.rewind_packets(9));
        assert!(live.rewind_packets(8));
        let mut replay = vec![[0.; 2]; 8 * 128];
        live.pull(&mut replay);
        assert_eq!(replay, pcm[15 * 128..]);
        assert!(!live.rewind_packets(1));
    }
    #[test]
    fn edit_preserves_limiter_and_filter_state_at_partial_latency() {
        let mut p = crate::song::generate(419, 5, 2, 48000).unwrap();
        p.devices.insert(
            "dev_lim".into(),
            Device {
                kind: "limiter".into(),
                ..Default::default()
            },
        );
        p.master.push("dev_lim".into());
        let root = Path::new(".");
        let mut old = Live::prepare(&p, root).unwrap();
        let mut block = [[0.; 2]; 128];
        for _ in 0..16 {
            assert_eq!(old.pull(&mut block), 128);
        }
        let mut next = Live::window_at(&p, root, 2048, p.end_tick()).unwrap();
        assert!(next.transfer_state(&mut old) > 0);
        let mut other = [[0.; 2]; 128];
        for _ in 0..8 {
            old.pull(&mut block);
            next.pull(&mut other);
        }
        assert_eq!(block, other);
        assert!(!next.align_to(10));
        assert!(!next.align_to(usize::MAX));
    }
    #[test]
    fn parallel_and_serial_readers_match_with_mixed_request_sizes() {
        let p = crate::song::generate(55, 5, 2, 48000).unwrap();
        let mut parallel = Live::prepare(&p, Path::new(".")).unwrap();
        let mut serial = Live::prepare(&p, Path::new(".")).unwrap();
        serial.set_workers(1);
        let mut a = [[0.; 2]; 512];
        let mut b = a;
        for n in [64, 32, 1, 512, 246].into_iter().cycle().take(64) {
            parallel.pull(&mut a[..n]);
            serial.pull(&mut b[..n]);
            assert_eq!(a[..n], b[..n]);
        }
        assert!(std::ptr::eq(
            offline_pool(2).unwrap(),
            offline_pool(2).unwrap()
        ));
    }
    #[test]
    fn partial_block_loop_matches_chased_preview() {
        let mut p = crate::song::generate(310, 4, 7, 48000).unwrap();
        p.tempo[0].bpm = alujo_time::MicroBpm::from_bpm(113.01);
        let path = Path::new(".");
        let range = [p.end_tick() * 5 / 7 - 31, p.end_tick() * 6 / 7 + 192];
        let expected = render_quick(&p, path, false, range).unwrap();
        let mut live = Live::window(&p, path, range).unwrap();
        let mut pcm = vec![[0.; 2]; live.remaining()];
        for dst in pcm.chunks_mut(128) {
            assert_eq!(live.pull(dst), dst.len())
        }
        assert_eq!(pcm, expected.master);
    }

    #[test]
    fn real_time_matches_export_at_changing_device_sizes() {
        for rate in [44100, 48000, 96000] {
            let mut p = crate::song::generate(419, 5, 1, rate).unwrap();
            p.tracks.insert(
                "trk_room".into(),
                Track {
                    kind: "return".into(),
                    chain: vec!["dev_room".into()],
                    ..Default::default()
                },
            );
            p.devices.insert(
                "dev_room".into(),
                Device {
                    kind: "reverb".into(),
                    ..Default::default()
                },
            );
            p.sends.insert(
                "snd_a".into(),
                Send {
                    from: "trk_02".into(),
                    to: "trk_room".into(),
                    gain_db: -9.,
                    pre: false,
                    ..Default::default()
                },
            );
            p.lanes.insert(
                "lan_a".into(),
                Lane {
                    target: "dev_01".into(),
                    param: "cutoff".into(),
                    points: vec![
                        Point { at: 0, value: 650. },
                        Point {
                            at: 61000,
                            value: 2250.,
                        },
                    ],
                },
            );
            let path = Path::new(".");
            let expected = Graph::compile(&p, path, false)
                .unwrap()
                .finish_with_workers(4)
                .unwrap()
                .master;
            let mut live = Live::prepare(&p, path).unwrap();
            assert!(
                live.graph
                    .nodes
                    .iter()
                    .all(|n| n.output.capacity() == 0 && n.dry.capacity() == 0)
            );
            assert!(live.graph.scratch.iter().all(|s| s.len() == 1));
            assert_eq!(live.remaining(), expected.len());
            assert_eq!(live.blocks_rendered(), live.graph.latency() / BLOCK);
            let mut buf = [[0.; 2]; 1024];
            let mut i = 0;
            for n in [1, 63, 64, 127, 441, 512, 1024].into_iter().cycle() {
                let got = live.pull(&mut buf[..n]);
                assert_eq!(&buf[..got], &expected[i..i + got]);
                assert!(buf[got..n].iter().all(|&f| f == [0.; 2]));
                i += got;
                if got == 0 {
                    break;
                }
            }
            assert_eq!(live.fault_frame(), None);
            assert_eq!(i, expected.len());
        }
    }
}
