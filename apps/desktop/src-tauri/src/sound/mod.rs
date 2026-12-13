//! The Inbox and Done sounds, played by the system's player so they are heard
//! whether or not the window is in front.
//!
//! The page decides when to play (`apps/desktop/src/useSounds.ts`); this module
//! only writes the sounds to files once and hands a file to the player.

#[cfg(test)]
mod tests;
pub mod wave;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::thread;

use crate::desktop::data_dir;

/// The sounds the page can ask for. `Both` is the Inbox notes with the Done
/// notes after a short gap, in one file, so the gap is exact.
#[derive(serde::Deserialize, Debug, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Sound {
    Inbox,
    Done,
    Both,
}

const ALL: [Sound; 3] = [Sound::Inbox, Sound::Done, Sound::Both];

impl Sound {
    fn file_name(self) -> &'static str {
        match self {
            Sound::Inbox => "inbox.wav",
            Sound::Done => "done.wav",
            Sound::Both => "both.wav",
        }
    }
}

/// Writes every sound into `dir`, replacing what is there, so a new version's
/// notes replace an older version's files.
pub fn write_files(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    for sound in ALL {
        fs::write(
            dir.join(sound.file_name()),
            wave::wav(&wave::samples(sound)),
        )?;
    }
    Ok(())
}

/// The program that plays a WAV file on this system.
pub fn player() -> &'static str {
    if cfg!(target_os = "macos") {
        "afplay"
    } else {
        "paplay"
    }
}

/// The directory holding the sounds, written on the first call in this process.
fn sounds_dir() -> Result<&'static PathBuf, String> {
    static WRITTEN: OnceLock<Result<PathBuf, String>> = OnceLock::new();
    WRITTEN
        .get_or_init(|| {
            let dir = data_dir().join("sounds");
            write_files(&dir).map_err(|error| {
                format!("cannot write the sounds in {}: {error}", dir.display())
            })?;
            Ok(dir)
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Plays a sound in its own process and returns at once.
#[tauri::command]
pub fn play_sound(sound: Sound) -> Result<(), String> {
    let path = sounds_dir()?.join(sound.file_name());
    let mut child = Command::new(player())
        .arg(&path)
        .spawn()
        .map_err(|error| format!("cannot start {}: {error}", player()))?;
    // Reap it, so every sound does not leave a zombie behind.
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
