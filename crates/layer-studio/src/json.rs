//! Minimal, bounded JSON reader and writer (std only).
//!
//! The parser enforces a maximum nesting depth, node count, string length and
//! rejects duplicate object keys, non-finite numbers and trailing data. The
//! writer emits compact, deterministic JSON with escaped control characters.

/// A JSON value. Objects preserve insertion order.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

/// Parser limits.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_depth: usize,
    pub max_nodes: usize,
    pub max_string: usize,
    pub max_input: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_depth: 32,
            max_nodes: 200_000,
            max_string: 1 << 20,
            max_input: 8 * 1024 * 1024,
        }
    }
}

/// JSON parse failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonError {
    TooLarge(&'static str),
    Depth(usize),
    DuplicateKey(String),
    UnexpectedEnd,
    Unexpected(u8, usize),
    InvalidNumber(usize),
    InvalidEscape(usize),
    InvalidUnicode(usize),
    Trailing(usize),
}

impl std::fmt::Display for JsonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JsonError::TooLarge(w) => write!(f, "JSON exceeds limit: {w}"),
            JsonError::Depth(n) => write!(f, "JSON nesting exceeds {n}"),
            JsonError::DuplicateKey(k) => write!(f, "duplicate object key '{k}'"),
            JsonError::UnexpectedEnd => write!(f, "unexpected end of JSON"),
            JsonError::Unexpected(b, p) => {
                write!(f, "unexpected byte 0x{b:02x} at offset {p}")
            }
            JsonError::InvalidNumber(p) => write!(f, "invalid number at offset {p}"),
            JsonError::InvalidEscape(p) => write!(f, "invalid escape at offset {p}"),
            JsonError::InvalidUnicode(p) => write!(f, "invalid unicode escape at offset {p}"),
            JsonError::Trailing(p) => write!(f, "trailing data at offset {p}"),
        }
    }
}

impl std::error::Error for JsonError {}

impl Value {
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Object(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Number(v) if v.is_finite() => Some(*v),
            _ => None,
        }
    }

    pub fn as_usize(&self) -> Option<usize> {
        match self {
            Value::Number(v) if v.is_finite() && *v >= 0.0 && *v <= usize::MAX as f64 => {
                Some(*v as usize)
            }
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[(String, Value)]> {
        match self {
            Value::Object(o) => Some(o),
            _ => None,
        }
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// Build an object from static keys and values.
    pub fn object<const N: usize>(pairs: [(&str, Value); N]) -> Value {
        Value::Object(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }

    /// Convenience number that is always finite (returns null otherwise).
    pub fn number(v: f64) -> Value {
        if v.is_finite() {
            Value::Number(v)
        } else {
            Value::Null
        }
    }

    /// Serialize compactly.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        write_value(self, &mut out);
        out
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Value {
        Value::String(s.to_string())
    }
}

impl From<String> for Value {
    fn from(s: String) -> Value {
        Value::String(s)
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Value {
        Value::Bool(b)
    }
}

impl From<f64> for Value {
    fn from(v: f64) -> Value {
        Value::number(v)
    }
}

impl From<usize> for Value {
    fn from(v: usize) -> Value {
        Value::number(v as f64)
    }
}

impl From<u32> for Value {
    fn from(v: u32) -> Value {
        Value::number(v as f64)
    }
}

impl From<u64> for Value {
    fn from(v: u64) -> Value {
        Value::number(v as f64)
    }
}

impl From<u8> for Value {
    fn from(v: u8) -> Value {
        Value::number(v as f64)
    }
}

impl From<Vec<Value>> for Value {
    fn from(v: Vec<Value>) -> Value {
        Value::Array(v)
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Value {
        match v {
            Some(x) => x.into(),
            None => Value::Null,
        }
    }
}

fn write_value(v: &Value, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            if n.is_finite() {
                if *n == n.trunc() && n.abs() < 1e15 {
                    out.push_str(&format!("{n:.0}"));
                } else {
                    out.push_str(&format!("{n}"));
                }
            } else {
                out.push_str("null");
            }
        }
        Value::String(s) => write_string(s, out),
        Value::Array(a) => {
            out.push('[');
            for (i, v) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(v, out);
            }
            out.push(']');
        }
        Value::Object(o) => {
            out.push('{');
            for (i, (k, v)) in o.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(k, out);
                out.push(':');
                write_value(v, out);
            }
            out.push('}');
        }
    }
}

fn write_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Parse JSON with default limits.
pub fn parse(input: &str) -> Result<Value, JsonError> {
    parse_with(input, Limits::default())
}

/// Parse JSON with explicit limits.
pub fn parse_with(input: &str, limits: Limits) -> Result<Value, JsonError> {
    if input.len() > limits.max_input {
        return Err(JsonError::TooLarge("input bytes"));
    }
    let mut p = Parser {
        bytes: input.as_bytes(),
        pos: 0,
        limits,
        nodes: 0,
    };
    p.skip_ws();
    let v = p.value(0)?;
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err(JsonError::Trailing(p.pos));
    }
    Ok(v)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    limits: Limits,
    nodes: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn count_node(&mut self) -> Result<(), JsonError> {
        self.nodes += 1;
        if self.nodes > self.limits.max_nodes {
            return Err(JsonError::TooLarge("node count"));
        }
        Ok(())
    }

    fn value(&mut self, depth: usize) -> Result<Value, JsonError> {
        if depth > self.limits.max_depth {
            return Err(JsonError::Depth(self.limits.max_depth));
        }
        self.count_node()?;
        self.skip_ws();
        match self.peek() {
            None => Err(JsonError::UnexpectedEnd),
            Some(b'n') => {
                self.literal(b"null")?;
                Ok(Value::Null)
            }
            Some(b't') => {
                self.literal(b"true")?;
                Ok(Value::Bool(true))
            }
            Some(b'f') => {
                self.literal(b"false")?;
                Ok(Value::Bool(false))
            }
            Some(b'"') => Ok(Value::String(self.string()?)),
            Some(b'[') => self.array(depth),
            Some(b'{') => self.object(depth),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(b) => Err(JsonError::Unexpected(b, self.pos)),
        }
    }

    fn literal(&mut self, lit: &[u8]) -> Result<(), JsonError> {
        if self.bytes.len() - self.pos < lit.len() {
            return Err(JsonError::UnexpectedEnd);
        }
        for &b in lit {
            if self.bump() != Some(b) {
                return Err(JsonError::Unexpected(b, self.pos.saturating_sub(1)));
            }
        }
        Ok(())
    }

    fn string(&mut self) -> Result<String, JsonError> {
        if self.bump() != Some(b'"') {
            return Err(JsonError::Unexpected(b'"', self.pos));
        }
        let mut out = String::new();
        loop {
            let Some(b) = self.bump() else {
                return Err(JsonError::UnexpectedEnd);
            };
            match b {
                b'"' => break,
                b'\\' => {
                    let esc_pos = self.pos;
                    let Some(e) = self.bump() else {
                        return Err(JsonError::UnexpectedEnd);
                    };
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let cp = self.hex4()?;
                            let ch = if (0xD800..0xDC00).contains(&cp) {
                                // High surrogate: require a low surrogate.
                                if self.bump() != Some(b'\\') || self.bump() != Some(b'u') {
                                    return Err(JsonError::InvalidUnicode(esc_pos));
                                }
                                let low = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&low) {
                                    return Err(JsonError::InvalidUnicode(esc_pos));
                                }
                                let c = 0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00);
                                char::from_u32(c).ok_or(JsonError::InvalidUnicode(esc_pos))?
                            } else if (0xDC00..0xE000).contains(&cp) {
                                return Err(JsonError::InvalidUnicode(esc_pos));
                            } else {
                                char::from_u32(cp).ok_or(JsonError::InvalidUnicode(esc_pos))?
                            };
                            out.push(ch);
                        }
                        _ => return Err(JsonError::InvalidEscape(esc_pos)),
                    }
                }
                0x00..=0x1f => return Err(JsonError::Unexpected(b, self.pos - 1)),
                _ => {
                    // Copy the UTF-8 sequence. The input came from &str, so it
                    // is valid UTF-8; collect continuation bytes.
                    let start = self.pos - 1;
                    let len = utf8_len(b);
                    if start + len > self.bytes.len() {
                        return Err(JsonError::UnexpectedEnd);
                    }
                    let s = std::str::from_utf8(&self.bytes[start..start + len])
                        .map_err(|_| JsonError::Unexpected(b, start))?;
                    out.push_str(s);
                    self.pos = start + len;
                }
            }
            if out.len() > self.limits.max_string {
                return Err(JsonError::TooLarge("string"));
            }
        }
        Ok(out)
    }

    fn hex4(&mut self) -> Result<u32, JsonError> {
        let start = self.pos;
        let mut v = 0u32;
        for _ in 0..4 {
            let Some(b) = self.bump() else {
                return Err(JsonError::UnexpectedEnd);
            };
            let d = match b {
                b'0'..=b'9' => b - b'0',
                b'a'..=b'f' => b - b'a' + 10,
                b'A'..=b'F' => b - b'A' + 10,
                _ => return Err(JsonError::InvalidUnicode(start)),
            };
            v = v * 16 + d as u32;
        }
        Ok(v)
    }

    fn number(&mut self) -> Result<Value, JsonError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
            }
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(JsonError::InvalidNumber(start)),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(JsonError::InvalidNumber(start));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(JsonError::InvalidNumber(start));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| JsonError::InvalidNumber(start))?;
        let v: f64 = s.parse().map_err(|_| JsonError::InvalidNumber(start))?;
        if !v.is_finite() {
            return Err(JsonError::InvalidNumber(start));
        }
        Ok(Value::Number(v))
    }

    fn array(&mut self, depth: usize) -> Result<Value, JsonError> {
        self.pos += 1; // [
        let mut out = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Value::Array(out));
        }
        loop {
            out.push(self.value(depth + 1)?);
            self.skip_ws();
            match self.bump() {
                Some(b',') => continue,
                Some(b']') => break,
                Some(b) => return Err(JsonError::Unexpected(b, self.pos - 1)),
                None => return Err(JsonError::UnexpectedEnd),
            }
        }
        Ok(Value::Array(out))
    }

    fn object(&mut self, depth: usize) -> Result<Value, JsonError> {
        self.pos += 1; // {
        let mut out: Vec<(String, Value)> = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Value::Object(out));
        }
        loop {
            self.skip_ws();
            let key = self.string()?;
            if out.iter().any(|(k, _)| *k == key) {
                return Err(JsonError::DuplicateKey(key));
            }
            self.skip_ws();
            if self.bump() != Some(b':') {
                return Err(JsonError::Unexpected(b':', self.pos));
            }
            let value = self.value(depth + 1)?;
            out.push((key, value));
            self.skip_ws();
            match self.bump() {
                Some(b',') => continue,
                Some(b'}') => break,
                Some(b) => return Err(JsonError::Unexpected(b, self.pos - 1)),
                None => return Err(JsonError::UnexpectedEnd),
            }
        }
        Ok(Value::Object(out))
    }
}

fn utf8_len(b: u8) -> usize {
    if b < 0x80 {
        1
    } else if b >> 5 == 0b110 {
        2
    } else if b >> 4 == 0b1110 {
        3
    } else {
        4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_scalars_and_containers() {
        assert_eq!(parse("null").unwrap(), Value::Null);
        assert_eq!(parse(" true ").unwrap(), Value::Bool(true));
        assert_eq!(parse("false").unwrap(), Value::Bool(false));
        assert_eq!(parse("42").unwrap(), Value::Number(42.0));
        assert_eq!(parse("-1.5e2").unwrap(), Value::Number(-150.0));
        assert_eq!(parse("\"hi\"").unwrap(), Value::String("hi".into()));
        assert_eq!(
            parse("[1,2,3]").unwrap(),
            Value::Array(vec![
                Value::Number(1.0),
                Value::Number(2.0),
                Value::Number(3.0)
            ])
        );
        let obj = parse("{\"a\":1,\"b\":[true,null]}").unwrap();
        assert_eq!(obj.get("a").and_then(|v| v.as_f64()), Some(1.0));
        assert_eq!(
            obj.get("b").and_then(|v| v.as_array()).map(|a| a.len()),
            Some(2)
        );
    }

    #[test]
    fn string_escapes() {
        assert_eq!(
            parse(r#""a\nb\t\"c\\d\/e""#).unwrap(),
            Value::String("a\nb\t\"c\\d/e".into())
        );
        assert_eq!(
            parse(r#""\u0041\u00e9""#).unwrap(),
            Value::String("Aé".into())
        );
        assert_eq!(
            parse(r#""\ud83d\ude00""#).unwrap(),
            Value::String("😀".into())
        );
        assert_eq!(parse("\"héllo\"").unwrap(), Value::String("héllo".into()));
    }

    #[test]
    fn rejects_malformed() {
        for s in [
            "",
            "{",
            "[1,]",
            "{\"a\":1,}",
            "{\"a\" 1}",
            "{\"a\":1} extra",
            "01",
            "1.",
            "1e",
            "nan",
            "\"\\x\"",
            "\"\\ud800\"",
            "\"\\udc00\"",
            "{\"a\":1,\"a\":2}",
            "[1 2]",
        ] {
            assert!(parse(s).is_err(), "{s:?}");
        }
    }

    #[test]
    fn limits_are_enforced() {
        let deep = format!("{}{}", "[".repeat(40), "]".repeat(40));
        assert!(matches!(parse(&deep), Err(JsonError::Depth(32))));
        let big = format!("\"{}\"", "a".repeat(100));
        assert!(matches!(
            parse_with(
                &big,
                Limits {
                    max_string: 10,
                    ..Default::default()
                }
            ),
            Err(JsonError::TooLarge("string"))
        ));
        assert!(matches!(
            parse_with(
                "[1,2,3]",
                Limits {
                    max_nodes: 2,
                    ..Default::default()
                }
            ),
            Err(JsonError::TooLarge("node count"))
        ));
    }

    #[test]
    fn writer_roundtrip() {
        let v = Value::object([
            ("name", Value::from("layer")),
            ("count", Value::from(3usize)),
            ("ok", Value::from(true)),
            (
                "nested",
                Value::Array(vec![
                    Value::Null,
                    Value::from(-2.5),
                    Value::from("line\nbreak"),
                ]),
            ),
        ]);
        let text = v.to_json();
        assert_eq!(parse(&text).unwrap(), v);
        assert!(text.contains("\\n"));
        assert!(!text.contains("NaN"));
    }

    #[test]
    fn number_formatting_is_valid() {
        let v = Value::Array(vec![
            Value::from(0.0f64),
            Value::from(-0.0f64),
            Value::from(1.0f64),
            Value::from(1.5f64),
            Value::from(1e20f64),
            Value::from(f64::NAN),
            Value::from(f64::INFINITY),
        ]);
        let text = v.to_json();
        assert!(!text.contains("NaN"));
        assert!(!text.contains("inf"));
        parse(&text).unwrap();
    }

    #[test]
    fn accessors_and_helpers() {
        let obj = parse("{\"n\":2,\"s\":\"x\",\"b\":true,\"a\":[1]}").unwrap();
        assert_eq!(obj.get("n").and_then(|v| v.as_usize()), Some(2));
        assert_eq!(obj.get("s").and_then(|v| v.as_str()), Some("x"));
        assert_eq!(obj.get("b").and_then(|v| v.as_bool()), Some(true));
        assert_eq!(
            obj.get("a").and_then(|v| v.as_array()).map(|v| v.len()),
            Some(1)
        );
        assert!(obj.get("missing").is_none());
        assert!(Value::Null.is_null());
        let none: Value = Option::<&str>::None.into();
        assert!(none.is_null());
    }

    #[test]
    fn object_order_and_duplicates() {
        let v = parse("{\"z\":1,\"a\":2}").unwrap();
        let o = v.as_object().unwrap();
        assert_eq!(o[0].0, "z");
        assert_eq!(o[1].0, "a");
    }
}
