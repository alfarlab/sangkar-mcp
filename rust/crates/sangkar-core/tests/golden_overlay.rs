//! The amendment mechanism, proved on documents small enough to read at a glance.
//!
//! The claims the parity harness leans on — a new key lands last or before a named sibling, a
//! captured key fails the build instead of being overwritten, a `replace` moves a site only while it
//! holds the declared `from`, a `remove` takes out a recorded key only while the capture carries it,
//! and `added_keys` names what the table has to declare — plus the RFC 6901 spelling and the table
//! reader's refusal to accept a row that would amend nothing.

use sangkar_core::golden_overlay::{Amendment, added_keys, amendments_from, apply};
use serde_json::{Value, json};

fn amendment(pointer: &str, value: Value) -> Amendment {
    Amendment::Append {
        pointer: pointer.to_owned(),
        value,
        before: None,
    }
}

fn amendment_before(pointer: &str, value: Value, before: &str) -> Amendment {
    Amendment::Append {
        pointer: pointer.to_owned(),
        value,
        before: Some(before.to_owned()),
    }
}

fn replacement(pointer: &str, from: Value, to: Value) -> Amendment {
    Amendment::Replace {
        pointer: pointer.to_owned(),
        from,
        to,
    }
}

fn removal(pointer: &str) -> Amendment {
    Amendment::Remove {
        pointer: pointer.to_owned(),
    }
}

/// The pointer and value of a row the table must read as an `append`.
fn appended(row: &Amendment) -> (&str, &Value) {
    match row {
        Amendment::Append { pointer, value, .. } => (pointer.as_str(), value),
        Amendment::Replace { pointer, .. } => panic!("{pointer} declares a replace"),
        Amendment::Remove { pointer } => panic!("{pointer} declares a remove"),
    }
}

#[test]
fn apply_appends_an_absent_key_last_in_its_object() {
    let mut expected = json!({"payload": {"graph": {"nodes": 3}, "coverage": {"failed": 0}}});
    apply(
        &mut expected,
        &[amendment("/payload/health", json!({"cached": false}))],
    )
    .expect("the capture does not reach health yet");

    let keys: Vec<&str> = expected["payload"]
        .as_object()
        .expect("payload is an object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        ["graph", "coverage", "health"],
        "the amendment lands last"
    );
    // The byte assertion compares key positions, not only values, so the rendered document is the
    // claim: the appended key is written where the capture's own last key was written after.
    assert_eq!(
        serde_json::to_string(&expected).expect("the document is serialisable"),
        r#"{"payload":{"graph":{"nodes":3},"coverage":{"failed":0},"health":{"cached":false}}}"#
    );
}

#[test]
fn apply_inserts_an_appended_key_before_a_named_sibling() {
    let mut expected =
        json!({"status": "ok", "summary": "s", "read_status": {}, "coverage": {}, "totals": {}});
    apply(
        &mut expected,
        &[amendment_before("/meta", json!({"stale": false}), "totals")],
    )
    .expect("totals is a sibling the capture carries");

    assert_eq!(
        serde_json::to_string(&expected).expect("the document is serialisable"),
        r#"{"status":"ok","summary":"s","read_status":{},"coverage":{},"meta":{"stale":false},"totals":{}}"#
    );
    assert_eq!(
        expected
            .as_object()
            .expect("an object")
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        [
            "status",
            "summary",
            "read_status",
            "coverage",
            "meta",
            "totals"
        ]
    );
}

#[test]
fn apply_errors_naming_the_pointer_when_before_names_an_absent_sibling() {
    let capture = json!({"status": "ok", "totals": {}});
    let mut expected = capture.clone();
    let error = apply(
        &mut expected,
        &[amendment_before(
            "/meta",
            json!({"stale": false}),
            "missing",
        )],
    )
    .expect_err("the capture carries no missing sibling");

    assert!(error.contains("/meta"), "{error}");
    assert!(error.contains("missing"), "{error}");
    assert_eq!(expected, capture, "a refused amendment writes nothing");
}

#[test]
fn amendments_from_reads_the_optional_before_sibling() {
    let table = r#"{
        "polyglot/impact.json": [
            {"pointer": "/meta", "value": {"stale": false}, "before": "totals"}
        ]
    }"#;
    let read = amendments_from(table).expect("a well-formed append with before");
    assert!(matches!(
        read[0].1[0],
        Amendment::Append { ref before, .. } if before.as_deref() == Some("totals")
    ));
}

#[test]
fn apply_errors_naming_the_pointer_when_the_capture_already_carries_the_key() {
    let capture = json!({"payload": {"health": {"cached": false}}});
    let mut expected = capture.clone();
    let error = apply(
        &mut expected,
        &[amendment("/payload/health", json!({"cached": true}))],
    )
    .expect_err("the capture already carries health");

    assert!(error.contains("/payload/health"), "{error}");
    assert!(error.contains("the overlay would hide drift"), "{error}");
    assert_eq!(expected, capture, "a refused amendment writes nothing");
}

#[test]
fn apply_creates_a_missing_parent_and_leaves_siblings_alone() {
    let mut expected = json!({"payload": {}, "exit_code": 0});
    apply(
        &mut expected,
        &[amendment("/payload/health/warnings", json!(["unresolved"]))],
    )
    .expect("payload is an object, so health can be created under it");

    assert_eq!(
        expected,
        json!({"payload": {"health": {"warnings": ["unresolved"]}}, "exit_code": 0})
    );
}

#[test]
fn apply_rejects_a_pointer_that_would_descend_through_a_scalar() {
    let capture = json!({"payload": {"count": 3}});
    let mut expected = capture.clone();
    let error = apply(
        &mut expected,
        &[amendment("/payload/count/value", json!(1))],
    )
    .expect_err("count is a number, not an object holding value");

    assert!(error.contains("/payload/count/value"), "{error}");
    assert!(error.contains("count"), "{error}");
    assert_eq!(expected, capture);
}

#[test]
fn apply_rejects_the_whole_document_as_a_pointer() {
    let mut expected = json!({"payload": {}});
    let error = apply(&mut expected, &[amendment("", json!(1))])
        .expect_err("the empty pointer names the document, which has no key");

    assert!(error.contains("whole document"), "{error}");
    assert_eq!(expected, json!({"payload": {}}));
}

#[test]
fn apply_rejects_a_pointer_that_is_not_rfc_6901() {
    let mut expected = json!({"payload": {}});
    for (pointer, fragment) in [
        ("payload/health", "must be empty or start with /"),
        ("/payload/a~2b", "RFC 6901 defines ~0 and ~1 only"),
        ("/payload/a~", "RFC 6901 defines ~0 and ~1 only"),
    ] {
        let error = apply(&mut expected, &[amendment(pointer, json!(1))]).expect_err(pointer);
        assert!(error.contains(fragment), "{pointer} → {error}");
    }
    assert_eq!(expected, json!({"payload": {}}), "no amendment landed");
}

#[test]
fn apply_unescapes_the_two_rfc_6901_escapes() {
    let mut expected = json!({"payload": {}});
    apply(
        &mut expected,
        &[
            amendment("/payload/a~1b", json!(1)),
            amendment("/payload/a~0b", json!(2)),
        ],
    )
    .expect("both escapes are legal");

    let keys: Vec<&str> = expected["payload"]
        .as_object()
        .expect("payload is an object")
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(keys, ["a/b", "a~b"]);
}

#[test]
fn apply_replaces_a_recorded_value_where_the_capture_holds_from() {
    let mut expected = json!({"payload": {"risk": {"score": 0.29, "band": "low"}}});
    apply(
        &mut expected,
        &[replacement("/payload/risk/score", json!(0.29), json!(0.36))],
    )
    .expect("the capture holds the declared from");

    // The rendered document is the claim: the site keeps its position and only its value moves.
    assert_eq!(
        serde_json::to_string(&expected).expect("the document is serialisable"),
        r#"{"payload":{"risk":{"score":0.36,"band":"low"}}}"#
    );
}

#[test]
fn apply_errors_naming_the_pointer_when_the_capture_does_not_hold_from() {
    // The capture has already moved past the amendment; moving it again would hide that.
    let capture = json!({"payload": {"risk": {"score": 0.36}}});
    let mut expected = capture.clone();
    let error = apply(
        &mut expected,
        &[replacement("/payload/risk/score", json!(0.29), json!(0.4))],
    )
    .expect_err("the capture holds 0.36, not the declared from");

    assert!(error.contains("/payload/risk/score"), "{error}");
    assert!(error.contains("0.29"), "{error}");
    assert!(error.contains("0.36"), "{error}");
    assert!(error.contains("drifted past"), "{error}");
    assert_eq!(expected, capture, "a refused amendment writes nothing");
}

#[test]
fn apply_errors_naming_the_pointer_when_a_replace_names_an_absent_site() {
    let capture = json!({"payload": {"risk": {"score": 0.29}}});
    let mut expected = capture.clone();
    let error = apply(
        &mut expected,
        &[replacement(
            "/payload/risk/band",
            json!("low"),
            json!("medium"),
        )],
    )
    .expect_err("band is absent, and a replace never creates a site");

    assert!(error.contains("/payload/risk/band"), "{error}");
    assert!(error.contains("nothing"), "{error}");
    assert!(error.contains("low"), "{error}");
    assert_eq!(expected, capture, "a refused amendment writes nothing");
}

#[test]
fn apply_applies_both_kinds_in_the_order_the_table_declares() {
    let mut expected = json!({"payload": {"risk": {"score": 0.29, "band": "low"}}});
    apply(
        &mut expected,
        &[
            amendment("/payload/risk/drivers", json!(["a cycle"])),
            replacement("/payload/risk/score", json!(0.29), json!(0.36)),
            replacement("/payload/risk/band", json!("low"), json!("medium")),
        ],
    )
    .expect("both kinds apply to the same object");

    assert_eq!(
        serde_json::to_string(&expected).expect("the document is serialisable"),
        r#"{"payload":{"risk":{"score":0.36,"band":"medium","drivers":["a cycle"]}}}"#
    );
}

#[test]
fn apply_removes_a_recorded_key_and_keeps_the_remaining_order() {
    let mut expected =
        json!({"payload": {"flows": [], "not_indexed": [], "health": {"cycles": 0}}});
    apply(&mut expected, &[removal("/payload/not_indexed")])
        .expect("the capture carries the declared key");

    assert_eq!(
        serde_json::to_string(&expected).expect("the document is serialisable"),
        r#"{"payload":{"flows":[],"health":{"cycles":0}}}"#
    );
}

#[test]
fn apply_errors_naming_the_pointer_when_a_remove_names_an_absent_key() {
    let capture = json!({"payload": {"health": {"cycles": 0}}});
    let mut expected = capture.clone();
    let error = apply(&mut expected, &[removal("/payload/not_indexed")])
        .expect_err("not_indexed is absent, and a remove never invents a site");

    assert!(error.contains("/payload/not_indexed"), "{error}");
    assert!(error.contains("nothing"), "{error}");
    assert_eq!(expected, capture, "a refused amendment writes nothing");
}

#[test]
fn apply_rejects_the_whole_document_as_a_remove_pointer() {
    let mut expected = json!({"payload": {}});
    let error = apply(&mut expected, &[removal("")])
        .expect_err("the empty pointer names the document, which has no key to take out");

    assert!(error.contains("whole document"), "{error}");
    assert_eq!(expected, json!({"payload": {}}));
}

#[test]
fn apply_applies_all_three_kinds_in_the_order_the_table_declares() {
    let mut expected = json!({"payload": {"risk": {"score": 0.29}, "not_indexed": []}});
    apply(
        &mut expected,
        &[
            removal("/payload/not_indexed"),
            replacement("/payload/risk/score", json!(0.29), json!(0.36)),
            amendment("/payload/risk/band", json!("low")),
        ],
    )
    .expect("all three kinds apply to the same document");

    assert_eq!(
        serde_json::to_string(&expected).expect("the document is serialisable"),
        r#"{"payload":{"risk":{"score":0.36,"band":"low"}}}"#
    );
}

#[test]
fn apply_rejects_the_whole_document_as_a_replace_pointer() {
    let mut expected = json!({"payload": {}});
    let error = apply(&mut expected, &[replacement("", json!(1), json!(2))])
        .expect_err("the empty pointer names the document, which a replace cannot move");

    assert!(error.contains("whole document"), "{error}");
    assert_eq!(expected, json!({"payload": {}}));
}

#[test]
fn added_keys_reports_a_dotted_path_for_a_key_the_expected_document_lacks() {
    let expected = json!({"payload": {"graph": {}}});
    let actual = json!({"payload": {"graph": {}, "health": {"cached": false}}});

    assert_eq!(added_keys(&expected, &actual), ["payload.health"]);
}

#[test]
fn added_keys_stops_at_a_new_subtree_instead_of_listing_its_children() {
    let expected = json!({"payload": {"graph": {}}});
    let actual = json!({"payload": {
        "graph": {"nodes": 1, "edges": 2},
        "health": {"cached": false, "warnings": []}
    }});

    // `graph` exists on both sides, so its two new keys are named; `health` exists on neither side
    // of the golden, so the subtree is one path and not one per key inside it.
    assert_eq!(
        added_keys(&expected, &actual),
        [
            "payload.graph.nodes",
            "payload.graph.edges",
            "payload.health"
        ]
    );
}

#[test]
fn added_keys_names_nothing_when_every_key_is_expected() {
    let expected = json!({"payload": {"health": {"cached": false}}, "exit_code": 0});
    let actual = json!({"payload": {"health": {"cached": true}}, "exit_code": 1});

    // Values disagree; keys do not. A moved value is the byte comparison's business, and reporting
    // it here would send a reader looking for an amendment to declare that does not exist.
    assert!(added_keys(&expected, &actual).is_empty());
}

#[test]
fn an_applied_amendment_settles_added_keys() {
    let mut expected = json!({"payload": {"graph": {}}});
    apply(
        &mut expected,
        &[amendment("/payload/health", json!({"cached": false}))],
    )
    .expect("health is absent");
    let actual = json!({"payload": {"graph": {}, "health": {"cached": false}}});

    assert!(added_keys(&expected, &actual).is_empty());
}

#[test]
fn amendments_from_reads_one_row_list_per_file_in_the_order_the_table_declares() {
    let table = r#"{
        "polyglot/status.json": [
            {"pointer": "/payload/health", "value": {"cached": false}},
            {"pointer": "/payload/schemaVersion", "value": 12}
        ],
        "broken/summary.json": [{"pointer": "/payload/tests", "value": []}]
    }"#;
    let read = amendments_from(table).expect("a well-formed table");

    let files: Vec<&str> = read.iter().map(|(file, _)| file.as_str()).collect();
    assert_eq!(files, ["polyglot/status.json", "broken/summary.json"]);
    assert_eq!(read[0].1.len(), 2);
    assert_eq!(appended(&read[0].1[1]).0, "/payload/schemaVersion");
    assert_eq!(*appended(&read[0].1[1]).1, json!(12));
    assert_eq!(*appended(&read[1].1[0]).1, json!([]));
}

#[test]
fn amendments_from_reads_both_kinds_from_one_array() {
    let table = r#"{
        "polyglot/impact.json": [
            {"pointer": "/payload/risk/score", "from": 0.29, "to": 0.36},
            {"pointer": "/payload/risk/drivers", "value": ["a cycle"]}
        ]
    }"#;
    let read = amendments_from(table).expect("a well-formed mixed table");

    assert_eq!(read.len(), 1);
    assert!(matches!(
        read[0].1[0],
        Amendment::Replace { ref pointer, .. } if pointer == "/payload/risk/score"
    ));
    assert!(matches!(
        read[0].1[1],
        Amendment::Append { ref pointer, .. } if pointer == "/payload/risk/drivers"
    ));

    // The table's `0.29` is the number the capture holds, and the guard is `Value` equality: a
    // literal in the table and a number parsed out of a capture compare equal.
    let mut captured: Value = serde_json::from_str(r#"{"payload":{"risk":{"score":0.29}}}"#)
        .expect("the capture is JSON");
    apply(&mut captured, &read[0].1[..1]).expect("the capture holds the declared from");
    assert_eq!(captured["payload"]["risk"]["score"], json!(0.36));
}

#[test]
fn amendments_from_reads_the_remove_row_from_one_array() {
    let table = r#"{
        "polyglot/summary.page.json": [
            {"pointer": "/payload/not_indexed"},
            {"pointer": "/next"}
        ]
    }"#;
    let read = amendments_from(table).expect("a well-formed table with removals");

    assert!(matches!(
        read[0].1[0],
        Amendment::Remove { ref pointer } if pointer == "/payload/not_indexed"
    ));
    assert!(matches!(
        read[0].1[1],
        Amendment::Remove { ref pointer } if pointer == "/next"
    ));

    let mut captured: Value = serde_json::from_str(r#"{"payload":{"not_indexed":[]},"next":"x"}"#)
        .expect("the capture is JSON");
    apply(&mut captured, &read[0].1).expect("the capture carries both keys");
    assert_eq!(captured, json!({"payload": {}}));
}

#[test]
fn amendments_from_names_the_file_and_the_entry_it_cannot_read() {
    for (table, fragments) in [
        (
            r#"{"polyglot/status.json": [{"pointer": "payload/health", "value": 1}]}"#,
            ("polyglot/status.json", "entry 0"),
        ),
        (
            r#"{"polyglot/status.json": [{"value": 1}]}"#,
            ("polyglot/status.json", "entry 0"),
        ),
        (
            r#"{"polyglot/status.json": [{"pointer": "/payload/risk", "from": 1}]}"#,
            ("polyglot/status.json", "to"),
        ),
    ] {
        let error = amendments_from(table).expect_err("the row is not an amendment");
        for fragment in [fragments.0, fragments.1] {
            assert!(error.contains(fragment), "{table} → {error}");
        }
    }
}

#[test]
fn amendments_from_rejects_a_table_that_would_amend_nothing() {
    for (table, fragment) in [
        ("[]", "must be one object"),
        (r#"{"polyglot": []}"#, "golden file name"),
        (r#"{"polyglot/status": []}"#, "golden file name"),
        (r#"{"polyglot/status.json": {}}"#, "array of amendments"),
    ] {
        let error = amendments_from(table).expect_err(table);
        assert!(error.contains(fragment), "{table} → {error}");
    }
}
