//! The real [`Host`]: questions on the terminal, `sudo` for each command,
//! printed first, and files staged in the person's data directory.

use super::look::{self, Places};
use super::{Found, Host};
use crate::install::shell_words;
use anyhow::{Context, Result};
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

/// This machine, as `hulahoop install` changes it.
pub struct ThisMachine {
    places: Places,
    /// Where files are written as the person before `sudo` copies them.
    staging: PathBuf,
}

impl ThisMachine {
    /// The machine as `look` reads it at `places`, staging under `staging`.
    pub fn new(places: Places, staging: PathBuf) -> ThisMachine {
        ThisMachine { places, staging }
    }
}

impl Host for ThisMachine {
    fn look(&mut self) -> Found {
        look::look(&self.places)
    }

    /// Asks on `/dev/tty`, because the documented install pipes the script
    /// into `bash` and stdin is that pipe.
    fn ask(&mut self, question: &str) -> Option<bool> {
        let mut tty: File = OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .ok()?;
        write!(tty, "{question} ").ok()?;
        tty.flush().ok()?;
        let mut line = String::new();
        if BufReader::new(tty).read_line(&mut line).is_err() {
            return Some(false);
        }
        let answer = line.trim().to_ascii_lowercase();
        Some(answer == "y" || answer == "yes")
    }

    fn sudo(&mut self, argv: &[String]) -> bool {
        let mut argv = argv.to_vec();
        if argv
            .first()
            .is_some_and(|program| program == "apparmor_parser")
        {
            if let Some(parser) = look::apparmor_parser(&self.places.path) {
                argv[0] = parser.display().to_string();
            }
        }
        println!("sudo {}", shell_words(&argv));
        Command::new("sudo")
            .args(&argv)
            .status()
            .is_ok_and(|status| status.success())
    }

    fn stage(&mut self, name: &str, text: &str) -> Result<PathBuf> {
        fs::create_dir_all(&self.staging)
            .with_context(|| format!("creating {}", self.staging.display()))?;
        let path = self.staging.join(name);
        fs::write(&path, text).with_context(|| format!("writing {}", path.display()))?;
        fs::set_permissions(&path, Permissions::from_mode(0o644))?;
        Ok(path)
    }

    fn say(&mut self, text: &str) {
        println!("{text}\n");
    }
}
