//! The built-in server: started by the shell unless one already answers on
//! the data folder.

use std::path::Path;
use std::process::Child;

pub mod probe;

#[cfg(test)]
mod tests;

/// Makes sure a server answers on `data_dir`: `Ok(None)` when one already
/// does, `Ok(Some(child))` when `start` had to start it, `Err` with the reason
/// when it could not be started.
pub fn ensure(
    data_dir: &Path,
    start: impl FnOnce() -> Result<Child, String>,
) -> Result<Option<Child>, String> {
    let _ = (data_dir, start);
    todo!("server::ensure is not written yet")
}
