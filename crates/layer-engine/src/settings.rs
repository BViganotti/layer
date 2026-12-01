//! Slicing and print settings shared by the pipeline, studio and tests.

use layer_fill::infill::InfillPattern;
use layer_gcode::profile::PrinterProfile;

/// All settings needed to turn a mesh into G-code.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SliceSettings {
    pub printer: PrinterProfile,
    pub layer_height: f64,
    pub first_layer_height: f64,
    pub line_width: f64,
    pub rotation_x_deg: f64,
    pub rotation_y_deg: f64,
    pub rotation_z_deg: f64,
    pub scale_percent: f64,
    pub wall_count: usize,
    pub top_layers: usize,
    pub bottom_layers: usize,
    pub infill_density: f64,
    pub infill_pattern: InfillPattern,
    pub infill_angle_deg: f64,
    pub support_enabled: bool,
    pub support_angle_deg: f64,
    pub support_density: f64,
    pub support_margin: f64,
    pub support_clearance: f64,
    pub bridge_max_span: f64,
    pub skirt_loops: usize,
    pub skirt_gap: f64,
    pub brim_width: f64,
    pub perimeter_speed: f64,
    pub infill_speed: f64,
    pub support_speed: f64,
    pub travel_speed: f64,
    pub first_layer_speed: f64,
    pub nozzle_temp: f64,
    pub bed_temp: f64,
    pub fan_percent: f64,
    pub retraction_length: f64,
    pub retraction_speed: f64,
    pub center_on_bed: bool,
    pub optimize_travel: bool,
    pub max_layers: usize,
}

impl Default for SliceSettings {
    fn default() -> Self {
        SliceSettings::for_printer(PrinterProfile::ENDER3)
    }
}

impl SliceSettings {
    pub fn for_printer(printer: PrinterProfile) -> SliceSettings {
        SliceSettings {
            printer,
            layer_height: 0.2,
            first_layer_height: 0.2,
            line_width: (printer.nozzle_diameter * 1.125).clamp(0.2, 2.0),
            rotation_x_deg: 0.0,
            rotation_y_deg: 0.0,
            rotation_z_deg: 0.0,
            scale_percent: 100.0,
            wall_count: 2,
            top_layers: 3,
            bottom_layers: 3,
            infill_density: 0.2,
            infill_pattern: InfillPattern::Lines,
            infill_angle_deg: 45.0,
            support_enabled: false,
            support_angle_deg: 50.0,
            support_density: 0.15,
            support_margin: 0.4,
            support_clearance: 0.2,
            bridge_max_span: 40.0,
            skirt_loops: 1,
            skirt_gap: 3.0,
            brim_width: 0.0,
            perimeter_speed: 45.0,
            infill_speed: 60.0,
            support_speed: 50.0,
            travel_speed: (printer.max_feedrate * 0.9).min(200.0),
            first_layer_speed: 20.0,
            nozzle_temp: printer.nozzle_temp,
            bed_temp: printer.bed_temp,
            fan_percent: printer.fan_percent,
            retraction_length: printer.retraction_length,
            retraction_speed: printer.retraction_speed,
            center_on_bed: true,
            optimize_travel: true,
            max_layers: 20_000,
        }
    }

    /// Line width actually used, clamped around the nozzle.
    pub fn effective_line_width(&self) -> f64 {
        let n = self.printer.nozzle_diameter;
        self.line_width.clamp(n * 0.8, n * 1.6)
    }

    /// Validate ranges. Returns a human readable reason on failure.
    pub fn validate(&self) -> Result<(), String> {
        self.printer.validate()?;
        if !(0.04..=1.2).contains(&self.layer_height) || !self.layer_height.is_finite() {
            return Err("layer height must be between 0.04 and 1.2 mm".into());
        }
        if !(0.04..=1.2).contains(&self.first_layer_height)
            || !self.first_layer_height.is_finite()
        {
            return Err("first layer height must be between 0.04 and 1.2 mm".into());
        }
        if !(0.1..=3.0).contains(&self.line_width) || !self.line_width.is_finite() {
            return Err("line width must be between 0.1 and 3 mm".into());
        }
        for (name, v) in [
            ("X rotation", self.rotation_x_deg),
            ("Y rotation", self.rotation_y_deg),
            ("Z rotation", self.rotation_z_deg),
        ] {
            if !v.is_finite() || v.abs() > 360.0 {
                return Err(format!("{name} must be between -360 and 360 degrees"));
            }
        }
        if !(10.0..=1000.0).contains(&self.scale_percent) || !self.scale_percent.is_finite() {
            return Err("scale must be between 10 and 1000 percent".into());
        }
        if self.wall_count > 8 {
            return Err("wall count must be at most 8".into());
        }
        if self.top_layers > 50 || self.bottom_layers > 50 {
            return Err("solid layer count must be at most 50".into());
        }
        if !(0.0..=1.0).contains(&self.infill_density) || !self.infill_density.is_finite() {
            return Err("infill density must be between 0 and 1".into());
        }
        if !self.infill_angle_deg.is_finite() || self.infill_angle_deg.abs() > 720.0 {
            return Err("infill angle must be finite".into());
        }
        if !(0.0..=90.0).contains(&self.support_angle_deg) {
            return Err("support angle must be between 0 and 90 degrees".into());
        }
        if !(0.0..=1.0).contains(&self.support_density) {
            return Err("support density must be between 0 and 1".into());
        }
        if !(0.0..=5.0).contains(&self.support_margin)
            || !(0.0..=2.0).contains(&self.support_clearance)
        {
            return Err("support margin or clearance out of range".into());
        }
        if !(1.0..=100.0).contains(&self.bridge_max_span) {
            return Err("bridge span must be between 1 and 100 mm".into());
        }
        if self.skirt_loops > 10 {
            return Err("skirt loops must be at most 10".into());
        }
        if !(0.0..=20.0).contains(&self.skirt_gap) || !(0.0..=20.0).contains(&self.brim_width) {
            return Err("skirt gap or brim width out of range".into());
        }
        for (name, v) in [
            ("perimeter speed", self.perimeter_speed),
            ("infill speed", self.infill_speed),
            ("support speed", self.support_speed),
            ("travel speed", self.travel_speed),
            ("first layer speed", self.first_layer_speed),
        ] {
            if !(1.0..=600.0).contains(&v) || !v.is_finite() {
                return Err(format!("{name} must be between 1 and 600 mm/s"));
            }
        }
        if !(0.0..=350.0).contains(&self.nozzle_temp) {
            return Err("nozzle temperature out of range".into());
        }
        if !(0.0..=150.0).contains(&self.bed_temp) {
            return Err("bed temperature out of range".into());
        }
        if !(0.0..=100.0).contains(&self.fan_percent) {
            return Err("fan percentage out of range".into());
        }
        if !(0.0..=20.0).contains(&self.retraction_length) {
            return Err("retraction length out of range".into());
        }
        if !(1.0..=200.0).contains(&self.retraction_speed) {
            return Err("retraction speed out of range".into());
        }
        if self.max_layers == 0 || self.max_layers > 50_000 {
            return Err("layer limit must be between 1 and 50000".into());
        }
        Ok(())
    }

    /// All f64 settings are finite (defensive entry point for the HTTP API).
    pub fn all_finite(&self) -> bool {
        self.layer_height.is_finite()
            && self.first_layer_height.is_finite()
            && self.line_width.is_finite()
            && self.rotation_x_deg.is_finite()
            && self.rotation_y_deg.is_finite()
            && self.rotation_z_deg.is_finite()
            && self.scale_percent.is_finite()
            && self.infill_density.is_finite()
            && self.infill_angle_deg.is_finite()
            && self.support_angle_deg.is_finite()
            && self.support_density.is_finite()
            && self.support_margin.is_finite()
            && self.support_clearance.is_finite()
            && self.bridge_max_span.is_finite()
            && self.skirt_gap.is_finite()
            && self.brim_width.is_finite()
            && self.perimeter_speed.is_finite()
            && self.infill_speed.is_finite()
            && self.support_speed.is_finite()
            && self.travel_speed.is_finite()
            && self.first_layer_speed.is_finite()
            && self.nozzle_temp.is_finite()
            && self.bed_temp.is_finite()
            && self.fan_percent.is_finite()
            && self.retraction_length.is_finite()
            && self.retraction_speed.is_finite()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid() {
        let s = SliceSettings::default();
        s.validate().unwrap();
        assert!(s.all_finite());
        assert!(!s.support_enabled);
        assert!((s.printer.build_x - 220.0).abs() < 1e-9);
    }

    #[test]
    fn all_five_printers_give_valid_settings() {
        for p in PrinterProfile::all() {
            let s = SliceSettings::for_printer(*p);
            s.validate().unwrap();
            assert!(s.line_width > p.nozzle_diameter * 0.8);
            assert!(s.travel_speed > 0.0);
        }
    }

    #[test]
    fn line_width_is_clamped() {
        let mut s = SliceSettings::default();
        s.line_width = 0.01;
        assert!((s.effective_line_width() - s.printer.nozzle_diameter * 0.8).abs() < 1e-9);
        s.line_width = 10.0;
        assert!((s.effective_line_width() - s.printer.nozzle_diameter * 1.6).abs() < 1e-9);
    }

    #[test]
    fn validation_rejects_bad_ranges() {
        let base = SliceSettings::default();
        let mut s = base;
        s.layer_height = 0.0;
        assert!(s.validate().is_err());
        let mut s = base;
        s.infill_density = 2.0;
        assert!(s.validate().is_err());
        let mut s = base;
        s.wall_count = 99;
        assert!(s.validate().is_err());
        let mut s = base;
        s.perimeter_speed = f64::NAN;
        assert!(s.validate().is_err());
        let mut s = base;
        s.skirt_gap = 100.0;
        assert!(s.validate().is_err());
        let mut s = base;
        s.max_layers = 0;
        assert!(s.validate().is_err());
    }

    #[test]
    fn transform_settings_validate() {
        let mut s = SliceSettings::default();
        assert_eq!(s.rotation_x_deg, 0.0);
        assert_eq!(s.scale_percent, 100.0);
        s.rotation_z_deg = 90.0;
        s.scale_percent = 50.0;
        s.validate().unwrap();
        s.rotation_x_deg = 400.0;
        assert!(s.validate().is_err());
        s.rotation_x_deg = 0.0;
        s.scale_percent = 5.0;
        assert!(s.validate().is_err());
        s.scale_percent = f64::NAN;
        assert!(s.validate().is_err());
    }

    #[test]
    fn finite_check() {
        let mut s = SliceSettings::default();
        s.infill_angle_deg = f64::INFINITY;
        assert!(!s.all_finite());
        let mut s = SliceSettings::default();
        s.nozzle_temp = f64::NAN;
        assert!(!s.all_finite());
    }

    #[test]
    fn pattern_and_speeds_survive_copy() {
        let mut s = SliceSettings::default();
        s.infill_pattern = InfillPattern::Gyroid;
        s.infill_density = 0.33;
        let t = s;
        assert_eq!(t.infill_pattern, InfillPattern::Gyroid);
        assert!((t.infill_density - 0.33).abs() < 1e-9);
    }
}
