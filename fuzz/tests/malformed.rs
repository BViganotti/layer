//! The project acceptance requirement: at least 1,000 malformed mesh and
//! G-code inputs must fail cleanly without panicking.

#[test]
fn one_thousand_malformed_inputs_fail_cleanly() {
    let stats = layer_fuzz::run(0x5eed_1000, 2000);
    eprintln!("{stats:?}");
    assert_eq!(stats.total, 2000);
    assert_eq!(stats.panics, 0, "a malformed input panicked");
    assert!(stats.error_cases + stats.accepted_cases == stats.total);
    assert!(
        stats.error_cases >= 1000,
        "only {} malformed cases were rejected cleanly",
        stats.error_cases
    );
    assert!(stats.mesh_cases >= 1000);
    assert!(stats.gcode_cases >= 600);
}

#[test]
fn repeated_corpus_is_stable() {
    let a = layer_fuzz::run(42, 2000);
    let b = layer_fuzz::run(42, 2000);
    assert_eq!(a, b);
    assert_eq!(a.panics, 0);
}
