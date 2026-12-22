//! The one rule for an address a page asks the shell to open: only a web
//! address goes out, so a page can never use `open_url` to launch a local file,
//! a script or another program.

/// `Ok` when `url` is an `https://` or `http://` address, else the refusal both
/// shells answer with.
pub(crate) fn web_address(url: &str) -> Result<(), String> {
    if url.starts_with("https://") || url.starts_with("http://") {
        Ok(())
    } else {
        Err(format!("{url} is not a web address"))
    }
}
