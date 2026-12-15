//! `hulahoop update`: reads the latest release and brings this install to it.
//! `--check` only reads; the installing half is in `apply`.

mod apply;
mod host;
mod kind;
mod release;
mod say;
mod server;
mod service;
mod unpacked;
mod verify;

#[cfg(test)]
mod tests;

use crate::install::Layout;
use crate::platform_data_dir;
use anyhow::{bail, Result};
use host::{Host, Latest, Place, ThisHost};
use hulahoop_core::release as built;
use kind::{Facts, Kind};
use release::Release;
use server::Server;
use service::Service;
use unpacked::Unpacked;

/// The arguments of `hulahoop update`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Flags {
    /// `--check`: say what would be done, and do nothing.
    pub check: bool,
    /// `--wait`: wait for the work in flight instead of refusing.
    pub wait: bool,
}

impl Flags {
    fn parse(args: &[String]) -> Result<Flags> {
        let mut flags = Flags::default();
        for arg in args {
            match arg.as_str() {
                "--check" => flags.check = true,
                "--wait" => flags.wait = true,
                other => bail!(say::unknown_argument(other)),
            }
        }
        if flags.check && flags.wait {
            bail!(say::CHECK_WITH_WAIT);
        }
        Ok(flags)
    }
}

/// Runs `hulahoop update` with the arguments after `update`.
pub async fn run(args: &[String]) -> Result<()> {
    let flags = Flags::parse(args)?;
    let facts = kind::look()?;
    if !flags.check && kind::kind(&facts) == Kind::Service {
        if let Some(reason) = service::refusal(service::is_root()) {
            bail!(reason);
        }
    }
    let key = built::update_key();
    let has_key = key.is_some();
    let data_dir = platform_data_dir()?;
    let place = match kind::kind(&facts) {
        Kind::Unpacked => Place::Unpacked(Unpacked::new(facts.exe.clone(), data_dir.clone())),
        _ => Place::Service(Service::new(Layout::system(), &data_dir)),
    };
    let mut host = ThisHost::new(Release::open()?, key, Server::new(data_dir)?, place);
    flow(&mut host, &facts, has_key, flags).await
}

/// What `hulahoop update` answers for the install `facts` describe, `key`
/// saying whether this build can verify a release.
async fn flow(host: &mut impl Host, facts: &Facts, key: bool, flags: Flags) -> Result<()> {
    let kind = kind::kind(facts);
    if kind == Kind::App {
        bail!(say::APP);
    }
    if kind == Kind::Nix {
        return nix(host, flags);
    }
    if !flags.check {
        if kind == Kind::Development {
            bail!(say::DEVELOPMENT);
        }
        if !key {
            bail!(say::NO_KEY);
        }
    }
    let latest = host.latest()?;
    let Some(installed) = facts.version.as_deref() else {
        host.say(&say::installed(say::DEVELOPMENT_BUILD));
        host.say(&say::latest(&latest.version, latest.verified));
        return Ok(());
    };
    host.say(&say::installed(installed));
    host.say(&say::latest(&latest.version, latest.verified));
    compare(host, kind, &latest, installed, flags).await
}

/// A nix build says where its updates come from, reading the latest release
/// only to name it.
fn nix(host: &mut impl Host, flags: Flags) -> Result<()> {
    let latest = match host.latest() {
        Ok(latest) => say::nix_latest(&latest.version, latest.verified),
        Err(error) => say::nix_unread(&format!("{error:#}")),
    };
    host.say(say::NIX_BUILT);
    host.say(&latest);
    host.say(say::NIX_HOW);
    if !flags.check {
        bail!(say::NIX_REFUSED);
    }
    Ok(())
}

/// The answer once both releases are known.
async fn compare(
    host: &mut impl Host,
    kind: Kind,
    latest: &Latest,
    installed: &str,
    flags: Flags,
) -> Result<()> {
    let version = latest.version.as_str();
    let Some(newer) = built::newer(version, installed) else {
        bail!(say::not_numbers(version, installed));
    };
    if !newer {
        if built::newer(installed, version) == Some(true) {
            host.say(&say::is_newer(installed));
        } else {
            host.say(&say::is_latest(version));
        }
        return Ok(());
    }
    if flags.check {
        host.say(&say::available(version));
        return Ok(());
    }
    apply::apply(host, kind, version, installed, flags).await
}
