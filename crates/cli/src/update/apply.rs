//! The installing half of `hulahoop update`: it never starts while a run is
//! active, holds the queue only once the verified release is ready, swaps,
//! confirms through the server's own answer and puts the old version back
//! when the new one does not answer.

use crate::update::host::Host;
use crate::update::kind::Kind;
use crate::update::server::Active;
use crate::update::{say, Flags};
use anyhow::{bail, Result};
use std::time::Duration;

/// How long `--wait` waits between two asks for the hold.
const WAIT_PAUSE: Duration = Duration::from_secs(5);

/// How long the confirm waits between two asks.
const CONFIRM_PAUSE: Duration = Duration::from_secs(1);

/// How many times the confirm asks the restarted server.
const CONFIRM_TRIES: usize = 60;

/// Brings the install of `kind` from `installed` to `latest`.
pub async fn apply(
    host: &mut impl Host,
    kind: Kind,
    latest: &str,
    installed: &str,
    flags: Flags,
) -> Result<()> {
    if let Some(status) = host.active().await? {
        if !flags.wait && !status.active.is_empty() {
            return refuse(host, &status.active);
        }
    }
    if kind == Kind::Unpacked {
        bail!(say::UNPACKED);
    }
    host.fetch()?;
    host.authorize()?;
    take_hold(host, flags).await?;
    let installed_ok = install(host, latest).await?;
    let confirmed = confirm(host, latest).await;
    settle(host, installed_ok, confirmed, latest, installed).await
}

/// Names each active entry and refuses.
fn refuse(host: &mut impl Host, active: &[Active]) -> Result<()> {
    for entry in active {
        host.say(&say::running_line(entry));
    }
    bail!(say::NOTHING_INSTALLED)
}

/// Asks for the hold until it is given, or there is no server to give it.
/// The server leaves no hold when it refuses, so none stands while this
/// waits.
async fn take_hold(host: &mut impl Host, flags: Flags) -> Result<()> {
    let mut said: Option<String> = None;
    loop {
        let Some(status) = host.hold().await? else {
            return Ok(());
        };
        if status.held {
            return Ok(());
        }
        if !flags.wait {
            return refuse(host, &status.active);
        }
        let waiting = status.active.first().map_or_else(
            || say::WAITING_FOR_HOLD.to_string(),
            |entry| say::waiting(&say::name(entry)),
        );
        if said.as_deref() != Some(waiting.as_str()) {
            host.say(&waiting);
            said = Some(waiting);
        }
        host.keep_authorized();
        host.pause(WAIT_PAUSE).await;
    }
}

/// Backs up and swaps; whether the new release's install exited 0. A failed
/// backup gives the hold back, since nothing restarts.
async fn install(host: &mut impl Host, latest: &str) -> Result<bool> {
    if let Err(error) = host.back_up() {
        let _ = host.release_hold().await;
        return Err(error);
    }
    host.say(&say::installing(latest));
    Ok(host.swap())
}

/// Whether the server answers with `latest` within the tries. An error or
/// no server is "not yet": the service is restarting.
async fn confirm(host: &mut impl Host, latest: &str) -> bool {
    for _ in 0..CONFIRM_TRIES {
        if let Ok(Some(status)) = host.active().await {
            if status.version.as_deref() == Some(latest) {
                return true;
            }
        }
        host.pause(CONFIRM_PAUSE).await;
    }
    false
}

/// The end: done, done with unmet needs, or the old version put back.
async fn settle(
    host: &mut impl Host,
    installed_ok: bool,
    confirmed: bool,
    latest: &str,
    installed: &str,
) -> Result<()> {
    if confirmed && installed_ok {
        host.say(&say::running(latest));
        return Ok(());
    }
    if confirmed {
        host.say(&say::unmet_needs(latest));
        bail!(say::UNMET);
    }
    let put_back = host.put_back();
    // The old server may never have restarted, and would hold until expiry.
    let _ = host.release_hold().await;
    if put_back {
        bail!(say::put_back(latest, installed));
    }
    bail!(say::put_back_failed(latest, installed, &host.previous()))
}
