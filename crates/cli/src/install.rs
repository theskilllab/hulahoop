//! `hulahoop install`: sets the release up as one systemd service that runs as
//! the person who ran it. It runs as that person and asks `sudo` for each
//! command that needs root, printing the command first. A second run with
//! nothing to change runs no `sudo` at all. Before any of that it guides the
//! person through what a run needs from the machine (`prerequisites`).

mod needs;
mod steps;
mod unit;

#[cfg(test)]
mod tests;

use crate::platform_data_dir;
use crate::prerequisites::look::Places;
use crate::prerequisites::machine::ThisMachine;
use crate::prerequisites::{self, Answers, Packages, Way};
use anyhow::{bail, Context, Result};
use serde_json::Value;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};
use std::{env, fs};
pub(crate) use steps::Layout;
use steps::{clean_path, Flags, ServiceState, Step, Wanted, Who};
use unit::{Recorded, UNIT_NAME};

/// How long the service gets to write its connection file.
const SERVER_WAIT: Duration = Duration::from_secs(30);

/// Runs `hulahoop install` with the arguments after `install`.
pub fn run(args: &[String]) -> Result<()> {
    let flags = parse(args)?;
    if let Some(reason) = refusal(&Machine::look()) {
        bail!(reason);
    }
    let layout = Layout::system();
    let exe = env::current_exe().context("locating this executable")?;
    let wanted = wanted(&flags, &layout, &exe)?;
    prepare(&wanted, &layout)?;
    let path = format!("{}:{}", layout.tools().display(), wanted.path);
    let mut machine = ThisMachine::new(
        Places::system(path.clone(), &wanted.home),
        wanted.data_dir.join("install"),
    );
    let unmet = prerequisites::guide(&mut machine, &flags.answers);
    let steps = steps::steps(&wanted, &layout, &exe, service_state())?;
    apply(&steps)?;
    let url = wait_for_server(&wanted.data_dir)?;
    println!("\nHulahoop runs at {url}");
    println!("first owner: hulahoop user setup-link");
    println!(
        "the token: jq -r .token {}",
        wanted.data_dir.join("connection.json").display()
    );
    let unmet = needs::unmet(&path, &unmet);
    if unmet.is_empty() {
        return Ok(());
    }
    println!("\nHulahoop is installed and running, but no run can start until:");
    for need in &unmet {
        println!("- {need}");
    }
    bail!("{} need(s) of a run are not met", unmet.len())
}

fn parse(args: &[String]) -> Result<Flags> {
    let mut flags = Flags::default();
    let mut by_hand = false;
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--listen" => {
                index += 1;
                flags.listen = Some(
                    args.get(index)
                        .context("--listen needs an address")?
                        .clone(),
                );
            }
            "--port" => {
                index += 1;
                let port = args.get(index).context("--port needs a number")?;
                flags.port = Some(
                    port.parse()
                        .with_context(|| format!("--port {port} is not a port"))?,
                );
            }
            "--refresh-path" => flags.refresh_path = true,
            "--install-packages" => flags.answers.packages = Packages::Yes,
            "--sandbox" => {
                index += 1;
                flags.answers.sandbox = match args.get(index).map(String::as_str) {
                    Some("narrow") => Way::Narrow,
                    Some("wide") => Way::Wide,
                    _ => bail!("--sandbox takes narrow or wide"),
                };
            }
            "--prerequisites-by-hand" => by_hand = true,
            other => bail!("unknown argument {other}"),
        }
        index += 1;
    }
    if by_hand {
        if flags.answers != Answers::default() {
            bail!("--prerequisites-by-hand changes nothing, so it cannot go with --install-packages or --sandbox");
        }
        flags.answers = Answers {
            packages: Packages::ByHand,
            sandbox: Way::ByHand,
        };
    }
    Ok(flags)
}

/// The facts a refusal is decided on.
#[derive(Debug, Clone, Copy)]
pub struct Machine {
    /// The binary was built for Linux.
    pub linux: bool,
    /// `/etc/NIXOS` exists or os-release says `ID=nixos`.
    pub nixos: bool,
    /// `/run/systemd/system` exists.
    pub systemd: bool,
    /// The user id is 0.
    pub root: bool,
    /// `HOME` is set.
    pub home: bool,
}

impl Machine {
    fn look() -> Machine {
        let os_release = fs::read_to_string("/etc/os-release").unwrap_or_default();
        Machine {
            linux: cfg!(target_os = "linux"),
            nixos: Path::new("/etc/NIXOS").exists()
                || os_release.lines().any(|line| line.trim() == "ID=nixos"),
            systemd: Path::new("/run/systemd/system").is_dir(),
            root: output_of("id", &["-u"]).as_deref() == Some("0"),
            home: env::var_os("HOME").is_some_and(|home| !home.is_empty()),
        }
    }
}

/// Why this machine gets no install, checked in this order, or `None`.
pub fn refusal(machine: &Machine) -> Option<&'static str> {
    if !machine.linux {
        return Some(
            "hulahoop install is for Linux with systemd; on a Mac the app carries its own server",
        );
    }
    if machine.nixos {
        return Some(
            "this is NixOS: use the module, services.hulahoop (docs/INSTALL.md, \"Installing with Nix\")",
        );
    }
    if !machine.systemd {
        return Some(
            "this machine does not run systemd, and hulahoop install sets up a systemd service",
        );
    }
    if machine.root {
        return Some("run hulahoop install as the person the service should run as, not as root; it asks for sudo itself");
    }
    if !machine.home {
        return Some("HOME is not set, so hulahoop install cannot tell whose service this is");
    }
    None
}

fn wanted(flags: &Flags, layout: &Layout, exe: &Path) -> Result<Wanted> {
    let who = Who {
        user: output_of("id", &["-un"]).context("asking `id -un` for the user name")?,
        home: PathBuf::from(env::var_os("HOME").context("HOME is not set")?),
        data_dir: platform_data_dir()?,
    };
    let recorded = fs::read_to_string(layout.unit())
        .ok()
        .map(|text| Recorded::read(&text));
    let own_tools = exe
        .parent()
        .map(|dir| dir.join("tools"))
        .unwrap_or_default();
    let shell_path = clean_path(&env::var_os("PATH").unwrap_or_default(), &own_tools);
    Ok(Wanted::resolve(who, flags, recorded, shell_path))
}

/// As the user, no `sudo`: the data directory, private, and the unit to copy.
fn prepare(wanted: &Wanted, layout: &Layout) -> Result<()> {
    if !wanted.data_dir.exists() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&wanted.data_dir)
            .with_context(|| format!("creating {}", wanted.data_dir.display()))?;
    }
    let staged = wanted.staged_unit();
    let text = unit::render(wanted, layout);
    if fs::read_to_string(&staged).ok().as_deref() != Some(text.as_str()) {
        fs::create_dir_all(staged.parent().context("the staged unit has a directory")?)?;
        fs::write(&staged, text).with_context(|| format!("writing {}", staged.display()))?;
        fs::set_permissions(&staged, fs::Permissions::from_mode(0o644))?;
    }
    Ok(())
}

fn service_state() -> ServiceState {
    let says = |verb: &str| output_of("systemctl", &[verb, UNIT_NAME]);
    ServiceState {
        enabled: says("is-enabled").as_deref() == Some("enabled"),
        active: says("is-active").as_deref() == Some("active"),
    }
}

fn apply(steps: &[Step]) -> Result<()> {
    if steps.is_empty() {
        println!("nothing to change");
        return Ok(());
    }
    if !on_path("sudo") {
        for step in steps {
            println!("sudo {}", shell_words(&step.argv()));
        }
        bail!("sudo is not on PATH: run these as root, then run `hulahoop install` again");
    }
    for step in steps {
        let argv = step.argv();
        let line = format!("sudo {}", shell_words(&argv));
        println!("{line}");
        let status = Command::new("sudo")
            .args(&argv)
            .status()
            .with_context(|| format!("running {line}"))?;
        if !status.success() {
            bail!("`{line}` failed with {status}; nothing after it was run");
        }
    }
    Ok(())
}

/// Waits for the service's connection file and gives the address in it.
fn wait_for_server(data_dir: &Path) -> Result<String> {
    let connection = data_dir.join("connection.json");
    let deadline = Instant::now() + SERVER_WAIT;
    while Instant::now() < deadline {
        let value = fs::read(&connection)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        if let Some(url) = value.as_ref().and_then(|value| value["url"].as_str()) {
            return Ok(url.to_string());
        }
        thread::sleep(Duration::from_millis(200));
    }
    bail!(
        "the service did not write {} within 30s; see `journalctl -u {UNIT_NAME}`",
        connection.display()
    )
}

/// The trimmed stdout of `program args`, or none when it could not run or failed.
pub(crate) fn output_of(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Whether `program` is a file in a directory of PATH.
pub(crate) fn on_path(program: &str) -> bool {
    env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .any(|dir| dir.join(program).is_file())
}

/// The argv as a person would type it: a word with anything but plain
/// characters is single-quoted.
pub fn shell_words(argv: &[String]) -> String {
    argv.iter()
        .map(|word| {
            let plain = !word.is_empty()
                && word
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_./:=+@%".contains(c));
            if plain {
                word.clone()
            } else {
                format!("'{}'", word.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
