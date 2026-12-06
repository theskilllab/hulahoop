//! The systemd unit `hulahoop install` writes, and what a later install reads
//! back from it: the recorded `PATH`, address and port are kept unless a flag
//! names them, so a run from another terminal does not change the service.

use super::steps::{Layout, Wanted};

/// The unit's file name, under the layout's unit directory.
pub const UNIT_NAME: &str = "hulahoop.service";

/// The unit text for `wanted`, running the binary the layout installs.
pub fn render(wanted: &Wanted, layout: &Layout) -> String {
    let data_dir = wanted.data_dir.to_string_lossy();
    let env_file = wanted.home.join(".config/hulahoop/service.env");
    format!(
        "[Unit]\n\
         Description=Hulahoop server and runner\n\
         After=network.target\n\
         \n\
         [Service]\n\
         User={user}\n\
         WorkingDirectory={work}\n\
         Environment={path}\n\
         Environment=\"HULAHOOP_CGROUPS=1\"\n\
         EnvironmentFile=-{env_file}\n\
         ExecStart={exe} up --listen {listen} --port {port} --data-dir {data}\n\
         Restart=always\n\
         RestartSec=5\n\
         Delegate=yes\n\
         OOMPolicy=continue\n\
         \n\
         [Install]\n\
         WantedBy=multi-user.target\n",
        user = bare(&wanted.user),
        work = bare(&data_dir),
        path = quoted(&format!("PATH={}", wanted.path)),
        env_file = bare(&env_file.to_string_lossy()),
        exe = quoted(&layout.binary().to_string_lossy()),
        listen = quoted(&wanted.listen),
        port = wanted.port,
        data = quoted(&data_dir),
    )
}

/// A value systemd reads inside double quotes: a backslash and a quote are
/// escaped, and `%` is doubled because systemd expands `%` specifiers.
pub fn quoted(value: &str) -> String {
    let mut out = String::from("\"");
    for character in value.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '%' => out.push_str("%%"),
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

/// A value systemd reads as it stands, where only specifiers are expanded.
fn bare(value: &str) -> String {
    value.replace('%', "%%")
}

/// What a unit this code wrote records. Each field is `None` when the unit
/// does not say it, such as one edited by hand.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Recorded {
    /// The `PATH` the service runs with.
    pub path: Option<String>,
    /// The address the server listens on.
    pub listen: Option<String>,
    /// The server's port.
    pub port: Option<u16>,
}

impl Recorded {
    /// Reads the recorded values from a unit's text.
    pub fn read(text: &str) -> Recorded {
        let mut recorded = Recorded::default();
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("Environment=\"PATH=") {
                recorded.path = unquote(rest).map(|(value, _)| value);
            }
            if let Some(rest) = line.strip_prefix("ExecStart=") {
                recorded.listen = after(rest, " --listen \"")
                    .and_then(unquote)
                    .map(|(v, _)| v);
                recorded.port = after(rest, " --port ")
                    .and_then(|tail| tail.split_whitespace().next())
                    .and_then(|port| port.parse().ok());
            }
        }
        recorded
    }
}

fn after<'a>(text: &'a str, marker: &str) -> Option<&'a str> {
    text.find(marker).map(|at| &text[at + marker.len()..])
}

/// The value of a quoted string whose opening quote is already consumed, and
/// the text after its closing quote.
fn unquote(text: &str) -> Option<(String, &str)> {
    let mut value = String::new();
    let mut characters = text.char_indices();
    while let Some((at, character)) = characters.next() {
        match character {
            '"' => return Some((value, &text[at + 1..])),
            '\\' | '%' => {
                let (_, next) = characters.next()?;
                value.push(next);
            }
            other => value.push(other),
        }
    }
    None
}
