//! The sounds as numbers: each is a few sine notes, summed and written as a
//! mono 16-bit PCM WAV. The notes and their timing follow `chime()` in the
//! design prototype.

use std::f64::consts::PI;

use super::Sound;

/// Samples per second.
pub const RATE: u32 = 44_100;

/// Where every note's gain starts and ends: not zero, as an exponential
/// ramp cannot reach zero.
const QUIET: f64 = 0.0001;
const PEAK: f64 = 0.12;
const ATTACK: f64 = 0.02;
/// Silence kept after the last note, so the player does not clip its tail.
const AFTER: f64 = 0.05;
/// How long after the Inbox notes the Done notes start in `both`.
const BOTH_GAP: f64 = 0.45;

/// One sine note: its pitch, when it starts and when it has faded out, in seconds.
#[derive(Clone, Copy)]
struct Note {
    hz: f64,
    start: f64,
    tail: f64,
}

const INBOX: [Note; 2] = [
    Note {
        hz: 784.0,
        start: 0.0,
        tail: 0.35,
    },
    Note {
        hz: 1175.0,
        start: 0.11,
        tail: 0.35,
    },
];

// The second, lower note rings longer, so the sound reads as put away.
const DONE: [Note; 2] = [
    Note {
        hz: 392.0,
        start: 0.0,
        tail: 0.35,
    },
    Note {
        hz: 262.0,
        start: 0.13,
        tail: 0.6,
    },
];

fn notes(sound: Sound) -> Vec<Note> {
    match sound {
        Sound::Inbox => INBOX.to_vec(),
        Sound::Done => DONE.to_vec(),
        Sound::Both => {
            let later = DONE.iter().map(|note| Note {
                start: note.start + BOTH_GAP,
                ..*note
            });
            INBOX.iter().copied().chain(later).collect()
        }
    }
}

/// `v0` at `t0` to `v1` at `t1`, exponentially.
fn ramp(v0: f64, v1: f64, t0: f64, t1: f64, t: f64) -> f64 {
    v0 * (v1 / v0).powf((t - t0) / (t1 - t0))
}

impl Note {
    fn end(&self) -> f64 {
        self.start + self.tail
    }

    fn gain(&self, t: f64) -> f64 {
        let peak_at = self.start + ATTACK;
        if t < self.start || t > self.end() {
            0.0
        } else if t < peak_at {
            ramp(QUIET, PEAK, self.start, peak_at, t)
        } else {
            ramp(PEAK, QUIET, peak_at, self.end(), t)
        }
    }

    fn value(&self, t: f64) -> f64 {
        self.gain(t) * (2.0 * PI * self.hz * (t - self.start)).sin()
    }
}

/// The sound's samples, from its first note to its last note's end plus a little silence.
pub fn samples(sound: Sound) -> Vec<i16> {
    let notes = notes(sound);
    let last = notes.iter().map(Note::end).fold(0.0, f64::max);
    let count = ((last + AFTER) * RATE as f64).round() as usize;
    (0..count)
        .map(|index| {
            let t = index as f64 / RATE as f64;
            let sum: f64 = notes.iter().map(|note| note.value(t)).sum();
            (sum * i16::MAX as f64).round() as i16
        })
        .collect()
}

/// The samples behind a 44-byte RIFF header: PCM, mono, 16-bit, little-endian.
pub fn wav(samples: &[i16]) -> Vec<u8> {
    let data = (samples.len() * 2) as u32;
    let mut bytes = Vec::with_capacity(44 + data as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&RATE.to_le_bytes());
    bytes.extend_from_slice(&(RATE * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data.to_le_bytes());
    for sample in samples {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    bytes
}
