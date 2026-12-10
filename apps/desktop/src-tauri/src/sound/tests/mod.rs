//! The sounds the shell plays, read back as numbers: the WAV header, the
//! length and loudness of each sound, the pitch of its notes and where the
//! Done notes start in `both`. Nothing here plays audio.

use super::wave::{samples, wav, RATE};
use super::{player, write_files, Sound};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;

const ALL: [Sound; 3] = [Sound::Inbox, Sound::Done, Sound::Both];

fn at(seconds: f64) -> usize {
    (seconds * RATE as f64).round() as usize
}

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

/// The pitch of a stretch where a single note sounds, from its sign changes.
fn pitch(sound: &[i16], from: f64, to: f64) -> f64 {
    let signs: Vec<bool> = sound[at(from)..at(to)]
        .iter()
        .filter(|sample| **sample != 0)
        .map(|sample| *sample > 0)
        .collect();
    let changes = signs.windows(2).filter(|pair| pair[0] != pair[1]).count();
    changes as f64 / (2.0 * (to - from))
}

fn near(found: f64, wanted: f64) -> bool {
    (found - wanted).abs() <= wanted * 0.05
}

fn scratch(name: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("hulahoop-sound-{name}-{}", process::id()));
    let _ = fs::remove_dir_all(&dir);
    dir
}

#[test]
fn the_page_names_three_sounds_and_nothing_else() {
    let parse = |text: &str| serde_json::from_str::<Sound>(text);
    assert_eq!(parse("\"inbox\"").unwrap(), Sound::Inbox);
    assert_eq!(parse("\"done\"").unwrap(), Sound::Done);
    assert_eq!(parse("\"both\"").unwrap(), Sound::Both);
    for refused in ["\"Inbox\"", "\"loud\"", "\"\"", "1"] {
        assert!(parse(refused).is_err(), "{refused}");
    }
}

#[test]
fn the_header_is_44_bytes_of_mono_16_bit_pcm_at_44100() {
    let sound = samples(Sound::Inbox);
    let bytes = wav(&sound);
    assert_eq!(RATE, 44_100);
    assert_eq!(bytes.len(), 44 + sound.len() * 2);
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(u32_at(&bytes, 4) as usize, bytes.len() - 8);
    assert_eq!(&bytes[8..12], b"WAVE");
    assert_eq!(&bytes[12..16], b"fmt ");
    assert_eq!(u32_at(&bytes, 16), 16);
    assert_eq!(u16_at(&bytes, 20), 1, "PCM");
    assert_eq!(u16_at(&bytes, 22), 1, "mono");
    assert_eq!(u32_at(&bytes, 24), 44_100);
    assert_eq!(u32_at(&bytes, 28), 44_100 * 2, "byte rate");
    assert_eq!(u16_at(&bytes, 32), 2, "block align");
    assert_eq!(u16_at(&bytes, 34), 16, "bits");
    assert_eq!(&bytes[36..40], b"data");
    assert_eq!(u32_at(&bytes, 40) as usize, sound.len() * 2);
}

#[test]
fn the_samples_follow_the_header_little_endian() {
    let bytes = wav(&[1, -2, 300]);
    assert_eq!(&bytes[44..], &[1, 0, 0xfe, 0xff, 0x2c, 0x01]);
}

#[test]
fn every_sound_begins_and_ends_in_silence() {
    for sound in ALL {
        let wave = samples(sound);
        assert!(wave[..10].iter().all(|sample| sample.abs() <= 8), "{sound:?} start");
        assert!(wave[wave.len() - 10..].iter().all(|sample| sample.abs() <= 8), "{sound:?} end");
    }
}

#[test]
fn no_sound_comes_near_clipping() {
    for sound in ALL {
        let peak = samples(sound).iter().map(|sample| sample.unsigned_abs()).max().unwrap();
        assert!(peak > 1000, "{sound:?} is audible: {peak}");
        assert!(peak < i16::MAX as u16 / 4, "{sound:?} peaks at {peak}");
    }
}

// Each lasts until its last note ends plus 0.05 s: Inbox 0.11 + 0.35, Done 0.13 + 0.6.
#[test]
fn each_sound_lasts_as_long_as_its_notes() {
    let length = |sound| samples(sound).len() as i64;
    assert!((length(Sound::Inbox) - at(0.51) as i64).abs() <= 2, "{}", length(Sound::Inbox));
    assert!((length(Sound::Done) - at(0.78) as i64).abs() <= 2, "{}", length(Sound::Done));
    assert!(length(Sound::Done) > length(Sound::Inbox));
    assert!((length(Sound::Both) - length(Sound::Done) - at(0.45) as i64).abs() <= 2);
}

#[test]
fn the_inbox_notes_rise() {
    let wave = samples(Sound::Inbox);
    assert!(near(pitch(&wave, 0.0, 0.1), 784.0), "{}", pitch(&wave, 0.0, 0.1));
    assert!(near(pitch(&wave, 0.36, 0.40), 1175.0), "{}", pitch(&wave, 0.36, 0.40));
}

// The second, lower note rings longer, so the sound reads as put away.
#[test]
fn the_done_notes_fall_and_the_second_rings_longer() {
    let wave = samples(Sound::Done);
    assert!(near(pitch(&wave, 0.0, 0.12), 392.0), "{}", pitch(&wave, 0.0, 0.12));
    assert!(near(pitch(&wave, 0.40, 0.60), 262.0), "{}", pitch(&wave, 0.40, 0.60));
}

#[test]
fn both_is_the_inbox_sound_with_the_done_notes_from_045_seconds() {
    let inbox = samples(Sound::Inbox);
    let both = samples(Sound::Both);
    for index in 0..at(0.45) - 1 {
        assert!((both[index] - inbox[index]).abs() <= 1, "sample {index}");
    }
    let differs = (at(0.46)..at(0.50)).filter(|index| (both[*index] - inbox[*index]).abs() > 50).count();
    assert!(differs > 100, "the Done notes are heard after 0.45 s: {differs}");
    assert!(near(pitch(&both, 0.47, 0.57), 392.0), "{}", pitch(&both, 0.47, 0.57));
}

#[test]
fn the_files_are_written_under_the_given_directory() {
    let dir = scratch("write");
    write_files(&dir).unwrap();
    for (name, sound) in [("inbox.wav", Sound::Inbox), ("done.wav", Sound::Done), ("both.wav", Sound::Both)] {
        assert_eq!(fs::read(dir.join(name)).unwrap(), wav(&samples(sound)), "{name}");
    }
    fs::remove_dir_all(&dir).unwrap();
}

// A new version's notes replace what an older version wrote.
#[test]
fn writing_again_replaces_old_files() {
    let dir = scratch("replace");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("done.wav"), b"an older sound").unwrap();
    write_files(&dir).unwrap();
    assert_eq!(fs::read(dir.join("done.wav")).unwrap(), wav(&samples(Sound::Done)));
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_system_player_is_afplay_on_macos_and_paplay_elsewhere() {
    let wanted = if cfg!(target_os = "macos") { "afplay" } else { "paplay" };
    assert_eq!(player(), wanted);
}
