//! `sign_release <file>`: signs a release's `SHA256SUMS` with a fresh key, for
//! trying `hulahoop update` against a release made by hand. Writes
//! `<file>.sig` beside the file and prints the public key on stdout, to be
//! given as `HULAHOOP_DEV_UPDATE_KEY`.

#[path = "../tests/support/signing.rs"]
mod signing;

use signing::Signer;
use std::env;
use std::path::PathBuf;
use std::process;

fn main() {
    let Some(file) = env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("usage: sign_release <file>");
        process::exit(2);
    };
    let signer = Signer::new();
    signer.sign_file(&file);
    println!("{}", signer.public_key());
}
