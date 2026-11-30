// Zeo 0.39.0 / patch 0225 — the jail-notice datagram.
//
// Included at the end of `mod tests` in `src/protocol.rs`, like
// `protocol_task_tests.rs`, so it shares that module's `use super::*`.

/// The shared contract fixture: Zeo's patch 0225 carries a byte-identical copy
/// and serialises its datagram against it.
const JAIL_NOTICE_FIXTURE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/jail-notice.json"
));

fn jail_notice_value() -> serde_json::Map<String, serde_json::Value> {
    match serde_json::from_str::<serde_json::Value>(JAIL_NOTICE_FIXTURE) {
        Ok(serde_json::Value::Object(map)) => map,
        other => panic!("the fixture must be a JSON object, got {other:?}"),
    }
}

#[test]
fn the_jail_fixture_parses_as_a_jail_notice() {
    let Ok(Datagram::Jail(notice)) = serde_json::from_str::<Datagram>(JAIL_NOTICE_FIXTURE) else {
        panic!("the fixture must land on Datagram::Jail");
    };
    assert_eq!(notice.jail, JailNoticeKind::Blocked);
    assert_eq!(notice.host, "example.com");
    assert_eq!(notice.port, 443);
    assert_eq!(notice.count, 3);
    assert_eq!(notice.reason, "not-in-allowlist");
    assert_eq!(notice.project, "zed-patches");
}

#[test]
fn a_jail_notice_round_trips_to_the_fixture_fields() {
    let Ok(Datagram::Jail(notice)) = serde_json::from_str::<Datagram>(JAIL_NOTICE_FIXTURE) else {
        panic!("parses");
    };
    let wire: serde_json::Value = serde_json::to_value(&notice).expect("serialises");
    assert_eq!(wire, serde_json::Value::Object(jail_notice_value()));
}

#[test]
fn an_unknown_jail_kind_is_not_a_jail_notice() {
    let mut value = jail_notice_value();
    value.insert("jail".into(), "exploded".into());
    assert!(!matches!(
        serde_json::from_value::<Datagram>(serde_json::Value::Object(value)),
        Ok(Datagram::Jail(_))
    ));
}

#[test]
fn a_jail_notice_never_carries_more_than_its_fields() {
    let mut value = jail_notice_value();
    value.insert("url".into(), "https://example.com/token?key=LEAKME".into());
    value.insert("headers".into(), "Authorization: Bearer LEAKME".into());
    let Ok(Datagram::Jail(notice)) =
        serde_json::from_value::<Datagram>(serde_json::Value::Object(value))
    else {
        panic!("extra fields are dropped, not refused");
    };
    let wire = serde_json::to_string(&notice).expect("serialises");
    assert!(!wire.contains("LEAKME"), "wire: {wire}");
}

#[test]
fn a_task_outcome_is_still_a_task_and_an_event_still_an_event() {
    let task = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/task-outcome.json"
    ));
    assert!(matches!(serde_json::from_str::<Datagram>(task), Ok(Datagram::Task(_))));
    let event = r#"{"kind":"Stop","session_id":"s","cwd":"/p","project":"p",
                    "title":null,"agent_type":null,"message":null,"background":[]}"#;
    assert!(matches!(serde_json::from_str::<Datagram>(event), Ok(Datagram::Event(_))));
}
