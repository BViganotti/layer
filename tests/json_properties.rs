//! Property tests for the Studio JSON value model: generated values must
//! round-trip through the writer and parser, and limits/malformed inputs must
//! produce errors rather than panics.

use layer::geom::Rng;
use layer::studio::json::{parse, parse_with, Limits, Value};

fn random_string(rng: &mut Rng) -> String {
    let alphabet = [
        "a", "Z", "0", " ", "\n", "\t", "\"", "\\", "/", "é", "λ", "😀", "\u{1}", "\u{1f}",
    ];
    let n = rng.below(20) as usize;
    let mut s = String::new();
    for _ in 0..n {
        s.push_str(alphabet[rng.below(alphabet.len() as u32) as usize]);
    }
    s
}

fn random_value(rng: &mut Rng, depth: usize) -> Value {
    let kind = rng.below(if depth >= 4 { 4 } else { 6 });
    match kind {
        0 => Value::Null,
        1 => Value::Bool(rng.below(2) == 0),
        2 => Value::Number(rng.range(-1e6, 1e6)),
        3 => Value::String(random_string(rng)),
        4 => {
            let n = rng.below(6) as usize;
            Value::Array((0..n).map(|_| random_value(rng, depth + 1)).collect())
        }
        _ => {
            let n = rng.below(6) as usize;
            let mut obj = Vec::new();
            for i in 0..n {
                let key = format!("k{}_{}", i, rng.below(1000));
                obj.push((key, random_value(rng, depth + 1)));
            }
            Value::Object(obj)
        }
    }
}

#[test]
fn random_values_round_trip() {
    let mut rng = Rng::new(0x1507_0001);
    for i in 0..500 {
        let v = random_value(&mut rng, 0);
        let text = v.to_json();
        let parsed = parse(&text).unwrap_or_else(|e| panic!("case {i}: {e}\n{text}"));
        assert_eq!(parsed, v, "case {i}");
    }
}

#[test]
fn writer_is_deterministic_and_object_order_is_kept() {
    let v = Value::Object(vec![
        ("z".into(), Value::from(1.0)),
        ("a".into(), Value::from(2.0)),
        ("m".into(), Value::from(3.0)),
    ]);
    let a = v.to_json();
    let b = v.to_json();
    assert_eq!(a, b);
    let parsed = parse(&a).unwrap();
    let keys: Vec<&str> = parsed
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    assert_eq!(keys, vec!["z", "a", "m"]);
}

#[test]
fn depth_nodes_and_strings_are_bounded() {
    let deep = format!("{}{}", "[".repeat(64), "]".repeat(64));
    assert!(parse(&deep).is_err());
    let wide = format!("[{}]", vec!["0"; 50].join(","));
    assert!(parse_with(
        &wide,
        Limits {
            max_nodes: 10,
            ..Default::default()
        }
    )
    .is_err());
    let long = format!("\"{}\"", "x".repeat(1000));
    assert!(parse_with(
        &long,
        Limits {
            max_string: 100,
            ..Default::default()
        }
    )
    .is_err());
}

#[test]
fn malformed_json_set_is_rejected() {
    let cases = [
        "",
        "{",
        "[",
        "{\"a\":}",
        "{\"a\":1,}",
        "[1,]",
        "{\"a\" 1}",
        "{\"a\":1} trailing",
        "01",
        "1.",
        "1e",
        "NaN",
        "Infinity",
        "\"unterminated",
        "\"\u{1}\"",
        "{\"a\":1,\"a\":2}",
        "[1 2]",
        "{\"a\": \"\\uD800\"}",
    ];
    for c in cases {
        assert!(parse(c).is_err(), "{c:?} was accepted");
    }
}

#[test]
fn malformed_bytes_never_panic() {
    let mut rng = Rng::new(0x1507_0002);
    for _ in 0..2000 {
        let n = rng.below(256) as usize;
        let mut s = String::with_capacity(n);
        for _ in 0..n {
            let c = rng.below(128) as u8 as char;
            s.push(c);
        }
        let r = std::panic::catch_unwind(|| parse(&s).is_ok());
        assert!(r.is_ok(), "parser panicked on {s:?}");
    }
}

#[test]
fn numbers_survive_round_trip() {
    let nums = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        1.5,
        -1.5,
        1e-300,
        1e300,
        f64::MIN_POSITIVE,
        f64::MAX,
        std::f64::consts::PI,
    ];
    for n in nums {
        let v = Value::from(n);
        let text = v.to_json();
        let parsed = parse(&text).unwrap();
        let back = parsed.as_f64().unwrap();
        assert_eq!(back.to_bits(), n.to_bits(), "{text}");
    }
}
