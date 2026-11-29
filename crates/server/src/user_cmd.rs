//! `hulahoop user …`: the headless way to set a server up, for a host where
//! nobody can open the setup link in a browser.

use crate::{auth, db};
use anyhow::{bail, Context};
use std::path::PathBuf;

const USAGE: &str = "usage: HULAHOOP_PASSWORD=… hulahoop user create --owner --name NAME \
     --email EMAIL [--data-dir DIR]\n       \
     With no HULAHOOP_PASSWORD, a terminal is asked for it. --password PASSWORD also works, \
     but ps and shell history show it.\n       \
     hulahoop user setup-link [--data-dir DIR]";

#[derive(Default)]
struct Options {
    data_dir: Option<PathBuf>,
    owner: bool,
    name: Option<String>,
    email: Option<String>,
    password: Option<String>,
}

fn parse(args: &[String]) -> anyhow::Result<Options> {
    let mut options = Options::default();
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let mut value = |what: &str| {
            args.next()
                .cloned()
                .with_context(|| format!("{flag} needs {what}"))
        };
        match flag.as_str() {
            "--owner" => options.owner = true,
            "--data-dir" => options.data_dir = Some(PathBuf::from(value("a path")?)),
            "--name" => options.name = Some(value("a name")?),
            "--email" => options.email = Some(value("an email")?),
            "--password" => options.password = Some(value("a password")?),
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    Ok(options)
}

pub async fn run(args: Vec<String>) -> anyhow::Result<()> {
    let Some((command, rest)) = args.split_first() else {
        bail!("{USAGE}");
    };
    let options = parse(rest)?;
    let data_dir = options.data_dir.clone().unwrap_or_else(|| {
        std::env::var_os("HULAHOOP_DATA")
            .map(PathBuf::from)
            .unwrap_or_else(crate::default_data_dir)
    });
    let database = db::Db::open(&data_dir).await?;
    database.seed_local().await?;
    match command.as_str() {
        "create" => create(&database, options).await,
        "setup-link" => setup_link(&database, &data_dir).await,
        other => bail!("unknown user command {other}\n{USAGE}"),
    }
}

async fn create(database: &db::Db, options: Options) -> anyhow::Result<()> {
    if !options.owner {
        bail!("only the first owner can be created here; invite others from Settings → Members\n{USAGE}");
    }
    let (Some(name), Some(email)) = (options.name, options.email) else {
        bail!("--name and --email are required\n{USAGE}");
    };
    let password = resolve_password(
        options.password,
        std::env::var("HULAHOOP_PASSWORD").ok(),
        || prompt_password().context("a password is needed: set HULAHOOP_PASSWORD"),
    )?;
    match auth::create_owner(database, &name, &email, &password).await {
        Ok(()) => {
            println!("{email} is now the owner; sign in from the Hulahoop app");
            Ok(())
        }
        Err(error) => bail!("{}", auth::describe(&error)),
    }
}

/// `--password` wins over `HULAHOOP_PASSWORD`; with neither, ask.
fn resolve_password(
    flag: Option<String>,
    env: Option<String>,
    prompt: impl FnOnce() -> anyhow::Result<String>,
) -> anyhow::Result<String> {
    match flag.or(env) {
        Some(password) => Ok(password),
        None => prompt(),
    }
}

/// Switches terminal echo off and restores it on drop, also on an early return.
struct EchoOff(libc::termios);

impl EchoOff {
    fn new() -> anyhow::Result<Self> {
        // SAFETY: tcgetattr fills a termios we own; fd 0 is only read.
        let saved = unsafe {
            let mut term = std::mem::zeroed::<libc::termios>();
            if libc::tcgetattr(0, &mut term) != 0 {
                bail!("stdin is not a terminal");
            }
            term
        };
        let mut quiet = saved;
        quiet.c_lflag &= !libc::ECHO;
        // SAFETY: `quiet` is a valid termios from tcgetattr.
        if unsafe { libc::tcsetattr(0, libc::TCSANOW, &quiet) } != 0 {
            bail!("could not turn off echo");
        }
        Ok(Self(saved))
    }
}

impl Drop for EchoOff {
    fn drop(&mut self) {
        // SAFETY: restores the termios saved in `new`.
        unsafe { libc::tcsetattr(0, libc::TCSANOW, &self.0) };
    }
}

fn read_hidden(label: &str) -> anyhow::Result<String> {
    let _echo = EchoOff::new()?;
    eprint!("{label}: ");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    eprintln!();
    Ok(line.trim_end_matches(['\r', '\n']).to_string())
}

fn prompt_password() -> anyhow::Result<String> {
    let password = read_hidden("Password")?;
    if read_hidden("Confirm")? != password {
        bail!("the two passwords differ");
    }
    Ok(password)
}

/// A fresh single-use link, for a server whose first link expired.
async fn setup_link(database: &db::Db, data_dir: &std::path::Path) -> anyhow::Result<()> {
    if !auth::needs_setup(database).await? {
        bail!("this server already has an owner; there is nothing to set up");
    }
    let token = auth::issue_setup_token(database).await?;
    let base = std::fs::read(data_dir.join("connection.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|connection| connection["url"].as_str().map(str::to_string))
        .unwrap_or_else(|| "http://<server address>".into());
    println!("{base}/setup?token={token}  (valid 30 minutes, one use)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn never() -> anyhow::Result<String> {
        panic!("the prompt must not run when a password was given")
    }

    #[test]
    fn the_flag_wins_over_the_variable() {
        let got = resolve_password(Some("flag".into()), Some("env".into()), never).unwrap();
        assert_eq!(got, "flag");
    }

    #[test]
    fn the_variable_is_used_without_prompting() {
        let got = resolve_password(None, Some("env".into()), never).unwrap();
        assert_eq!(got, "env");
    }

    #[test]
    fn with_neither_it_asks_the_prompt() {
        let got = resolve_password(None, None, || Ok("typed".into())).unwrap();
        assert_eq!(got, "typed");
    }

    #[test]
    fn a_failing_prompt_fails_the_command() {
        let got = resolve_password(None, None, || anyhow::bail!("no terminal"));
        assert!(got.is_err());
    }

    #[test]
    fn the_usage_leads_with_the_variable_and_warns_about_the_flag() {
        let create = USAGE.lines().next().unwrap();
        let var = create.find("HULAHOOP_PASSWORD").expect("variable in usage");
        let flag = create.find("--password").unwrap_or(usize::MAX);
        assert!(
            var < flag,
            "usage must lead with HULAHOOP_PASSWORD: {create}"
        );
        assert!(
            USAGE.contains("ps"),
            "usage must say --password shows in ps"
        );
    }
}
