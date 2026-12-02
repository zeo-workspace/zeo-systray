// kyomei's account notice -- an account it holds needs a login.
//
// Included at the end of `mod tests` in `src/protocol.rs`, like
// `protocol_jail_tests.rs`, so it shares that module's `use super::*`.

/// The shared contract fixture: kyomei's `internal/platform` test compares the
/// datagram it sends against a byte-identical copy.
const ACCOUNT_NOTICE_FIXTURE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/account-needs-login.json"
));

#[test]
fn the_account_fixture_parses_as_an_account_notice() {
    let Ok(Datagram::Account(notice)) = serde_json::from_str::<Datagram>(ACCOUNT_NOTICE_FIXTURE)
    else {
        panic!("the fixture must land on Datagram::Account");
    };
    let account = notice.account_needs_login;
    assert_eq!(account.number, 2);
    assert_eq!(account.alias.as_deref(), Some("work"));
    assert_eq!(account.reason(), LoginReason::Refused);
}

#[test]
fn a_missing_alias_and_reason_still_parse() {
    let raw = r#"{"account_needs_login":{"number":5}}"#;
    let Ok(Datagram::Account(notice)) = serde_json::from_str::<Datagram>(raw) else {
        panic!("an account notice without alias or reason must parse");
    };
    assert_eq!(notice.account_needs_login.alias, None);
    assert_eq!(notice.account_needs_login.reason(), LoginReason::Refused);
}

#[test]
fn a_renewal_failing_reason_is_told_apart_and_an_unknown_one_reads_as_refused() {
    let reason = |word: &str| {
        let raw = format!(r#"{{"account_needs_login":{{"number":1,"reason":"{word}"}}}}"#);
        let Ok(Datagram::Account(notice)) = serde_json::from_str::<Datagram>(&raw) else {
            panic!("parses");
        };
        notice.account_needs_login.reason()
    };
    assert_eq!(reason("renewal_failing"), LoginReason::RenewalFailing);
    assert_eq!(reason("refused"), LoginReason::Refused);
    assert_eq!(reason("invented_next_year"), LoginReason::Refused);
}

#[test]
fn an_account_notice_never_carries_more_than_its_fields() {
    let raw = r#"{"account_needs_login":{"number":1,"alias":"w","reason":"refused",
                  "email":"op@example.invalid","refreshToken":"sk-ant-ort01-LEAKME"}}"#;
    let Ok(Datagram::Account(notice)) = serde_json::from_str::<Datagram>(raw) else {
        panic!("extra fields are dropped, not refused");
    };
    let wire = serde_json::to_string(&notice).expect("serialises");
    assert!(!wire.contains("LEAKME") && !wire.contains('@'), "wire: {wire}");
}

#[test]
fn the_other_datagrams_are_not_claimed_by_the_account_variant() {
    let jail = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/jail-notice.json"
    ));
    assert!(matches!(serde_json::from_str::<Datagram>(jail), Ok(Datagram::Jail(_))));
    let event = r#"{"kind":"Stop","session_id":"s","cwd":"/p","project":"p",
                    "title":null,"agent_type":null,"message":null,"background":[]}"#;
    assert!(matches!(serde_json::from_str::<Datagram>(event), Ok(Datagram::Event(_))));
}
