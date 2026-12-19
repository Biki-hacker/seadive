#![allow(clippy::expect_used, clippy::unwrap_used)]

use seadive_windows::credentials::{delete_secret, read_secret, store_secret};

#[test]
fn credential_manager_round_trips_and_deletes_secret() {
    let target = "Seadive/Test/M3CredentialRoundTrip";
    let _ = delete_secret(target);

    assert_eq!(read_secret(target).expect("missing returns None"), None);

    store_secret(target, "seadive-test", "test-secret-value-123")
        .expect("store credential succeeds");
    assert_eq!(
        read_secret(target).expect("read credential succeeds"),
        Some("test-secret-value-123".to_string())
    );

    delete_secret(target).expect("delete credential succeeds");
    assert_eq!(read_secret(target).expect("deleted returns None"), None);
}
