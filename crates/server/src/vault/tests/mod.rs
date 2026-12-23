use super::*;

#[test]
fn a_secret_round_trips_and_never_appears_in_the_blob() {
    let vault = Vault::from_key(&[7u8; 32]).unwrap();
    let blob = vault.seal_string("271828182845").unwrap();
    assert!(!blob.contains("271828182845"));
    assert_eq!(vault.open_string(&blob).unwrap(), "271828182845");
}

#[test]
fn a_tampered_blob_is_refused() {
    let vault = Vault::from_key(&[7u8; 32]).unwrap();
    let mut blob = vault.seal_string("secret").unwrap();
    let last = blob.len() - 1;
    let flipped = if blob.ends_with('0') { '1' } else { '0' };
    blob.replace_range(last.., &flipped.to_string());
    assert!(vault.open_string(&blob).is_err());
}

#[test]
fn another_key_cannot_open_the_blob() {
    let sealed = Vault::from_key(&[7u8; 32])
        .unwrap()
        .seal_string("secret")
        .unwrap();
    assert!(Vault::from_key(&[9u8; 32])
        .unwrap()
        .open_string(&sealed)
        .is_err());
}
