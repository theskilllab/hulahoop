//! Whether the server named in `connection.json` answers a request carrying
//! its token.

use std::path::Path;

/// True only when the server that `data_dir/connection.json` names answers a
/// GraphQL request with its token within a short time.
pub fn answers(data_dir: &Path) -> bool {
    let _ = data_dir;
    todo!("probe::answers is not written yet")
}
