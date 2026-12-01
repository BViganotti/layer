//! Property-style G-code tests: random toolpath sets must round-trip through
//! writer, parser and simulator with consistent filament, layers and bounds.
//! The parser must also survive every truncation and mutation of its own output
//! without panicking.

use layer::gcode::parser::{parse_gcode, MoveKind};
use layer::gcode::profile::PrinterProfile;
use layer::gcode::sim::{simulate, SimOptions};
use layer::gcode::writer::{write_gcode, GcodeSettings, LayerPaths, PathRole, Toolpath};
use layer::geom::vec::Vec2;
use layer::geom::Rng;

fn random_paths(rng: &mut Rng, layer: usize, z: f64) -> LayerPaths {
    let mut lp = LayerPaths::new(layer, z);
    let n = 1 + rng.below(4) as usize;
    for i in 0..n {
        let x = rng.range(20.0, 170.0);
        let y = rng.range(20.0, 170.0);
        let s = rng.range(2.0, 20.0);
        let role = match i % 5 {
            0 => PathRole::Perimeter,
            1 => PathRole::Infill,
            2 => PathRole::SolidInfill,
            3 => PathRole::Support,
            _ => PathRole::Bridge,
        };
        let closed = role == PathRole::Perimeter;
        let points = if closed {
            vec![
                Vec2::new(x, y),
                Vec2::new(x + s, y),
                Vec2::new(x + s, y + s),
                Vec2::new(x, y + s),
            ]
        } else {
            vec![Vec2::new(x, y), Vec2::new(x + s, y + s * 0.5)]
        };
        lp.paths.push(Toolpath::new(
            points,
            closed,
            role,
            0.45,
            0.2,
            rng.range(10.0, 100.0),
        ));
    }
    lp
}

fn random_program(seed: u64) -> (String, layer::gcode::writer::WriteStats) {
    let mut rng = Rng::new(seed);
    let mut layers = Vec::new();
    for i in 0..30 {
        layers.push(random_paths(&mut rng, i, (i + 1) as f64 * 0.2));
    }
    let written = write_gcode(&layers, &GcodeSettings::new(PrinterProfile::ENDER3));
    (written.gcode, written.stats)
}

#[test]
fn random_toolpaths_round_trip() {
    for seed in 1..=8 {
        let (gcode, stats) = random_program(seed);
        let program = parse_gcode(&gcode).unwrap();
        assert_eq!(program.layer_heights.len(), 30, "seed {seed}");
        assert!(program.moves.len() > 100);
        assert!(program.warnings.is_empty(), "{:?}", program.warnings);
        assert_eq!(program.unknown_commands, 0);
        let diff = (program.extruded_length - stats.filament_length).abs()
            / stats.filament_length.max(1e-9);
        assert!(
            diff < 1e-3,
            "seed {seed}: parsed {} vs written {}",
            program.extruded_length,
            stats.filament_length
        );
        let sim = simulate(&program, SimOptions::for_printer(PrinterProfile::ENDER3));
        assert_eq!(sim.out_of_bounds, 0, "seed {seed}: {sim:?}");
        assert!(sim.total_time_s > 0.0);
        assert!(sim.filament_length > 0.0);
        let vol = sim.volume;
        assert!(
            (vol - stats.extrusion_volume).abs() / stats.extrusion_volume.max(1e-9) < 1e-3,
            "seed {seed}: volume {vol} vs {}",
            stats.extrusion_volume
        );
        assert_eq!(sim.layer_count(), 30);
        for mv in &program.moves {
            if mv.kind == MoveKind::Extrude {
                for p in [mv.start, mv.end] {
                    assert!(p.x >= 0.0 && p.x <= 220.0);
                    assert!(p.y >= 0.0 && p.y <= 220.0);
                    assert!(p.z >= 0.0 && p.z <= 6.1);
                }
            }
        }
        // The writer is a pure function of the toolpaths.
        let again = random_program(seed);
        assert_eq!(gcode, again.0);
        assert_eq!(stats, again.1);
    }
}

#[test]
fn explicit_volume_is_distributed_over_the_path() {
    let mut layer = LayerPaths::new(0, 0.2);
    layer.paths.push(
        Toolpath::new(
            vec![
                Vec2::new(20.0, 20.0),
                Vec2::new(60.0, 20.0),
                Vec2::new(60.0, 50.0),
            ],
            false,
            PathRole::SolidInfill,
            0.45,
            0.2,
            40.0,
        )
        .with_volume(25.0),
    );
    let settings = GcodeSettings::default();
    let written = write_gcode(&[layer], &settings);
    let program = parse_gcode(&written.gcode).unwrap();
    let volume = program.extruded_length * settings.filament_area();
    assert!((volume - 25.0).abs() < 1e-3, "{volume}");
    let sim = simulate(&program, SimOptions::for_printer(settings.printer));
    assert!((sim.volume - 25.0).abs() < 1e-3);
}

#[test]
fn every_prefix_of_generated_gcode_is_panic_free() {
    let (gcode, _) = random_program(99);
    let bytes = gcode.as_bytes();
    let mut checked = 0usize;
    let mut offset = 0usize;
    while offset < bytes.len() {
        let prefix = &bytes[..offset];
        let text = std::str::from_utf8(prefix);
        if let Ok(text) = text {
            let r = std::panic::catch_unwind(|| parse_gcode(text).is_ok());
            assert!(r.is_ok(), "parser panicked at prefix {offset}");
            checked += 1;
        }
        offset += 37;
    }
    assert!(checked > 100, "only {checked} prefixes tested");
}

#[test]
fn random_mutations_do_not_panic() {
    let (gcode, _) = random_program(7);
    let mut rng = Rng::new(0x6c0d_e001);
    let mut bytes = gcode.into_bytes();
    for i in 0..800 {
        if bytes.is_empty() {
            break;
        }
        let pos = rng.below(bytes.len() as u32) as usize;
        match i % 4 {
            0 => bytes[pos] = rng.next_u32() as u8,
            1 => bytes.truncate(pos),
            2 => bytes.insert(pos, rng.next_u32() as u8),
            _ => {
                bytes[pos] = b'G';
            }
        }
        if bytes.len() > 2 * 1024 * 1024 {
            bytes.truncate(2 * 1024 * 1024);
        }
        if let Ok(text) = std::str::from_utf8(&bytes) {
            let r = std::panic::catch_unwind(|| parse_gcode(text).is_ok());
            assert!(r.is_ok(), "parser panicked on mutation {i}");
        }
        if bytes.is_empty() {
            break;
        }
    }
}

#[test]
fn parser_accepts_compact_and_whitespace_forms() {
    let variants = [
        "G1X10Y20E1F600\n",
        "  g1  x10  y20  e1  f600 \n",
        "G1\tX10\tY20\tE1\tF600\n",
        "N10 G1 X10 Y20 E1 F600*0\n",
    ];
    for v in variants {
        let p = parse_gcode(v).unwrap();
        assert_eq!(p.moves.len(), 1, "{v:?}");
        let m = p.moves[0];
        assert!((m.end.x - 10.0).abs() < 1e-9);
        assert!((m.end.y - 20.0).abs() < 1e-9);
        assert!((m.e - 1.0).abs() < 1e-9);
    }
}

#[test]
fn simulation_time_increases_with_lower_acceleration() {
    let (gcode, _) = random_program(3);
    let p = parse_gcode(&gcode).unwrap();
    let mut fast = SimOptions::for_printer(PrinterProfile::BAMBU_X1C);
    fast.acceleration = 10_000.0;
    let mut slow = fast;
    slow.acceleration = 100.0;
    let a = simulate(&p, fast);
    let b = simulate(&p, slow);
    assert!(b.total_time_s > a.total_time_s);
    assert!((a.filament_length - b.filament_length).abs() < 1e-9);
}
