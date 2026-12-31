//! Optional packet history, owned by a single live graph. Store only mutable
//! render state. Immutable clips, event lists, media and worker pools stay put.
use super::*;

struct Effect {
    fx: fx::Fx,
    params: Vec<f64>,
    bpm: f64,
    next: usize,
    moving: bool,
    side: Delay,
}
struct Strip {
    voices: events::Voices,
    inputs: Vec<Delay>,
    effects: Vec<Effect>,
    gain: mix::Matrix,
    target: mix::Matrix,
    next: usize,
    smooth: usize,
    mute_gain: f64,
    mute_left: usize,
}
pub(super) struct Checkpoint {
    offset: usize,
    consumed: usize,
    skip: usize,
    remaining: usize,
    tail: Block,
    nodes: Vec<Strip>,
}

impl Strip {
    fn bytes(n: &Node) -> usize {
        let inputs = n
            .inputs
            .iter()
            .map(|i| size_of::<Delay>() + i.delay.len() * size_of::<Stereo>())
            .sum::<usize>();
        let effects = n
            .chain
            .iter()
            .map(|i| {
                i.fx.checkpoint_bytes()
                    + size_of::<Effect>()
                    + i.device.params.len() * size_of::<f64>()
                    + i.side
                        .as_ref()
                        .map_or(0, |s| s.delay.len() * size_of::<Stereo>())
            })
            .sum::<usize>();
        size_of::<Self>() + n.source.history_bytes() + inputs + effects
    }
    fn new(n: &Node) -> Self {
        Self {
            voices: n.source.voices(),
            inputs: n.inputs.iter().map(|i| Delay::new(i.delay.len())).collect(),
            effects: n
                .chain
                .iter()
                .map(|i| Effect {
                    fx: i.fx.checkpoint(),
                    params: vec![0.; i.device.params.len()],
                    bpm: i.bpm,
                    next: 0,
                    moving: false,
                    side: Delay::new(i.side.as_ref().map_or(0, |s| s.delay.len())),
                })
                .collect(),
            gain: n.gain,
            target: n.target,
            next: 0,
            smooth: 0,
            mute_gain: 0.,
            mute_left: 0,
        }
    }
    fn save(&mut self, n: &Node) {
        n.source.save(&mut self.voices);
        for (d, input) in self.inputs.iter_mut().zip(&n.inputs) {
            d.copy_state(&input.delay);
        }
        for (fx, i) in self.effects.iter_mut().zip(&n.chain) {
            fx.fx.restore_checkpoint(&i.fx);
            if !i.automation.is_empty() {
                for (v, param) in fx.params.iter_mut().zip(i.device.params.values()) {
                    *v = *param;
                }
            }
            fx.bpm = i.bpm;
            fx.next = i.next;
            fx.moving = i.moving;
            if let Some(side) = &i.side {
                fx.side.copy_state(&side.delay);
            }
        }
        self.gain = n.gain;
        self.target = n.target;
        self.smooth = n.smooth;
        self.next = n.next;
        self.mute_gain = n.mute_gain;
        self.mute_left = n.mute_left;
    }
    fn restore(&self, n: &mut Node) {
        n.source.restore(&self.voices);
        for (d, input) in self.inputs.iter().zip(&mut n.inputs) {
            input.delay.copy_state(d);
        }
        for (fx, i) in self.effects.iter().zip(&mut n.chain) {
            i.fx.restore_checkpoint(&fx.fx);
            if !i.automation.is_empty() {
                for (v, param) in fx.params.iter().zip(i.device.params.values_mut()) {
                    *param = *v;
                }
            }
            i.bpm = fx.bpm;
            i.next = fx.next;
            i.moving = fx.moving;
            if let Some(side) = &mut i.side {
                side.delay.copy_state(&fx.side);
            }
        }
        n.gain = self.gain;
        n.target = self.target;
        n.smooth = self.smooth;
        n.next = self.next;
        n.mute_gain = self.mute_gain;
        n.mute_left = self.mute_left;
    }
}
impl Live {
    /// Allocate before playback. Large delay banks can opt out without changing
    /// the graph's ordinary sequential path.
    pub fn prepare_history(&mut self, packets: usize, budget: usize) -> bool {
        // Native checkpoints cannot rewind a running third-party processor.
        if self.graph.nodes.iter().any(|n| {
            n.chain
                .iter()
                .any(|i| i.external.is_some() || !i.parallel_delay.is_empty())
        }) {
            return false;
        }
        let bytes = size_of::<Checkpoint>()
            + self
                .graph
                .nodes
                .iter()
                .map(|n| Strip::bytes(n))
                .sum::<usize>();
        if packets == 0 || packets > budget / bytes {
            return false;
        }
        self.history = (0..packets)
            .map(|_| Checkpoint {
                offset: 0,
                consumed: 0,
                skip: 0,
                remaining: 0,
                tail: [[0.; 2]; BLOCK],
                nodes: self.graph.nodes.iter().map(|n| Strip::new(n)).collect(),
            })
            .collect();
        self.saved = 0;
        true
    }
    pub fn save_packet(&mut self) {
        let len = self.history.len();
        if len == 0 {
            return;
        }
        let state = &mut self.history[self.saved % len];
        state.offset = self.graph.offset;
        state.consumed = self.consumed;
        state.skip = self.skip;
        state.remaining = self.remaining;
        state.tail = self.graph.scratch[self.master][0].post;
        for (s, n) in state.nodes.iter_mut().zip(&self.graph.nodes) {
            s.save(n);
        }
        self.saved += 1;
    }
    pub fn available_history(&self) -> usize {
        self.saved.min(self.history.len())
    }
    pub fn rewind_packets(&mut self, packets: usize) -> bool {
        if packets == 0 || packets > self.available_history() {
            return false;
        }
        let state = &self.history[(self.saved - packets) % self.history.len()];
        self.graph.offset = state.offset;
        self.consumed = state.consumed;
        self.skip = state.skip;
        self.remaining = state.remaining;
        self.graph.scratch[self.master][0].post = state.tail;
        for (s, n) in state.nodes.iter().zip(&mut self.graph.nodes) {
            s.restore(n);
        }
        self.saved = 0;
        true
    }
    pub fn forget_history(&mut self) {
        self.saved = 0;
    }
}
