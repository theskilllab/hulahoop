//! Which APNs host the app's device token belongs to.
//!
//! APNs has two hosts, sandbox and production, and a token only works on the
//! one it was issued for. A debug build is signed for development and gets a
//! sandbox token; a build for TestFlight or the App Store gets a production
//! one. The page sends the answer with the token to `PUT /auth/device`.

/// The APNs host for a build: `sandbox` when it is a debug build.
pub(crate) fn environment(debug: bool) -> &'static str {
    if debug {
        "sandbox"
    } else {
        "production"
    }
}

/// Tells the page which APNs host this build's device token belongs to.
#[tauri::command]
pub fn push_environment() -> &'static str {
    environment(cfg!(debug_assertions))
}
