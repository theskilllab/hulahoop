//! Fails on a Rust source file past 500 lines of code and on a test module
//! written inline in a source file. `just lint` runs it.

mod judge;
mod known;
mod measure;
mod walk;

#[cfg(test)]
mod tests;

use judge::{judge, Problem};
use known::{parse, render, KNOWN_PATH};
use measure::{measure, Measure};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::{env, fs, process};

/// What the command line asks for.
struct Args {
    list: bool,
    root: PathBuf,
}

fn main() {
    let args = match parse_args(env::args().skip(1)) {
        Ok(args) => args,
        Err(message) => fail(&message),
    };
    if args.list {
        match measure_tree(&args.root) {
            Ok(measured) => print!("{}", render(&measured)),
            Err(error) => fail(&error.to_string()),
        }
        return;
    }
    match check(&args.root) {
        Ok(problems) if problems.is_empty() => {}
        Ok(problems) => {
            for problem in problems {
                eprintln!("{problem}");
            }
            process::exit(1);
        }
        Err(error) => fail(&error.to_string()),
    }
}

/// `[--list] [root]`, in either order.
fn parse_args(args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut list = false;
    let mut root = None;
    for arg in args {
        if arg == "--list" {
            list = true;
        } else if arg.starts_with('-') {
            return Err(format!(
                "unknown option {arg}. Usage: hulahoop-source-check [--list] [root]"
            ));
        } else if root.replace(PathBuf::from(&arg)).is_some() {
            return Err(format!(
                "more than one root ({arg}). Usage: hulahoop-source-check [--list] [root]"
            ));
        }
    }
    let root = root.unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."));
    Ok(Args { list, root })
}

fn fail(message: &str) -> ! {
    eprintln!("hulahoop-source-check: {message}");
    process::exit(2);
}

/// Walks `root`, measures every source file, reads the list and judges.
fn check(root: &Path) -> io::Result<Vec<Problem>> {
    let measured = measure_tree(root)?;
    let known = match fs::read_to_string(root.join(KNOWN_PATH)) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(error) => return Err(named(KNOWN_PATH, error)),
    };
    Ok(judge(&measured, &parse(&known)))
}

/// Every source file under `root` with its measure.
fn measure_tree(root: &Path) -> io::Result<Vec<(String, Measure)>> {
    walk::source_files(root)?
        .into_iter()
        .map(|path| {
            let text = fs::read_to_string(root.join(&path)).map_err(|e| named(&path, e))?;
            let measure = measure(&text);
            Ok((path, measure))
        })
        .collect()
}

/// `error` with the path it happened at, so the one line printed names it.
fn named(path: &str, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{path}: {error}"))
}
