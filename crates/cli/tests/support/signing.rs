//! A minisign key pair made for a test, and signatures in the wrapping Tauri's
//! updater reads: a signature file is base64 of the signature box's text, a
//! public key is base64 of the public key box's text. Included by path from
//! the tests and from `examples/sign_release.rs`, since the crate has no
//! library to share it through.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use minisign::{KeyAlgorithm, KeyPair};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

/// A key pair without a password, as `tauri signer generate --ci` makes one.
pub struct Signer {
    pair: KeyPair,
}

impl Signer {
    /// A fresh key pair. Ed25519, the only algorithm `minisign-verify` reads.
    pub fn new() -> Signer {
        let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519)
            .expect("generate a minisign key pair");
        Signer { pair }
    }

    /// The public key as a build carries it: one line of base64.
    pub fn public_key(&self) -> String {
        let text = self
            .pair
            .pk
            .to_box()
            .expect("box the public key")
            .to_string();
        STANDARD.encode(text)
    }

    /// The signature of `data`, as the text of a `.sig` file.
    pub fn sign(&self, data: &[u8]) -> String {
        let signature = minisign::sign(
            Some(&self.pair.pk),
            &self.pair.sk,
            Cursor::new(data),
            None,
            None,
        )
        .expect("sign");
        STANDARD.encode(signature.to_string())
    }

    /// Writes the signature of `file` to `<file>.sig` beside it.
    pub fn sign_file(&self, file: &Path) -> PathBuf {
        let data = fs::read(file).expect("read the file to sign");
        let mut name = file.as_os_str().to_owned();
        name.push(".sig");
        let path = PathBuf::from(name);
        fs::write(&path, self.sign(&data)).expect("write the signature");
        path
    }
}
