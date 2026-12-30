//! Pull adapter to the same node plan and block processor used for export.
//! Prepare on the control thread. No whole-song output, locks, pool or file
//! access in pull. Only the outstanding fragment of a 64-frame block survives.
use super::*;

pub struct Live {
    graph: Graph,
    master: usize,
    consumed: usize,
    skip: usize,
    remaining: usize,
    fault: Option<Fault>,
}
impl Live {
    pub fn prepare(project: &Project, root: &Path) -> Result<Self> {
        let mut graph = Graph::compile_mode(project, root, false, None, true)?;
        let latency = graph.latency();
        // Prime complete compensation blocks before the first device deadline.
        for _ in 0..latency / BLOCK {
            graph.run_window(1, false)?;
        }
        let master = graph.nodes.last().unwrap().slot;
        Ok(Self {
            master,
            consumed: BLOCK,
            skip: latency % BLOCK,
            remaining: graph.frames,
            graph,
            fault: None,
        })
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
        let mut sent = 0;
        while sent < dst.len() && self.remaining > 0 && self.fault.is_none() {
            if self.consumed == BLOCK {
                if let Err(f) = self.graph.run_window(1, false) {
                    self.fault = Some(f);
                    break;
                }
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
