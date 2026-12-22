use super::*;

#[test]
fn a_password_verifies_only_against_its_own_hash() {
    let stored = hash_password("correct horse");
    assert!(verify_password("correct horse", &stored));
    assert!(!verify_password("wrong horse", &stored));
    assert!(!verify_password("correct horse", "garbage"));
    assert!(!verify_password(
        "correct horse",
        "pbkdf2-sha256$600000$00$00"
    ));
}

#[test]
fn the_dummy_hash_is_well_formed_and_matches_nothing() {
    assert!(!verify_password("", &DUMMY_HASH));
    assert!(!verify_password("anything at all", &DUMMY_HASH));
    assert!(DUMMY_HASH.starts_with("$argon2id$"));
}

#[test]
fn a_profile_is_validated_and_the_email_normalised() {
    let person = profile(" Ada ", " Ada@Example.COM ", "long enough").unwrap();
    assert_eq!(
        (person.name.as_str(), person.email.as_str()),
        ("Ada", "ada@example.com")
    );
    assert!(profile("", "a@b.c", "long enough").is_err());
    assert!(profile("Ada", "nope", "long enough").is_err());
    assert!(profile("Ada", "a@b.c", "short").is_err());
    assert!(profile("Ada", "a@b.c", &"x".repeat(MAX_PASSWORD_LENGTH + 1)).is_err());
    assert!(profile(&"n".repeat(MAX_NAME_LENGTH + 1), "a@b.c", "long enough").is_err());
    assert!(profile(
        "Ada",
        &format!("{}@b.c", "e".repeat(MAX_EMAIL_LENGTH)),
        "long enough"
    )
    .is_err());
}
