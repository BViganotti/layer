//! Print simulator: acceleration-limited time, filament use, layer times and
//! build-volume checks for a parsed G-code program.
//!
//! The model is deliberately transparent: each straight move is accelerated
//! from rest to its feedrate and decelerated to rest, with no junction-speed
//! planning. That over-estimates time slightly for short segments and is
//! documented in LIMITATIONS.md. It is deterministic and never invents
//! extrusion.

use crate::parser::{MoveKind, Program};
use crate::profile::PrinterProfile;
use layer_geom::Aabb;

/// Simulation settings.
#[derive(Debug, Clone, Copy)]
pub struct SimOptions {
    /// Machine velocity limit in mm/s.
    pub max_feedrate: f64,
    /// Acceleration and deceleration in mm/s^2.
    pub acceleration: f64,
    pub filament_diameter: f64,
    /// Bulk density in g/cm^3.
    pub filament_density: f64,
    /// Optional build volume (x, y, z) for bounds validation.
    pub build_volume: Option<[f64; 3]>,
}

impl Default for SimOptions {
    fn default() -> Self {
        SimOptions {
            max_feedrate: 300.0,
            acceleration: 1000.0,
            filament_diameter: 1.75,
            filament_density: 1.24,
            build_volume: None,
        }
    }
}

impl SimOptions {
    pub fn for_printer(printer: PrinterProfile) -> SimOptions {
        SimOptions {
            max_feedrate: printer.max_feedrate,
            acceleration: printer.max_accel,
            filament_diameter: printer.filament_diameter,
            filament_density: 1.24,
            build_volume: Some([printer.build_x, printer.build_y, printer.build_z]),
        }
    }

    pub fn filament_area(&self) -> f64 {
        crate::profile::filament_area(self.filament_diameter)
    }
}

/// Per-layer simulation result.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerSimulation {
    pub z: f64,
    pub time_s: f64,
    pub extrusion_length: f64,
    pub filament_length: f64,
    pub volume: f64,
}

/// A complete simulation.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Simulation {
    pub total_time_s: f64,
    pub extrusion_time_s: f64,
    pub travel_time_s: f64,
    pub dwell_s: f64,
    pub extrusion_length: f64,
    pub travel_length: f64,
    pub filament_length: f64,
    pub volume: f64,
    pub mass_g: f64,
    pub max_feedrate_used: f64,
    pub bounds: Aabb,
    /// Bounds reached by extrusion moves only (the printed model envelope).
    pub extrusion_bounds: Aabb,
    pub layers: Vec<LayerSimulation>,
    pub out_of_bounds: usize,
    pub warnings: Vec<String>,
    pub move_count: usize,
}

impl Simulation {
    pub fn within_bounds(&self, printer: PrinterProfile) -> bool {
        self.out_of_bounds == 0
            && !self.bounds.is_empty()
            && self.bounds.min.x >= -1e-6
            && self.bounds.min.y >= -1e-6
            && self.bounds.min.z >= -1e-6
            && self.bounds.max.x <= printer.build_x + 1e-6
            && self.bounds.max.y <= printer.build_y + 1e-6
            && self.bounds.max.z <= printer.build_z + 1e-6
    }

    pub fn layer_count(&self) -> usize {
        self.layers.len()
    }

    pub fn average_layer_time(&self) -> f64 {
        if self.layers.is_empty() {
            0.0
        } else {
            self.total_time_s / self.layers.len() as f64
        }
    }

    /// Print time formatted as `H:MM:SS`.
    pub fn time_hms(&self) -> String {
        let total = self.total_time_s.max(0.0).round() as u64;
        format!(
            "{}:{:02}:{:02}",
            total / 3600,
            (total / 60) % 60,
            total % 60
        )
    }
}

/// Acceleration-limited duration of a straight move.
pub fn move_duration(distance: f64, feed_mm_s: f64, acceleration: f64) -> f64 {
    if !distance.is_finite() || distance <= 1e-12 {
        return 0.0;
    }
    let v = if feed_mm_s.is_finite() && feed_mm_s > 0.0 {
        feed_mm_s
    } else {
        1.0
    };
    let a = if acceleration.is_finite() && acceleration > 1e-9 {
        acceleration
    } else {
        return distance / v;
    };
    let accel_distance = v * v / a;
    if distance <= accel_distance {
        2.0 * (distance / a).sqrt()
    } else {
        distance / v + v / a
    }
}

/// Simulate a parsed program.
pub fn simulate(program: &Program, options: SimOptions) -> Simulation {
    let mut sim = Simulation {
        bounds: program.bounds,
        extrusion_bounds: Aabb::EMPTY,
        filament_length: program.extruded_length,
        extrusion_length: program.extrusion_path,
        travel_length: program.travel_path,
        dwell_s: program.dwell_s,
        move_count: program.moves.len(),
        ..Default::default()
    };
    let area = options.filament_area();
    sim.volume = area * program.extruded_length;
    sim.mass_g = sim.volume * options.filament_density / 1000.0;

    // Create a layer bucket for every extrusion height.
    let mut layer_z: Vec<f64> = program.layer_heights.clone();
    layer_z.sort_by(|a, b| a.total_cmp(b));
    layer_z.dedup_by(|a, b| (*a - *b).abs() <= 1e-6);
    let mut buckets: Vec<LayerSimulation> = layer_z
        .iter()
        .map(|&z| LayerSimulation {
            z,
            time_s: 0.0,
            extrusion_length: 0.0,
            filament_length: 0.0,
            volume: 0.0,
        })
        .collect();
    let nearest = |z: f64, list: &[f64]| -> Option<usize> {
        if list.is_empty() {
            return None;
        }
        let mut best = 0;
        let mut bd = f64::INFINITY;
        for (i, &lz) in list.iter().enumerate() {
            let d = (lz - z).abs();
            if d < bd {
                bd = d;
                best = i;
            }
        }
        Some(best)
    };

    let vmax = options.max_feedrate.max(1.0);
    for mv in &program.moves {
        let feed = (mv.feed / 60.0).clamp(0.0, vmax);
        sim.max_feedrate_used = sim.max_feedrate_used.max(feed);
        let d = mv.distance();
        let time = if d > 1e-12 {
            move_duration(d, feed, options.acceleration)
        } else if mv.e.abs() > 1e-12 {
            mv.e.abs() / feed.max(0.01)
        } else {
            0.0
        };
        sim.total_time_s += time;
        match mv.kind {
            MoveKind::Extrude => {
                sim.extrusion_time_s += time;
                sim.extrusion_bounds.expand(mv.start);
                sim.extrusion_bounds.expand(mv.end);
            }
            MoveKind::Travel => sim.travel_time_s += time,
            MoveKind::Retract | MoveKind::Prime => sim.travel_time_s += time,
        }
        let z = if mv.end.z.is_finite() {
            mv.end.z
        } else {
            mv.start.z
        };
        if let Some(i) = nearest(z, &layer_z) {
            buckets[i].time_s += time;
            if mv.kind == MoveKind::Extrude {
                buckets[i].extrusion_length += d;
                buckets[i].filament_length += mv.e.max(0.0);
                buckets[i].volume += mv.e.max(0.0) * area;
            }
        }
    }
    sim.total_time_s += program.dwell_s;
    if let Some(last) = buckets.last_mut() {
        last.time_s += program.dwell_s;
    }
    sim.layers = buckets;

    if let Some([bx, by, bz]) = options.build_volume {
        for mv in &program.moves {
            let p = mv.end;
            let outside = p.x < -1e-6
                || p.y < -1e-6
                || p.z < -1e-6
                || p.x > bx + 1e-6
                || p.y > by + 1e-6
                || p.z > bz + 1e-6;
            if outside {
                sim.out_of_bounds += 1;
            }
        }
        if sim.out_of_bounds > 0 {
            sim.warnings.push(format!(
                "{} moves exceed the {:.0}x{:.0}x{:.0} mm build volume",
                sim.out_of_bounds, bx, by, bz
            ));
        }
    }
    sim
}

/// Simulate with a printer profile and material density.
pub fn simulate_for_printer(
    program: &Program,
    printer: PrinterProfile,
    filament_density: f64,
) -> Simulation {
    let mut opts = SimOptions::for_printer(printer);
    opts.filament_density = filament_density;
    simulate(program, opts)
}

/// Simulate a G-code string end to end.
pub fn simulate_gcode(
    text: &str,
    options: SimOptions,
) -> Result<Simulation, crate::parser::ParseError> {
    let program = crate::parser::parse_gcode(text)?;
    Ok(simulate(&program, options))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_gcode;

    #[test]
    fn move_duration_limits() {
        assert_eq!(move_duration(0.0, 50.0, 1000.0), 0.0);
        // 10 mm at 50 mm/s with 1000 mm/s^2 reaches full speed.
        let t = move_duration(10.0, 50.0, 1000.0);
        assert!((t - (10.0 / 50.0 + 50.0 / 1000.0)).abs() < 1e-12);
        // 1 mm cannot reach 50 mm/s.
        let t = move_duration(1.0, 50.0, 1000.0);
        assert!((t - 2.0 * (1.0f64 / 1000.0).sqrt()).abs() < 1e-12);
        assert_eq!(move_duration(-1.0, 50.0, 1000.0), 0.0);
        assert!((move_duration(10.0, 50.0, 0.0) - 0.2).abs() < 1e-12);
    }

    #[test]
    fn simple_program_simulation() {
        let g = "G90\nM83\nG1 Z0.2 F600\nG1 X10 E1 F600\nG1 X20 E2 F600\nG1 X20 Y10 E3 F300\n";
        let p = parse_gcode(g).unwrap();
        let sim = simulate(&p, SimOptions::default());
        assert!(sim.total_time_s > 0.0);
        assert!((sim.filament_length - 6.0).abs() < 1e-9);
        assert!(sim.volume > 0.0);
        assert!(sim.mass_g > 0.0);
        assert_eq!(sim.layer_count(), 1);
        assert!(sim.layers[0].time_s > 0.0);
        assert!((sim.layers[0].time_s - sim.total_time_s).abs() < 1e-9);
        assert!((sim.layers[0].volume - sim.volume).abs() < 1e-9);
        assert!(sim.extrusion_time_s > 0.0);
        assert!(sim.travel_time_s > 0.0);
    }

    #[test]
    fn acceleration_is_slower_than_constant_speed() {
        let g = "G90\nM83\nG1 X100 E10 F6000\n";
        let p = parse_gcode(g).unwrap();
        let mut opts = SimOptions::default();
        opts.max_feedrate = 100.0;
        opts.acceleration = 1000.0;
        let sim = simulate(&p, opts);
        // 100 mm at 100 mm/s plus ramps: 1.1 s.
        assert!((sim.total_time_s - 1.1).abs() < 1e-6);
        // Without acceleration the parser's 100 mm/s would take 1 s.
        assert!(sim.total_time_s > 1.0);
    }

    #[test]
    fn feedrate_limit_is_enforced() {
        let g = "G90\nM83\nG1 X10 E1 F120000\n";
        let p = parse_gcode(g).unwrap();
        let mut opts = SimOptions::default();
        opts.max_feedrate = 50.0;
        opts.acceleration = 1000.0;
        let sim = simulate(&p, opts);
        assert!(sim.max_feedrate_used <= 50.0 + 1e-9);
    }

    #[test]
    fn retraction_and_dwell_count() {
        let g = "G90\nM83\nG1 X10 E1 F600\nG1 E-5 F1200\nG4 P1000\n";
        let p = parse_gcode(g).unwrap();
        let sim = simulate(&p, SimOptions::default());
        assert!((sim.filament_length - 1.0).abs() < 1e-9);
        assert!(sim.dwell_s > 0.999);
    }

    #[test]
    fn bounds_validation() {
        let g = "G90\nM83\nG1 X300 Y10 E1 F600\n";
        let p = parse_gcode(g).unwrap();
        let mut opts = SimOptions::default();
        opts.build_volume = Some([220.0, 220.0, 250.0]);
        let sim = simulate(&p, opts);
        assert_eq!(sim.out_of_bounds, 1);
        assert!(!sim.warnings.is_empty());
        let printer = PrinterProfile::ENDER3;
        assert!(!sim.within_bounds(printer));
        let g = "G90\nM83\nG1 X10 Y10 E1 F600\n";
        let p = parse_gcode(g).unwrap();
        let sim = simulate_for_printer(&p, printer, 1.24);
        assert_eq!(sim.out_of_bounds, 0);
        assert!(sim.within_bounds(printer));
    }

    #[test]
    fn extrusion_bounds_exclude_travel() {
        let g = "G90\nM83\nG1 Z0.2 F600\nG1 X10 E1 F600\nG1 Z20 F600\n";
        let p = parse_gcode(g).unwrap();
        let sim = simulate(&p, SimOptions::default());
        assert!((sim.bounds.max.z - 20.0).abs() < 1e-6);
        assert!((sim.extrusion_bounds.max.z - 0.2).abs() < 1e-6);
        assert!((sim.extrusion_bounds.max.x - 10.0).abs() < 1e-6);
    }

    #[test]
    fn layer_buckets_sum() {
        let g = "G90\nM83\nG1 Z0.2 F600\nG1 X10 E1 F600\nG1 Z0.4 F600\nG1 X10 Y10 E2 F600\n";
        let p = parse_gcode(g).unwrap();
        let sim = simulate(&p, SimOptions::default());
        assert_eq!(sim.layer_count(), 2);
        let sum: f64 = sim.layers.iter().map(|l| l.time_s).sum();
        assert!((sum - sim.total_time_s).abs() < 1e-9);
    }

    #[test]
    fn time_formatting() {
        let mut sim = Simulation::default();
        sim.total_time_s = 3661.4;
        assert_eq!(sim.time_hms(), "1:01:01");
        sim.total_time_s = 59.2;
        assert_eq!(sim.time_hms(), "0:00:59");
    }

    #[test]
    fn simulation_is_deterministic() {
        let p = parse_gcode("G90\nM83\nG1 X5 E1 F600\nG1 X10 E2 F600\n").unwrap();
        assert_eq!(
            simulate(&p, SimOptions::default()),
            simulate(&p, SimOptions::default())
        );
    }
}
