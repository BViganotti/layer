//! The Studio request JSON parser must also reject malformed bodies cleanly.

#[test]
fn malformed_json_corpus_has_no_panics() {
    let stats = layer_fuzz::run_json(0x1507_2026, 2000);
    eprintln!("{stats:?}");
    assert_eq!(stats.total, 2000);
    assert_eq!(stats.json_cases, 2000);
    assert_eq!(stats.panics, 0);
    assert!(
        stats.error_cases >= 1000,
        "only {} JSON cases rejected",
        stats.error_cases
    );
}
