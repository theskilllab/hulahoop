//! The built-in server: started by the shell unless one already answers on
//! the data folder.

use std::fs;
use std::path::Path;
use std::process::Child;
use std::thread;
use std::time::{Duration, Instant};

pub mod probe;

#[cfg(test)]
mod tests;

const POLL: Duration = Duration::from_millis(120);
const START_LIMIT: Duration = Duration::from_secs(30);

/// Makes sure a server answers on `data_dir`: `Ok(None)` when one already
/// does, `Ok(Some(child))` when `start` had to start it, `Err` with the reason
/// when it could not be started.
///
/// A `connection.json` alone proves nothing: a crash or a shutdown leaves it
/// behind, and trusting it would leave the app without a server for good. A
/// server started by `just dev` on the same folder answers, and is left alone.
pub fn ensure(
    data_dir: &Path,
    start: impl FnOnce() -> Result<Child, String>,
) -> Result<Option<Child>, String> {
    if probe::answers(data_dir) {
        return Ok(None);
    }
    remove_connection(data_dir);
    let mut child = start()?;
    match wait_until_answering(data_dir, &mut child) {
        Ok(()) => Ok(Some(child)),
        Err(reason) => {
            let _ = child.kill();
            let _ = child.wait();
            remove_connection(data_dir);
            Err(reason)
        }
    }
}

fn wait_until_answering(data_dir: &Path, child: &mut Child) -> Result<(), String> {
    let deadline = Instant::now() + START_LIMIT;
    while Instant::now() < deadline {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!(
                "the server stopped as soon as it started ({status})"
            ));
        }
        if probe::answers(data_dir) {
            return Ok(());
        }
        thread::sleep(POLL);
    }
    Err(format!(
        "the server did not answer in {}s",
        START_LIMIT.as_secs()
    ))
}

/// A missing file is what we want anyway, so its absence is not an error.
fn remove_connection(data_dir: &Path) {
    let _ = fs::remove_file(data_dir.join("connection.json"));
}
