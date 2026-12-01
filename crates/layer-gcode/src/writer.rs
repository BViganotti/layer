//! Deterministic G-code writer for the documented Marlin-like subset.
//!
//! Output uses millimetres (`G21`), absolute XYZ (`G90`), relative extrusion
//! (`M83`), and a small command set documented in `docs/GCODE.md`. Every move
//! is a straight `G0`/`G1`; arcs are not emitted.

use crate::profile::PrinterProfile;
use layer_geom::vec::Vec2;
use layer_geom::Aabb;

/// The purpose of a toolpath.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PathRole {
    Skirt,
    Brim,
    Perimeter,
    SolidInfill,
    Infill,
    Support,
    Bridge,
}

impl PathRole {
    pub fn as_str(self) -> &'static str {
        match self {
            PathRole::Skirt => "SKIRT",
            PathRole::Brim => "BRIM",
            PathRole::Perimeter => "PERIMETER",
            PathRole::SolidInfill => "SOLID",
            PathRole::Infill => "INFILL",
            PathRole::Support => "SUPPORT",
            PathRole::Bridge => "BRIDGE",
        }
    }

    pub fn parse(s: &str) -> Option<PathRole> {
        match s.to_ascii_uppercase().as_str() {
            "SKIRT" => Some(PathRole::Skirt),
            "BRIM" => Some(PathRole::Brim),
            "PERIMETER" => Some(PathRole::Perimeter),
            "SOLID" | "SOLIDINFILL" => Some(PathRole::SolidInfill),
            "INFILL" => Some(PathRole::Infill),
            "SUPPORT" => Some(PathRole::Support),
            "BRIDGE" => Some(PathRole::Bridge),
            _ => None,
        }
    }
}

/// One contiguous extrusion path at a layer's print height.
#[derive(Debug, Clone, PartialEq)]
pub struct Toolpath {
    pub points: Vec<Vec2>,
    pub closed: bool,
    pub role: PathRole,
    /// Extrusion width in mm.
    pub width: f64,
    /// Layer height in mm.
    pub height: f64,
    /// Print speed in mm/s.
    pub speed: f64,
    /// Material volume in mm^3. When `None`, `length * width * height` is used.
    pub volume: Option<f64>,
}

impl Toolpath {
    pub fn new(
        points: Vec<Vec2>,
        closed: bool,
        role: PathRole,
        width: f64,
        height: f64,
        speed: f64,
    ) -> Toolpath {
        Toolpath {
            points,
            closed,
            role,
            width,
            height,
            speed,
            volume: None,
        }
    }

    pub fn with_volume(mut self, volume: f64) -> Toolpath {
        self.volume = Some(volume);
        self
    }

    pub fn length(&self) -> f64 {
        if self.points.len() < 2 {
            return 0.0;
        }
        let mut l = 0.0;
        for w in self.points.windows(2) {
            l += w[0].distance(w[1]);
        }
        if self.closed {
            l += self.points[self.points.len() - 1].distance(self.points[0]);
        }
        l
    }

    pub fn material_volume(&self) -> f64 {
        match self.volume {
            Some(v) if v.is_finite() && v >= 0.0 => v,
            _ => self.length() * self.width.max(0.0) * self.height.max(0.0),
        }
    }

    fn segment_count(&self) -> usize {
        if self.points.len() < 2 {
            0
        } else if self.closed {
            self.points.len()
        } else {
            self.points.len() - 1
        }
    }

    fn point_at(&self, i: usize) -> Vec2 {
        if i < self.points.len() {
            self.points[i]
        } else {
            self.points[0]
        }
    }
}

/// All toolpaths for one layer.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerPaths {
    pub index: usize,
    /// Print Z (the top of the layer).
    pub z: f64,
    pub paths: Vec<Toolpath>,
}

impl LayerPaths {
    pub fn new(index: usize, z: f64) -> LayerPaths {
        LayerPaths {
            index,
            z,
            paths: Vec::new(),
        }
    }

    pub fn length(&self) -> f64 {
        self.paths.iter().map(|p| p.length()).sum()
    }

    pub fn volume(&self) -> f64 {
        self.paths.iter().map(|p| p.material_volume()).sum()
    }
}

/// Process settings used by the writer.
#[derive(Debug, Clone, Copy)]
pub struct GcodeSettings {
    pub printer: PrinterProfile,
    pub nozzle_temp: f64,
    pub bed_temp: f64,
    pub fan_percent: f64,
    pub travel_speed: f64,
    pub first_layer_speed: f64,
    pub z_speed: f64,
    pub retraction_length: f64,
    pub retraction_speed: f64,
    pub retract_threshold: f64,
    pub filament_diameter: f64,
    pub filament_density: f64,
    pub bed_heat: bool,
}

impl GcodeSettings {
    pub fn new(printer: PrinterProfile) -> GcodeSettings {
        GcodeSettings {
            printer,
            nozzle_temp: printer.nozzle_temp,
            bed_temp: printer.bed_temp,
            fan_percent: printer.fan_percent,
            travel_speed: (printer.max_feedrate * 0.9).min(250.0),
            first_layer_speed: 25.0,
            z_speed: printer.max_z_feedrate.min(15.0),
            retraction_length: printer.retraction_length,
            retraction_speed: printer.retraction_speed,
            retract_threshold: 2.0,
            filament_diameter: printer.filament_diameter,
            filament_density: 1.24,
            bed_heat: true,
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        self.printer.validate()?;
        if !(0.0..=350.0).contains(&self.nozzle_temp) {
            return Err("nozzle temperature out of range".into());
        }
        if !(0.0..=150.0).contains(&self.bed_temp) {
            return Err("bed temperature out of range".into());
        }
        if !(0.0..=100.0).contains(&self.fan_percent) {
            return Err("fan percentage out of range".into());
        }
        if !(1.0..=500.0).contains(&self.travel_speed) {
            return Err("travel speed out of range".into());
        }
        if !(1.0..=200.0).contains(&self.first_layer_speed) {
            return Err("first layer speed out of range".into());
        }
        if !(1.0..=50.0).contains(&self.z_speed) {
            return Err("Z speed out of range".into());
        }
        if !(0.0..=20.0).contains(&self.retraction_length) {
            return Err("retraction length out of range".into());
        }
        if !(1.0..=200.0).contains(&self.retraction_speed) {
            return Err("retraction speed out of range".into());
        }
        if !(0.5..=5.0).contains(&self.filament_diameter) {
            return Err("filament diameter out of range".into());
        }
        if !(0.5..=3.0).contains(&self.filament_density) {
            return Err("filament density out of range".into());
        }
        Ok(())
    }

    pub fn filament_area(&self) -> f64 {
        crate::profile::filament_area(self.filament_diameter)
    }
}

impl Default for GcodeSettings {
    fn default() -> Self {
        GcodeSettings::new(PrinterProfile::ENDER3)
    }
}

/// Statistics from writing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WriteStats {
    pub layer_count: usize,
    pub path_count: usize,
    pub line_count: usize,
    pub bytes: usize,
    pub path_length: f64,
    pub extrusion_volume: f64,
    pub filament_length: f64,
    pub filament_mass_g: f64,
    pub estimated_time_s: f64,
    pub bounds: Aabb,
    pub out_of_bounds: usize,
    pub skipped_paths: usize,
}

/// Writer output.
#[derive(Debug, Clone)]
pub struct WriteResult {
    pub gcode: String,
    pub stats: WriteStats,
}

#[derive(Debug, Clone)]
struct WriterState {
    x: f64,
    y: f64,
    z: f64,
    retracted: bool,
    last_layer_z: f64,
    out: String,
    stats: WriteStats,
}

impl WriterState {
    fn line(&mut self, s: &str) {
        self.out.push_str(s);
        self.out.push('\n');
    }

    fn format_move(
        &mut self,
        code: &str,
        x: Option<f64>,
        y: Option<f64>,
        z: Option<f64>,
        e: Option<f64>,
        feed: f64,
    ) {
        let mut s = String::with_capacity(64);
        s.push_str(code);
        if let Some(x) = x {
            s.push_str(&format!(" X{:.3}", x));
        }
        if let Some(y) = y {
            s.push_str(&format!(" Y{:.3}", y));
        }
        if let Some(z) = z {
            s.push_str(&format!(" Z{:.3}", z));
        }
        if let Some(e) = e {
            s.push_str(&format!(" E{:.4}", e));
        }
        let f = feed.max(1.0).round();
        s.push_str(&format!(" F{f:.0}"));
        self.line(&s);
    }

    fn observe(&mut self, p: Vec2, z: f64, printer: &PrinterProfile) {
        self.stats
            .bounds
            .expand(layer_geom::vec::Vec3::new(p.x, p.y, z));
        if p.x < -1e-6
            || p.y < -1e-6
            || z < -1e-6
            || p.x > printer.build_x + 1e-6
            || p.y > printer.build_y + 1e-6
            || z > printer.build_z + 1e-6
        {
            self.stats.out_of_bounds += 1;
        }
    }
}

/// Write a complete G-code program.
pub fn write_gcode(layers: &[LayerPaths], settings: &GcodeSettings) -> WriteResult {
    let printer = settings.printer;
    let area = settings.filament_area().max(1e-9);
    let mut st = WriterState {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        retracted: false,
        last_layer_z: 0.0,
        out: String::with_capacity(
            64 * 1024 + layers.iter().map(|l| l.paths.len() * 256).sum::<usize>(),
        ),
        stats: WriteStats::default(),
    };
    st.stats.layer_count = layers.len();
    st.line(
        "; Layer slicer - Marlin-like G-code\n\
         ; units: mm, absolute XYZ, relative extrusion\n\
         ; G-code subset documented in docs/GCODE.md\n",
    );
    st.line(&format!(";PRINTER:{}", printer.id));
    st.line(&format!(
        ";BUILD_VOLUME:{:.1}x{:.1}x{:.1}",
        printer.build_x, printer.build_y, printer.build_z
    ));
    st.line(&format!(";NOZZLE_TEMP:{:.0}", settings.nozzle_temp));
    st.line(&format!(";BED_TEMP:{:.0}", settings.bed_temp));
    st.line("G21 ; millimetres");
    st.line("G90 ; absolute XYZ");
    st.line("M83 ; relative extrusion");
    st.line("M107 ; fan off");
    if settings.bed_heat {
        st.line(&format!("M140 S{:.0}", settings.bed_temp));
        st.line(&format!("M104 S{:.0}", settings.nozzle_temp));
        st.line(&format!("M190 S{:.0}", settings.bed_temp));
        st.line(&format!("M109 S{:.0}", settings.nozzle_temp));
    }
    st.line("G28 ; home all axes");
    st.line("G92 E0");
    st.line(";LAYER_COUNT");
    st.line(&format!(";LAYER_COUNT:{}", layers.len()));

    let mut first_layer = true;
    for layer in layers {
        if !layer.z.is_finite() || layer.paths.is_empty() {
            continue;
        }
        st.line(&format!(";LAYER:{}", layer.index));
        st.line(&format!(";Z:{:.3}", layer.z));
        st.line(&format!(";HEIGHT:{:.3}", layer.z - st.last_layer_z));
        if layer.index > 1 {
            let fan = settings.fan_percent.clamp(0.0, 100.0);
            st.line(&format!("M106 S{:.0}", fan * 2.55));
        }
        st.retracted = false;
        st.format_move(
            "G0",
            None,
            None,
            Some(layer.z),
            None,
            settings.z_speed * 60.0,
        );
        st.z = layer.z;
        if layer.z > printer.build_z + 1e-6 {
            st.stats.out_of_bounds += 1;
        }
        st.last_layer_z = layer.z;

        for path in &layer.paths {
            if path.points.len() < 2 || !path.points.iter().all(|p| p.is_finite()) {
                st.stats.skipped_paths += 1;
                continue;
            }
            let length = path.length();
            if length <= 1e-9 {
                st.stats.skipped_paths += 1;
                continue;
            }
            let volume = path.material_volume();
            if !volume.is_finite() || volume < 0.0 {
                st.stats.skipped_paths += 1;
                continue;
            }
            let speed = if first_layer {
                path.speed.min(settings.first_layer_speed)
            } else {
                path.speed.min(printer.max_feedrate)
            }
            .max(1.0);
            st.line(&format!(";TYPE:{}", path.role.as_str()));
            let start = path.points[0];
            let dx = start.x - st.x;
            let dy = start.y - st.y;
            let travel = (dx * dx + dy * dy).sqrt();
            if travel > settings.retract_threshold && settings.retraction_length > 0.0 {
                let e = -settings.retraction_length;
                st.format_move(
                    "G1",
                    None,
                    None,
                    None,
                    Some(e),
                    settings.retraction_speed * 60.0,
                );
                st.retracted = true;
            }
            if travel > 1e-9 {
                st.format_move(
                    "G0",
                    Some(start.x),
                    Some(start.y),
                    None,
                    None,
                    settings.travel_speed * 60.0,
                );
                st.stats.estimated_time_s += travel / settings.travel_speed.max(1.0);
                st.observe(start, layer.z, &printer);
                st.x = start.x;
                st.y = start.y;
            }
            if st.retracted {
                let e = settings.retraction_length;
                st.format_move(
                    "G1",
                    None,
                    None,
                    None,
                    Some(e),
                    settings.retraction_speed * 60.0,
                );
                st.retracted = false;
            }
            let segments = path.segment_count();
            let per = if segments > 0 {
                volume / area / segments as f64
            } else {
                0.0
            };
            // Fractional E values are distributed so the path's total volume is
            // preserved even when the length varies with rounded coordinates.
            let mut emitted = 0.0;
            let mut last = path.points[0];
            for i in 1..=segments {
                let p = path.point_at(i);
                let seg_len = last.distance(p);
                let mut e = per;
                if i == segments {
                    let remainder = (volume / area) - emitted;
                    if remainder > 0.0 {
                        e = remainder;
                    }
                }
                emitted += e;
                st.format_move("G1", Some(p.x), Some(p.y), None, Some(e), speed * 60.0);
                st.stats.estimated_time_s += seg_len / speed;
                st.observe(p, layer.z, &printer);
                last = p;
            }
            let final_point = if path.closed {
                path.points[0]
            } else {
                path.points.last().copied().unwrap_or(start)
            };
            st.x = final_point.x;
            st.y = final_point.y;
            st.stats.path_length += length;
            st.stats.extrusion_volume += volume;
            st.stats.path_count += 1;
        }
        first_layer = false;
    }

    // Footer.
    if settings.retraction_length > 0.0 {
        st.format_move(
            "G1",
            None,
            None,
            None,
            Some(-settings.retraction_length),
            settings.retraction_speed * 60.0,
        );
    }
    st.line("M104 S0 ; hotend off");
    st.line("M140 S0 ; bed off");
    st.line("M107 ; fan off");
    st.line("G91 ; relative moves");
    let lift = (printer.build_z - st.last_layer_z - 0.5).clamp(0.0, 10.0);
    if lift > 0.01 {
        st.line(&format!("G1 Z{:.1} F{:.0}", lift, settings.z_speed * 60.0));
    }
    st.line("G90 ; absolute moves");
    st.line("M84 ; steppers off");
    st.stats.filament_length = st.stats.extrusion_volume / area;
    st.stats.filament_mass_g = st.stats.extrusion_volume * settings.filament_density / 1000.0;
    st.line(&format!(
        ";STATS:volume={:.3};filament={:.3};time={:.1}",
        st.stats.extrusion_volume, st.stats.filament_length, st.stats.estimated_time_s
    ));
    st.stats.line_count = st.out.lines().count();
    st.stats.bytes = st.out.len();
    WriteResult {
        gcode: st.out,
        stats: st.stats,
    }
}

/// Format a compact layer comment without touching the writer.
pub fn layer_comment(index: usize, z: f64) -> String {
    format!(";LAYER:{index} ;Z:{z:.3}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square_layer(z: f64, s: f64) -> LayerPaths {
        let mut l = LayerPaths::new(0, z);
        l.paths.push(Toolpath::new(
            vec![
                Vec2::new(10.0, 10.0),
                Vec2::new(10.0 + s, 10.0),
                Vec2::new(10.0 + s, 10.0 + s),
                Vec2::new(10.0, 10.0 + s),
            ],
            true,
            PathRole::Perimeter,
            0.45,
            z,
            40.0,
        ));
        l
    }

    #[test]
    fn writes_header_footer_and_moves() {
        let settings = GcodeSettings::default();
        let layers = vec![square_layer(0.2, 10.0), square_layer(0.4, 10.0)];
        let r = write_gcode(&layers, &settings);
        assert!(r.gcode.contains("G21"));
        assert!(r.gcode.contains("M83"));
        assert!(r.gcode.contains("G28"));
        assert!(r.gcode.contains(";LAYER:0"));
        assert!(r.gcode.contains("M84"));
        assert_eq!(r.stats.layer_count, 2);
        assert_eq!(r.stats.path_count, 2);
        assert!(r.stats.extrusion_volume > 0.0);
        assert!(r.stats.bounds.min.x >= 9.0);
        assert!(r.stats.bounds.max.x <= 21.0);
    }

    #[test]
    fn volume_override_is_used() {
        let settings = GcodeSettings::default();
        let mut layer = LayerPaths::new(0, 0.2);
        layer.paths.push(
            Toolpath::new(
                vec![Vec2::new(10.0, 10.0), Vec2::new(20.0, 10.0)],
                false,
                PathRole::SolidInfill,
                0.45,
                0.2,
                30.0,
            )
            .with_volume(12.5),
        );
        let r = write_gcode(&[layer], &settings);
        assert!((r.stats.extrusion_volume - 12.5).abs() < 1e-9);
        let expected = 12.5 / settings.filament_area();
        assert!((r.stats.filament_length - expected).abs() < 1e-9);
    }

    #[test]
    fn determinism() {
        let settings = GcodeSettings::default();
        let layers = vec![square_layer(0.2, 10.0), square_layer(0.4, 8.0)];
        let a = write_gcode(&layers, &settings);
        let b = write_gcode(&layers, &settings);
        assert_eq!(a.gcode, b.gcode);
        assert_eq!(a.stats, b.stats);
    }

    #[test]
    fn empty_layers_produce_valid_program() {
        let r = write_gcode(&[], &GcodeSettings::default());
        assert!(r.gcode.contains("G28"));
        assert_eq!(r.stats.path_count, 0);
        assert_eq!(r.stats.layer_count, 0);
    }

    #[test]
    fn invalid_paths_are_skipped() {
        let mut layer = LayerPaths::new(0, 0.2);
        layer.paths.push(Toolpath::new(
            vec![Vec2::new(f64::NAN, 0.0), Vec2::new(1.0, 0.0)],
            false,
            PathRole::Infill,
            0.4,
            0.2,
            30.0,
        ));
        layer.paths.push(Toolpath::new(
            vec![Vec2::new(1.0, 1.0), Vec2::new(1.0, 1.0)],
            false,
            PathRole::Infill,
            0.4,
            0.2,
            30.0,
        ));
        let r = write_gcode(&[layer], &GcodeSettings::default());
        assert_eq!(r.stats.skipped_paths, 2);
        assert_eq!(r.stats.path_count, 0);
    }

    #[test]
    fn out_of_bounds_is_counted() {
        let settings = GcodeSettings::default();
        let mut layer = LayerPaths::new(0, 0.2);
        layer.paths.push(Toolpath::new(
            vec![Vec2::new(500.0, 500.0), Vec2::new(510.0, 500.0)],
            false,
            PathRole::Infill,
            0.4,
            0.2,
            30.0,
        ));
        let r = write_gcode(&[layer], &settings);
        assert!(r.stats.out_of_bounds > 0);
    }

    #[test]
    fn settings_validation() {
        let mut s = GcodeSettings::default();
        s.validate().unwrap();
        s.nozzle_temp = 999.0;
        assert!(s.validate().is_err());
        let mut s = GcodeSettings::default();
        s.retraction_length = 99.0;
        assert!(s.validate().is_err());
    }

    #[test]
    fn roles_roundtrip() {
        for r in [
            PathRole::Skirt,
            PathRole::Brim,
            PathRole::Perimeter,
            PathRole::SolidInfill,
            PathRole::Infill,
            PathRole::Support,
            PathRole::Bridge,
        ] {
            assert_eq!(PathRole::parse(r.as_str()), Some(r));
        }
        assert_eq!(PathRole::parse("bogus"), None);
    }

    #[test]
    fn closed_path_exit_is_its_start() {
        let mut layer = LayerPaths::new(0, 0.2);
        layer.paths.push(Toolpath::new(
            vec![
                Vec2::new(20.0, 20.0),
                Vec2::new(30.0, 20.0),
                Vec2::new(30.0, 30.0),
                Vec2::new(20.0, 30.0),
            ],
            true,
            PathRole::Perimeter,
            0.45,
            0.2,
            40.0,
        ));
        // This path starts 2 mm from the closed path's start but far from its
        // last explicit vertex; the writer must not think a long travel is
        // required and must not add a second retraction.
        layer.paths.push(Toolpath::new(
            vec![Vec2::new(22.0, 20.0), Vec2::new(24.0, 20.0)],
            false,
            PathRole::Infill,
            0.45,
            0.2,
            40.0,
        ));
        let mut settings = GcodeSettings::default();
        settings.retract_threshold = 5.0;
        settings.retraction_length = 1.0;
        let r = write_gcode(&[layer], &settings);
        // One retraction before the first path and one in the footer; the
        // short travel between the closed path and its neighbour must not add
        // a third.
        let retracts = r.gcode.lines().filter(|l| l.starts_with("G1 E-")).count();
        assert_eq!(retracts, 2, "unexpected extra retraction\n{}", r.gcode);
    }

    #[test]
    fn closed_path_count() {
        let p = Toolpath::new(
            vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(1.0, 0.0),
                Vec2::new(1.0, 1.0),
            ],
            true,
            PathRole::Perimeter,
            0.4,
            0.2,
            30.0,
        );
        assert_eq!(p.segment_count(), 3);
        assert!((p.length() - (2.0 + 2f64.sqrt())).abs() < 1e-9);
    }
}
