//! Bounded G-code parser for the documented Marlin-like subset.
//!
//! The parser understands linear moves, units, positioning modes, homing,
//! coordinate offsets, dwell, temperatures, fan, retraction and comments.
//! Arcs and unknown motion commands are rejected or warned about; the parser
//! never panics on malformed input and enforces byte, line and move limits.

use layer_geom::vec::Vec3;
use layer_geom::Aabb;

/// Hard parser limits.
#[derive(Debug, Clone, Copy)]
pub struct ParseLimits {
    pub max_bytes: usize,
    pub max_lines: usize,
    pub max_line_bytes: usize,
    pub max_moves: usize,
    pub max_warnings: usize,
}

impl Default for ParseLimits {
    fn default() -> Self {
        ParseLimits {
            max_bytes: 64 * 1024 * 1024,
            max_lines: 4_000_000,
            max_line_bytes: 4096,
            max_moves: 4_000_000,
            max_warnings: 64,
        }
    }
}

/// Parse failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseError {
    TooLarge(&'static str),
    LineTooLong(usize),
    NonUtf8(usize),
    InvalidNumber { line: usize, word: String },
    InvalidCommand(usize),
    UnsupportedArc(usize),
    UnbalancedComment(usize),
    MoveLimit(usize),
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::TooLarge(w) => write!(f, "G-code exceeds limit: {w}"),
            ParseError::LineTooLong(n) => write!(f, "line {n} is too long"),
            ParseError::NonUtf8(n) => write!(f, "line {n} is not valid UTF-8"),
            ParseError::InvalidNumber { line, word } => {
                write!(f, "invalid number '{word}' on line {line}")
            }
            ParseError::InvalidCommand(n) => write!(f, "invalid command on line {n}"),
            ParseError::UnsupportedArc(n) => {
                write!(f, "arc move on line {n} is outside the supported subset")
            }
            ParseError::UnbalancedComment(n) => write!(f, "unbalanced comment on line {n}"),
            ParseError::MoveLimit(n) => write!(f, "move count exceeds {n}"),
        }
    }
}

impl std::error::Error for ParseError {}

/// What a move deposits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveKind {
    Travel,
    Extrude,
    Retract,
    Prime,
}

/// A single linear move.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Move {
    pub kind: MoveKind,
    pub start: Vec3,
    pub end: Vec3,
    /// Filament delta in mm; negative for retraction.
    pub e: f64,
    /// Feedrate in mm/min.
    pub feed: f64,
    pub line: usize,
}

impl Move {
    pub fn distance(&self) -> f64 {
        self.start.distance(self.end)
    }

    pub fn duration_s(&self) -> f64 {
        let d = self.distance();
        if d <= 1e-12 {
            // Extrusion/retraction in place still takes the time implied by E.
            let feed = self.feed.max(1.0) / 60.0;
            (self.e.abs() / feed).max(0.0)
        } else {
            d / (self.feed.max(1.0) / 60.0)
        }
    }
}

/// Temperatures and fan state observed in the file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MachineState {
    pub nozzle_temp: f64,
    pub bed_temp: f64,
    pub fan_percent: f64,
}

impl Default for MachineState {
    fn default() -> Self {
        MachineState {
            nozzle_temp: 0.0,
            bed_temp: 0.0,
            fan_percent: 0.0,
        }
    }
}

/// A parsed program.
#[derive(Debug, Clone, Default)]
pub struct Program {
    pub moves: Vec<Move>,
    /// Z heights at which extrusion first occurs.
    pub layer_heights: Vec<f64>,
    pub bounds: Aabb,
    /// Filament consumed by real extrusion moves (mm).
    pub extruded_length: f64,
    /// Filament retracted and primed without moving (mm).
    pub retracted_length: f64,
    pub primed_length: f64,
    /// XYZ path length of extruding moves (mm).
    pub extrusion_path: f64,
    pub travel_path: f64,
    pub feedrate_max: f64,
    pub dwell_s: f64,
    pub state: MachineState,
    pub max_nozzle_temp: f64,
    pub max_bed_temp: f64,
    pub warnings: Vec<String>,
    pub unknown_commands: usize,
    pub line_count: usize,
    pub checksum_lines: usize,
    pub absolute_positioning: bool,
    pub absolute_extrusion: bool,
    pub unit_scale: f64,
}

impl Program {
    pub fn total_time_s(&self) -> f64 {
        self.moves.iter().map(|m| m.duration_s()).sum::<f64>() + self.dwell_s
    }

    pub fn extrusion_volume(&self, filament_diameter: f64) -> f64 {
        crate::profile::filament_area(filament_diameter) * self.extruded_length
    }

    pub fn feedrate_max_mm_s(&self) -> f64 {
        self.feedrate_max / 60.0
    }

    pub fn is_empty(&self) -> bool {
        self.moves.is_empty()
    }

    pub fn move_count(&self) -> usize {
        self.moves.len()
    }
}

/// Parse a program with default limits.
pub fn parse_gcode(text: &str) -> Result<Program, ParseError> {
    parse_gcode_with(text, ParseLimits::default())
}

/// Parse with explicit limits.
pub fn parse_gcode_with(text: &str, limits: ParseLimits) -> Result<Program, ParseError> {
    if text.len() > limits.max_bytes {
        return Err(ParseError::TooLarge("byte length"));
    }
    if text.len() > limits.max_lines * 64 {
        // Cheap upper bound before allocating line state.
        return Err(ParseError::TooLarge("line count"));
    }
    let mut p = Program {
        bounds: Aabb::EMPTY,
        absolute_positioning: true,
        absolute_extrusion: true,
        unit_scale: 1.0,
        feedrate_max: 0.0,
        ..Default::default()
    };
    p.bounds.expand(Vec3::ZERO);
    let mut pos = Vec3::ZERO;
    let mut e = 0.0;
    let mut feed = 1500.0f64;
    let mut last_extrude_z: Option<f64> = None;
    let mut line_no = 0usize;
    for raw in text.split('\n') {
        line_no += 1;
        if line_no > limits.max_lines {
            return Err(ParseError::TooLarge("line count"));
        }
        if raw.len() > limits.max_line_bytes {
            return Err(ParseError::LineTooLong(line_no));
        }
        let raw = raw.trim_end_matches('\r');
        let line = strip_comments(raw, line_no)?;
        if let Some(star) = line.find('*') {
            p.checksum_lines += 1;
            // Validate the checksum when it is well-formed; ignore otherwise.
            let (body, check) = line.split_at(star);
            let check = check[1..].trim();
            if let Ok(want) = check.parse::<u8>() {
                let got = body.bytes().fold(0u8, |acc, b| acc ^ b);
                if got != want {
                    push_warning(
                        &mut p,
                        limits,
                        format!("checksum mismatch on line {line_no}"),
                    );
                }
            }
            // Re-parse without the checksum.
            let line = body.trim();
            if line.is_empty() {
                continue;
            }
            parse_line(
                line,
                &mut p,
                &mut pos,
                &mut e,
                &mut feed,
                line_no,
                limits,
                &mut last_extrude_z,
            )?;
        } else {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            parse_line(
                line,
                &mut p,
                &mut pos,
                &mut e,
                &mut feed,
                line_no,
                limits,
                &mut last_extrude_z,
            )?;
        }
    }
    p.line_count = line_no;
    Ok(p)
}

fn push_warning(p: &mut Program, limits: ParseLimits, msg: String) {
    if p.warnings.len() < limits.max_warnings {
        p.warnings.push(msg);
    }
}

/// Remove ; comments and balanced ( ) comments, enforcing line limits.
fn strip_comments(line: &str, line_no: usize) -> Result<String, ParseError> {
    let mut out = String::with_capacity(line.len());
    let mut depth = 0usize;
    for ch in line.chars() {
        match ch {
            '(' => depth += 1,
            ')' => {
                if depth == 0 {
                    return Err(ParseError::UnbalancedComment(line_no));
                }
                depth -= 1;
            }
            ';' if depth == 0 => break,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    if depth != 0 {
        return Err(ParseError::UnbalancedComment(line_no));
    }
    Ok(out)
}

/// One letter-number word. A missing number is `None` (rare but tolerated).
#[derive(Debug, Clone, Copy)]
struct Word<'a> {
    letter: char,
    value: Option<&'a str>,
}

fn tokenize<'a>(line: &'a str) -> Result<Vec<Word<'a>>, ParseError> {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut out = Vec::new();
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let c = bytes[i] as char;
        if !c.is_ascii_alphabetic() {
            return Err(ParseError::InvalidCommand(0));
        }
        let letter = c.to_ascii_uppercase();
        i += 1;
        let start = i;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'+' || b == b'-' || b == b'.' || b.is_ascii_digit() {
                i += 1;
            } else {
                break;
            }
        }
        let value = if i > start {
            Some(&line[start..i])
        } else {
            None
        };
        out.push(Word { letter, value });
    }
    Ok(out)
}

fn number(word: &Word<'_>, line_no: usize) -> Result<f64, ParseError> {
    let s = word.value.ok_or_else(|| ParseError::InvalidNumber {
        line: line_no,
        word: format!("{}", word.letter),
    })?;
    if s.len() > 32 {
        return Err(ParseError::InvalidNumber {
            line: line_no,
            word: s.chars().take(8).collect(),
        });
    }
    let v: f64 = s.parse().map_err(|_| ParseError::InvalidNumber {
        line: line_no,
        word: s.to_string(),
    })?;
    if !v.is_finite() || v.abs() > 1e7 {
        return Err(ParseError::InvalidNumber {
            line: line_no,
            word: s.to_string(),
        });
    }
    Ok(v)
}

fn opt_number(word: &Word<'_>, line_no: usize) -> Result<Option<f64>, ParseError> {
    match word.value {
        Some(_) => Ok(Some(number(word, line_no)?)),
        None => Ok(None),
    }
}

fn parse_line(
    line: &str,
    p: &mut Program,
    pos: &mut Vec3,
    e: &mut f64,
    feed: &mut f64,
    line_no: usize,
    limits: ParseLimits,
    last_extrude_z: &mut Option<f64>,
) -> Result<(), ParseError> {
    // Messages can contain arbitrary text; skip them entirely.
    let upper = line.trim_start().to_ascii_uppercase();
    if upper.starts_with("M117")
        || upper.starts_with("M118")
        || upper.starts_with("M23")
        || upper.starts_with("M28")
        || upper.starts_with("M32")
    {
        p.unknown_commands += 1;
        return Ok(());
    }
    // Lowercase exponent notation is not part of G-code and would otherwise
    // be silently split into an E word. Reject it explicitly.
    let bytes = line.as_bytes();
    for i in 1..bytes.len() {
        if bytes[i] == b'e'
            && bytes[i - 1].is_ascii_digit()
            && bytes
                .get(i + 1)
                .map(|b| b.is_ascii_digit() || *b == b'+' || *b == b'-')
                .unwrap_or(false)
        {
            return Err(ParseError::InvalidNumber {
                line: line_no,
                word: "exponent notation".into(),
            });
        }
    }
    let words = tokenize(line).map_err(|_| ParseError::InvalidCommand(line_no))?;
    if words.is_empty() {
        return Ok(());
    }
    // An optional leading N word is a line number, not a command.
    let mut start = 0usize;
    if words[start].letter == 'N' {
        start = 1;
    }
    if start >= words.len() {
        return Ok(());
    }
    let cmd = words[start];
    let Some(cmd_val) = cmd.value else {
        return Err(ParseError::InvalidCommand(line_no));
    };
    let code: f64 = cmd_val
        .parse()
        .map_err(|_| ParseError::InvalidCommand(line_no))?;
    if !code.is_finite() {
        return Err(ParseError::InvalidCommand(line_no));
    }
    let params = &words[start + 1..];
    let get =
        |letter: char| -> Option<Word<'_>> { params.iter().copied().find(|w| w.letter == letter) };
    match cmd.letter {
        'G' => {
            let code = code.round() as i64;
            match code {
                0 | 1 => {
                    let mut target = *pos;
                    for axis in ['X', 'Y', 'Z'] {
                        if let Some(w) = get(axis) {
                            let v = number(&w, line_no)? * p.unit_scale;
                            let t = if p.absolute_positioning {
                                v
                            } else {
                                match axis {
                                    'X' => pos.x + v,
                                    'Y' => pos.y + v,
                                    _ => pos.z + v,
                                }
                            };
                            match axis {
                                'X' => target.x = t,
                                'Y' => target.y = t,
                                _ => target.z = t,
                            }
                        }
                    }
                    if let Some(w) = get('F') {
                        let f = number(&w, line_no)?;
                        if f <= 0.0 {
                            return Err(ParseError::InvalidNumber {
                                line: line_no,
                                word: "F".into(),
                            });
                        }
                        *feed = f;
                        p.feedrate_max = p.feedrate_max.max(f);
                    }
                    for w in params {
                        if !matches!(w.letter, 'X' | 'Y' | 'Z' | 'F' | 'E') {
                            return Err(ParseError::InvalidNumber {
                                line: line_no,
                                word: format!("{}", w.letter),
                            });
                        }
                    }
                    let mut de = 0.0;
                    if let Some(w) = get('E') {
                        let v = number(&w, line_no)? * p.unit_scale;
                        if p.absolute_extrusion {
                            de = v - *e;
                            *e = v;
                        } else {
                            de = v;
                            *e += v;
                        }
                    }
                    if !target.is_finite() {
                        return Err(ParseError::InvalidCommand(line_no));
                    }
                    let dist = pos.distance(target);
                    if dist <= 1e-12 && de.abs() <= 1e-12 {
                        return Ok(());
                    }
                    if p.moves.len() >= limits.max_moves {
                        return Err(ParseError::MoveLimit(limits.max_moves));
                    }
                    let kind = if de > 1e-9 && dist > 1e-12 {
                        MoveKind::Extrude
                    } else if de < -1e-9 {
                        MoveKind::Retract
                    } else if de > 1e-9 {
                        MoveKind::Prime
                    } else {
                        MoveKind::Travel
                    };
                    match kind {
                        MoveKind::Extrude => {
                            p.extruded_length += de;
                            p.extrusion_path += dist;
                            let z = target.z;
                            if last_extrude_z
                                .map(|lz| (lz - z).abs() > 1e-6)
                                .unwrap_or(true)
                            {
                                p.layer_heights.push(z);
                                *last_extrude_z = Some(z);
                            }
                        }
                        MoveKind::Retract => p.retracted_length += -de,
                        MoveKind::Prime => p.primed_length += de,
                        MoveKind::Travel => p.travel_path += dist,
                    }
                    p.bounds.expand(*pos);
                    p.bounds.expand(target);
                    p.moves.push(Move {
                        kind,
                        start: *pos,
                        end: target,
                        e: de,
                        feed: *feed,
                        line: line_no,
                    });
                    *pos = target;
                }
                2 | 3 | 5 => return Err(ParseError::UnsupportedArc(line_no)),
                4 => {
                    // Dwell in milliseconds (P) or seconds (S).
                    let secs = if let Some(w) = get('P') {
                        number(&w, line_no)? / 1000.0
                    } else if let Some(w) = get('S') {
                        number(&w, line_no)?
                    } else {
                        0.0
                    };
                    if secs.is_finite() && secs >= 0.0 {
                        p.dwell_s += secs;
                    }
                }
                20 => p.unit_scale = 25.4,
                21 => p.unit_scale = 1.0,
                28 => {
                    let mut any = false;
                    for w in params {
                        match w.letter {
                            'X' => {
                                pos.x = 0.0;
                                any = true;
                            }
                            'Y' => {
                                pos.y = 0.0;
                                any = true;
                            }
                            'Z' => {
                                pos.z = 0.0;
                                any = true;
                            }
                            _ => {}
                        }
                    }
                    if !any {
                        *pos = Vec3::ZERO;
                    }
                    p.bounds.expand(*pos);
                }
                90 => p.absolute_positioning = true,
                91 => p.absolute_positioning = false,
                92 => {
                    let mut any = false;
                    for w in params {
                        let v = opt_number(&w, line_no)?.unwrap_or(0.0) * p.unit_scale;
                        match w.letter {
                            'X' => {
                                pos.x = v;
                                any = true;
                            }
                            'Y' => {
                                pos.y = v;
                                any = true;
                            }
                            'Z' => {
                                pos.z = v;
                                any = true;
                            }
                            'E' => {
                                *e = v;
                                any = true;
                            }
                            _ => {}
                        }
                    }
                    if !any {
                        *pos = Vec3::ZERO;
                        *e = 0.0;
                    }
                }
                _ => {
                    p.unknown_commands += 1;
                    push_warning(p, limits, format!("ignored G{code} on line {line_no}"));
                }
            }
        }
        'M' => {
            let code = code.round() as i64;
            match code {
                82 => p.absolute_extrusion = true,
                83 => p.absolute_extrusion = false,
                104 | 109 => {
                    if let Some(w) = get('S').or_else(|| get('R')) {
                        let t = number(&w, line_no)?;
                        p.state.nozzle_temp = t;
                        p.max_nozzle_temp = p.max_nozzle_temp.max(t);
                    }
                }
                140 | 190 => {
                    if let Some(w) = get('S').or_else(|| get('R')) {
                        let t = number(&w, line_no)?;
                        p.state.bed_temp = t;
                        p.max_bed_temp = p.max_bed_temp.max(t);
                    }
                }
                106 => {
                    if let Some(w) = get('S') {
                        let raw = number(&w, line_no)?;
                        p.state.fan_percent = (raw / 255.0 * 100.0).clamp(0.0, 100.0);
                    } else {
                        p.state.fan_percent = 100.0;
                    }
                }
                107 => p.state.fan_percent = 0.0,
                84 | 18 | 400 | 105 | 114 | 115 | 220 | 221 => {}
                _ => {
                    p.unknown_commands += 1;
                    push_warning(p, limits, format!("ignored M{code} on line {line_no}"));
                }
            }
        }
        'T' => {
            if code.round() as i64 != 0 {
                push_warning(p, limits, format!("ignored tool change on line {line_no}"));
            }
        }
        _ => {
            p.unknown_commands += 1;
            push_warning(p, limits, format!("ignored command on line {line_no}"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::writer::{write_gcode, GcodeSettings, LayerPaths, PathRole, Toolpath};
    use layer_geom::vec::Vec2;

    #[test]
    fn parses_linear_moves_and_extrusion() {
        let g = "G21\nG90\nM83\nG1 X10 Y0 E1 F600\nG1 X10 Y10 E2\nG1 E-1 F1200\nG1 E1\n";
        let p = parse_gcode(g).unwrap();
        assert_eq!(p.moves.len(), 4);
        assert_eq!(p.moves[0].kind, MoveKind::Extrude);
        assert_eq!(p.moves[1].kind, MoveKind::Extrude);
        assert_eq!(p.moves[2].kind, MoveKind::Retract);
        assert_eq!(p.moves[3].kind, MoveKind::Prime);
        assert!((p.extruded_length - 3.0).abs() < 1e-9);
        assert!((p.retracted_length - 1.0).abs() < 1e-9);
        assert!((p.primed_length - 1.0).abs() < 1e-9);
        assert!((p.extrusion_path - 20.0).abs() < 1e-9);
        assert_eq!(p.layer_heights.len(), 1);
        assert!(p.bounds.contains(Vec3::new(10.0, 10.0, 0.0), 1e-9));
    }

    #[test]
    fn absolute_extrusion_and_positioning() {
        let g = "G90\nM82\nG1 X5 E1\nG1 X10 E3\nG91\nG1 X5 E4\n";
        let p = parse_gcode(g).unwrap();
        assert_eq!(p.moves.len(), 3);
        assert!((p.moves[0].e - 1.0).abs() < 1e-9);
        assert!((p.moves[1].e - 2.0).abs() < 1e-9);
        assert!((p.moves[2].e - 1.0).abs() < 1e-9);
        assert!((p.moves[2].end.x - 15.0).abs() < 1e-9);
    }

    #[test]
    fn z_changes_create_layers() {
        let g = "G90\nM83\nG1 Z0.2\nG1 X1 E1\nG1 Z0.4\nG1 X2 E2\nG1 Z0.4\nG1 X3 E3\n";
        let p = parse_gcode(g).unwrap();
        assert_eq!(p.layer_heights, vec![0.2, 0.4]);
    }

    #[test]
    fn handles_homing_offsets_units_and_dwell() {
        let g = "G20\nG92 X1 Y1 Z0\nG1 X2 E1 F60\nG4 P500\nM104 S200\nM140 S60\nM106 S128\nM107\nG90\nG21\n";
        let p = parse_gcode(g).unwrap();
        let m = &p.moves[0];
        // 1 inch relative? G92 set position then absolute move X2 inches.
        assert!((m.end.x - 50.8).abs() < 1e-9);
        assert!((p.dwell_s - 0.5).abs() < 1e-9);
        assert!((p.state.nozzle_temp - 200.0).abs() < 1e-9);
        assert!((p.state.bed_temp - 60.0).abs() < 1e-9);
        assert!((p.state.fan_percent - 0.0).abs() < 1e-9);
    }

    #[test]
    fn comments_and_checksums() {
        let g = "; hello\nG90 ; abs\nM83 (relative)\nG1 X1 E1*99\n";
        let p = parse_gcode(g).unwrap();
        assert_eq!(p.moves.len(), 1);
        assert_eq!(p.checksum_lines, 1);
    }

    #[test]
    fn rejects_arcs() {
        let e = parse_gcode("G2 X10 Y10 I5 J0\n").unwrap_err();
        assert!(matches!(e, ParseError::UnsupportedArc(_)));
    }

    #[test]
    fn rejects_bad_numbers_and_commands() {
        assert!(parse_gcode("G1 Xnan\n").is_err());
        assert!(parse_gcode("G1 X1e999\n").is_err());
        assert!(parse_gcode("G1 X\n").is_err());
        assert!(parse_gcode("$%^\n").is_err());
        assert!(parse_gcode("G1 X1 (oops\n").is_err());
        assert!(parse_gcode("G1 Z+abc\n").is_err());
    }

    #[test]
    fn limits_are_enforced() {
        let limits = ParseLimits {
            max_moves: 2,
            ..Default::default()
        };
        let g = "G90\nM83\nG1 X1 E1\nG1 X2 E2\nG1 X3 E3\n";
        assert!(matches!(
            parse_gcode_with(g, limits),
            Err(ParseError::MoveLimit(2))
        ));
        let limits = ParseLimits {
            max_line_bytes: 4,
            ..Default::default()
        };
        assert!(parse_gcode_with("G1 X12345\n", limits).is_err());
        let limits = ParseLimits {
            max_bytes: 3,
            ..Default::default()
        };
        assert!(parse_gcode_with("G1 X1", limits).is_err());
    }

    #[test]
    fn unknown_commands_are_warned_not_fatal() {
        let p = parse_gcode("M900 K0.2\nG29\nG90\nG1 X1 E1\n").unwrap();
        assert_eq!(p.unknown_commands, 2);
        assert_eq!(p.warnings.len(), 2);
        assert_eq!(p.moves.len(), 1);
    }

    #[test]
    fn compact_tokens_parse() {
        let p = parse_gcode("G1X10Y5E1.5F1200\n").unwrap();
        assert_eq!(p.moves.len(), 1);
        assert!((p.moves[0].end.x - 10.0).abs() < 1e-9);
        assert!((p.moves[0].end.y - 5.0).abs() < 1e-9);
        assert!((p.moves[0].e - 1.5).abs() < 1e-9);
    }

    #[test]
    fn writer_roundtrip() {
        let settings = GcodeSettings::default();
        let mut layer = LayerPaths::new(0, 0.2);
        layer.paths.push(Toolpath::new(
            vec![
                Vec2::new(10.0, 10.0),
                Vec2::new(20.0, 10.0),
                Vec2::new(20.0, 20.0),
            ],
            false,
            PathRole::Perimeter,
            0.45,
            0.2,
            40.0,
        ));
        layer.paths.push(Toolpath::new(
            vec![Vec2::new(10.0, 12.0), Vec2::new(20.0, 12.0)],
            false,
            PathRole::Infill,
            0.45,
            0.2,
            50.0,
        ));
        let out = write_gcode(&[layer], &settings);
        let p = parse_gcode(&out.gcode).unwrap();
        assert!(p.moves.len() > 4);
        assert!(p.extruded_length > 0.0);
        assert!((p.extruded_length - out.stats.filament_length).abs() < 1e-2);
        assert_eq!(p.layer_heights.len(), 1);
        assert!(p.max_nozzle_temp >= 200.0);
        assert!(p.max_bed_temp >= 60.0);
        // The footer turns heaters off; the final state is cold.
        assert_eq!(p.state.nozzle_temp, 0.0);
        assert_eq!(p.state.bed_temp, 0.0);
        assert!(p.bounds.max.x <= 20.001);
        assert!(p.bounds.min.x >= 0.0);
        assert_eq!(p.layer_heights, vec![0.2]);
        assert!(p.travel_path > 0.0);
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    }

    #[test]
    fn message_commands_do_not_break_tokenizing() {
        let p = parse_gcode("M117 printing now!\nG90\nM83\nG1 X1 E1\n").unwrap();
        assert_eq!(p.moves.len(), 1);
    }

    #[test]
    fn empty_program() {
        let p = parse_gcode("; only a comment\n\n").unwrap();
        assert!(p.is_empty());
        assert_eq!(p.line_count, 3);
    }
}
