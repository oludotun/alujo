//! Two independent, fixed-offset slots. The peer supplies values, never
//! addresses, strides or allocation sizes. A release store publishes a whole
//! slot. Even a broken peer rewriting it concurrently cannot change our bounds.
use crate::{MAX_CHANNELS, MAX_EVENTS, MAX_FRAMES, Parameter, Plan, invalid, platform::Channel};
use std::{
    io,
    sync::atomic::Ordering::{Acquire, Relaxed, Release},
};

const VERSION: u32 = 3;
const MAGIC: u32 = u32::from_le_bytes(*b"ALJP");
const HEADER: usize = 16;
const EVENT: usize = 5;
const AUDIO: usize = HEADER + MAX_EVENTS * EVENT;
pub const REQUEST: usize = 0;
pub const RESPONSE: usize = AUDIO + MAX_CHANNELS * MAX_FRAMES;
pub const BYTES: usize = 2 * RESPONSE * 4;
pub const HELLO: u32 = 1;
pub const AUDIO_IN: u32 = 2;
pub const AUDIO_OUT: u32 = 3;
pub const STOP: u32 = 4;
pub const FAULT: u32 = 5;
pub const DESCRIBE: u32 = 6;
pub const SAVE: u32 = 7;
pub const RESTORE: u32 = 8;
pub const EDITOR: u32 = 9;
pub const RESTORE_STAGE: u32 = 100;
const MAX_CONTROL: usize = 128 * 1024;

impl Channel {
    fn set(&self, i: usize, x: u32) {
        self.word(i).store(x, Relaxed)
    }
    fn get(&self, i: usize) -> u32 {
        self.word(i).load(Relaxed)
    }
    fn publish(&self, slot: usize, seq: u32, kind: u32) {
        self.set(slot + 1, MAGIC);
        self.set(slot + 2, VERSION);
        self.set(slot + 3, kind);
        self.word(slot).store(seq, Release);
    }
    fn expect(&self, slot: usize, seq: u32) -> io::Result<u32> {
        if self.word(slot).load(Acquire) != seq
            || self.get(slot + 1) != MAGIC
            || self.get(slot + 2) != VERSION
        {
            return Err(invalid("unexpected plugin protocol or sequence"));
        }
        Ok(self.get(slot + 3))
    }
    pub fn command(&self, seq: u32) -> io::Result<Option<u32>> {
        let kind = self.expect(REQUEST, seq)?;
        Ok(matches!(
            kind,
            DESCRIBE | SAVE | RESTORE | EDITOR | RESTORE_STAGE..=199
        )
        .then_some(kind))
    }
    pub fn put_blob(&self, slot: usize, seq: u32, kind: u32, data: &[u8]) -> io::Result<()> {
        if data.len() > crate::MAX_STATE {
            return Err(invalid("oversized plugin response"));
        }
        self.set(slot + 4, data.len() as u32);
        for (i, bytes) in data.chunks(4).enumerate() {
            let mut word = [0; 4];
            word[..bytes.len()].copy_from_slice(bytes);
            self.set(slot + HEADER + i, u32::from_le_bytes(word))
        }
        self.publish(slot, seq, kind);
        Ok(())
    }
    pub fn blob(&self, slot: usize, seq: u32, kind: u32) -> io::Result<Vec<u8>> {
        if self.expect(slot, seq)? != kind {
            return Err(invalid("plugin control failed"));
        }
        let len = self.get(slot + 4) as usize;
        if len > crate::MAX_STATE {
            return Err(invalid("invalid plugin data length"));
        }
        let mut bytes = vec![0; len];
        for (i, chunk) in bytes.chunks_mut(4).enumerate() {
            chunk.copy_from_slice(&self.get(slot + HEADER + i).to_le_bytes()[..chunk.len()])
        }
        if self.expect(slot, seq)? != kind {
            return Err(invalid("torn control message"));
        }
        Ok(bytes)
    }
    pub fn stop(&self, seq: u32) {
        self.publish(REQUEST, seq, STOP);
    }
    pub fn fail(&self, seq: u32) {
        self.publish(RESPONSE, seq, FAULT);
    }
    pub fn hello(&self, plan: &Plan) -> io::Result<()> {
        plan.validate()?;
        let data = serde_json::to_vec(&serde_json::json!({
            "jsonrpc":"2.0","id":1,"method":"hello","params":{"version":VERSION,"plan":plan}
        }))?;
        if data.len() > MAX_CONTROL {
            return Err(invalid("host plan too large"));
        }
        self.set(4, data.len() as u32);
        for (i, &v) in data.iter().enumerate() {
            self.set(HEADER + i, u32::from(v))
        }
        self.publish(REQUEST, 1, HELLO);
        Ok(())
    }
    pub fn plan(&self) -> io::Result<Plan> {
        if self.expect(REQUEST, 1)? != HELLO {
            return Err(invalid("missing handshake"));
        }
        let len = self.get(4) as usize;
        if len > MAX_CONTROL {
            return Err(invalid("oversized handshake"));
        }
        let data: Vec<_> = (0..len).map(|i| self.get(HEADER + i) as u8).collect();
        let mut msg: serde_json::Value = serde_json::from_slice(&data)?;
        if msg["jsonrpc"] != "2.0"
            || msg["id"] != 1
            || msg["method"] != "hello"
            || msg["params"]["version"] != VERSION
        {
            return Err(invalid("incompatible host handshake"));
        }
        let plan: Plan = serde_json::from_value(msg["params"]["plan"].take())?;
        plan.validate()?;
        Ok(plan)
    }
    pub fn ready(&self) {
        self.publish(RESPONSE, 1, HELLO);
    }
    pub fn check_ready(&self) -> io::Result<()> {
        if self.expect(RESPONSE, 1)? != HELLO {
            return Err(invalid("plugin failed to load or activate"));
        }
        Ok(())
    }
    pub fn send(
        &self,
        slot: usize,
        seq: u32,
        p: &Plan,
        audio: &[f32],
        events: &[Parameter],
    ) -> io::Result<()> {
        p.check(audio, events)?;
        self.set(slot + 4, p.frames as u32);
        self.set(slot + 5, p.channels as u32);
        self.set(slot + 6, p.rate);
        self.set(slot + 7, events.len() as u32);
        for (i, e) in events.iter().enumerate() {
            let at = slot + HEADER + i * EVENT;
            self.set(at, e.frame);
            self.set(at + 1, e.stage);
            self.set(at + 2, e.id);
            self.set(at + 3, e.value.to_bits() as u32);
            self.set(at + 4, (e.value.to_bits() >> 32) as u32);
        }
        for (i, s) in audio.iter().enumerate() {
            self.set(slot + AUDIO + i, s.to_bits())
        }
        self.publish(
            slot,
            seq,
            if slot == REQUEST { AUDIO_IN } else { AUDIO_OUT },
        );
        Ok(())
    }
    pub fn receive(
        &self,
        slot: usize,
        seq: u32,
        p: &Plan,
        audio: &mut [f32],
        events: &mut Vec<Parameter>,
    ) -> io::Result<bool> {
        let kind = self.expect(slot, seq)?;
        if slot == REQUEST && kind == STOP {
            return Ok(false);
        }
        let count = self.get(slot + 7) as usize;
        if kind != if slot == REQUEST { AUDIO_IN } else { AUDIO_OUT }
            || self.get(slot + 4) as usize != p.frames
            || self.get(slot + 5) as usize != p.channels
            || self.get(slot + 6) != p.rate
            || count > MAX_EVENTS
            || audio.len() != p.samples()
        {
            return Err(invalid("invalid plugin block header"));
        }
        events.clear();
        for i in 0..count {
            let at = slot + HEADER + i * EVENT;
            let bits = u64::from(self.get(at + 3)) | (u64::from(self.get(at + 4)) << 32);
            events.push(Parameter {
                frame: self.get(at),
                stage: self.get(at + 1),
                id: self.get(at + 2),
                value: f64::from_bits(bits),
            });
        }
        for (i, s) in audio.iter_mut().enumerate() {
            *s = f32::from_bits(self.get(slot + AUDIO + i));
        }
        p.check(audio, events)?;
        if self.word(slot).load(Acquire) != seq {
            return Err(invalid("torn plugin block"));
        }
        Ok(true)
    }
}

pub fn next(seq: u32) -> u32 {
    seq.wrapping_add(1).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mapping() -> Channel {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).unwrap();
        Channel::open(&format!("{:032x}", u128::from_le_bytes(bytes)), None).unwrap()
    }
    fn plan() -> Plan {
        Plan {
            rate: 48000,
            frames: 8,
            channels: 2,
            chain: vec![crate::Plugin {
                bus: 0,
                expected_latency: None,
                path: std::env::current_exe().unwrap(),
                id: "test".into(),
            }],
        }
    }
    #[test]
    fn bounded_control() {
        let c = mapping();
        for len in [0, 1, 3, 4, 7, crate::MAX_STATE] {
            let bytes = vec![0xa5; len];
            c.put_blob(REQUEST, 2, RESTORE, &bytes).unwrap();
            assert_eq!(c.blob(REQUEST, 2, RESTORE).unwrap(), bytes);
            assert!(c.blob(REQUEST, 2, SAVE).is_err());
            assert!(c.blob(REQUEST, 3, RESTORE).is_err());
            c.set(4, u32::MAX);
            assert!(c.blob(REQUEST, 2, RESTORE).is_err());
        }
        assert!(
            c.put_blob(RESPONSE, 1, SAVE, &vec![0; crate::MAX_STATE + 1])
                .is_err()
        );
    }
    #[test]
    fn bounded_handshake_and_layout() {
        let c = mapping();
        let mut p = plan();
        c.hello(&p).unwrap();
        assert_eq!(c.plan().unwrap().frames, 8);
        c.set(4, u32::MAX);
        assert!(c.plan().is_err());
        for n in [0, MAX_FRAMES + 1, usize::MAX] {
            p.frames = n;
            assert!(c.hello(&p).is_err());
        }
        assert_eq!(next(u32::MAX), 1);
    }
    #[test]
    fn reject_bad_words_and_fuzz_both_directions() {
        let c = mapping();
        let p = plan();
        let ev = Parameter {
            frame: 0,
            stage: 0,
            id: 1,
            value: 0.75,
        };
        let mut events = Vec::with_capacity(MAX_EVENTS);
        let mut data = [0.; 16];
        let mut seed = 0x65a6cb93u32;
        for slot in [REQUEST, RESPONSE] {
            let check = |data: &mut [f32], events: &mut Vec<Parameter>| {
                c.receive(slot, 2, &p, data, events)
            };
            for index in [
                0,
                1,
                2,
                3,
                4,
                5,
                6,
                7,
                HEADER,
                HEADER + 1,
                HEADER + 2,
                HEADER + 4,
                AUDIO,
                AUDIO + 15,
            ] {
                c.send(slot, 2, &p, &[1.; 16], &[ev]).unwrap();
                c.set(slot + index, u32::MAX);
                assert!(check(&mut data, &mut events).is_err());
            }
            for i in 0..50000 {
                c.send(slot, 2, &p, &[1.; 16], &[ev]).unwrap();
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let index = match i % 3 {
                    0 => i % 8,
                    1 => HEADER + i % EVENT,
                    _ => AUDIO + i % 16,
                };
                c.set(slot + index, seed);
                if let Ok(true) = check(&mut data, &mut events) {
                    assert!(events.len() <= MAX_EVENTS && data.iter().all(|x| x.is_finite()));
                    assert!(events.iter().all(|e| e.stage == 0
                        && e.frame < 8
                        && e.id != u32::MAX
                        && e.value.is_finite()));
                }
            }
        }
    }
}
