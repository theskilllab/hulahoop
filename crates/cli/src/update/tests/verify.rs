//! The signature of a release's `SHA256SUMS`, in Tauri's wrapping.

use super::signing::Signer;
use crate::update::verify::signed;

const SUMS: &[u8] = b"0123abcd  VERSION\n";

fn refusal(sums: &[u8], signature: &str, key: &str) -> String {
    format!("{:#}", signed(sums, signature, key).expect_err("refused"))
}

#[test]
fn a_good_signature_passes() {
    let signer = Signer::new();
    signed(SUMS, &signer.sign(SUMS), &signer.public_key()).expect("verified");
}

#[test]
fn a_changed_byte_does_not_match() {
    let signer = Signer::new();
    let signature = signer.sign(SUMS);
    let mut changed = SUMS.to_vec();
    changed[0] ^= 1;
    let error = refusal(&changed, &signature, &signer.public_key());
    assert!(
        error.contains("the signature of SHA256SUMS does not match this build's update key"),
        "{error}"
    );
}

#[test]
fn another_key_does_not_match() {
    let signature = Signer::new().sign(SUMS);
    let error = refusal(SUMS, &signature, &Signer::new().public_key());
    assert!(
        error.contains("the signature of SHA256SUMS does not match this build's update key"),
        "{error}"
    );
}

#[test]
fn text_that_is_not_a_signature_is_said_to_be_one_that_cannot_be_read() {
    let signer = Signer::new();
    for signature in ["not a signature", "bm90IGEgc2lnbmF0dXJl", ""] {
        let error = refusal(SUMS, signature, &signer.public_key());
        assert!(error.contains("SHA256SUMS.sig"), "{signature:?}: {error}");
        assert!(
            error.contains("cannot be read as a signature"),
            "{signature:?}: {error}"
        );
        assert!(!error.contains("does not match"), "{signature:?}: {error}");
    }
}

#[test]
fn a_key_that_cannot_be_read_says_so() {
    let signer = Signer::new();
    let error = refusal(SUMS, &signer.sign(SUMS), "not a key");
    assert!(
        error.contains("key in this build cannot be read"),
        "{error}"
    );
    assert!(!error.contains("as a signature"), "{error}");
}
