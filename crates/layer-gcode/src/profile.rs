//! Documented printer and material profiles.
//!
//! These are conservative, plausible machine envelopes used for validation,
//! default speeds and simulation limits. Layer never downloads a profile.

/// A printer envelope and default process values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrinterProfile {
    pub id: &'static str,
    pub name: &'static str,
    pub build_x: f64,
    pub build_y: f64,
    pub build_z: f64,
    pub nozzle_diameter: f64,
    pub filament_diameter: f64,
    pub max_feedrate: f64,
    pub max_accel: f64,
    pub max_z_feedrate: f64,
    pub retraction_length: f64,
    pub retraction_speed: f64,
    pub nozzle_temp: f64,
    pub bed_temp: f64,
    pub fan_percent: f64,
}

impl PrinterProfile {
    pub const ENDER3: PrinterProfile = PrinterProfile {
        id: "ender3",
        name: "Creality Ender 3",
        build_x: 220.0,
        build_y: 220.0,
        build_z: 250.0,
        nozzle_diameter: 0.4,
        filament_diameter: 1.75,
        max_feedrate: 150.0,
        max_accel: 500.0,
        max_z_feedrate: 10.0,
        retraction_length: 5.0,
        retraction_speed: 45.0,
        nozzle_temp: 200.0,
        bed_temp: 60.0,
        fan_percent: 100.0,
    };

    pub const PRUSA_MK3S: PrinterProfile = PrinterProfile {
        id: "prusa-mk3s",
        name: "Original Prusa i3 MK3S+",
        build_x: 250.0,
        build_y: 210.0,
        build_z: 210.0,
        nozzle_diameter: 0.4,
        filament_diameter: 1.75,
        max_feedrate: 200.0,
        max_accel: 1250.0,
        max_z_feedrate: 12.0,
        retraction_length: 0.8,
        retraction_speed: 35.0,
        nozzle_temp: 215.0,
        bed_temp: 60.0,
        fan_percent: 100.0,
    };

    pub const VORON_02: PrinterProfile = PrinterProfile {
        id: "voron-0.2",
        name: "Voron 0.2",
        build_x: 120.0,
        build_y: 120.0,
        build_z: 120.0,
        nozzle_diameter: 0.4,
        filament_diameter: 1.75,
        max_feedrate: 300.0,
        max_accel: 3000.0,
        max_z_feedrate: 15.0,
        retraction_length: 0.4,
        retraction_speed: 30.0,
        nozzle_temp: 240.0,
        bed_temp: 100.0,
        fan_percent: 80.0,
    };

    pub const BAMBU_X1C: PrinterProfile = PrinterProfile {
        id: "bambu-x1c",
        name: "Bambu Lab X1 Carbon",
        build_x: 256.0,
        build_y: 256.0,
        build_z: 256.0,
        nozzle_diameter: 0.4,
        filament_diameter: 1.75,
        max_feedrate: 500.0,
        max_accel: 10_000.0,
        max_z_feedrate: 20.0,
        retraction_length: 0.8,
        retraction_speed: 35.0,
        nozzle_temp: 220.0,
        bed_temp: 65.0,
        fan_percent: 100.0,
    };

    pub const SIDEWINDER_X2: PrinterProfile = PrinterProfile {
        id: "sidewinder-x2",
        name: "Artillery Sidewinder X2",
        build_x: 300.0,
        build_y: 300.0,
        build_z: 400.0,
        nozzle_diameter: 0.4,
        filament_diameter: 1.75,
        max_feedrate: 150.0,
        max_accel: 1000.0,
        max_z_feedrate: 10.0,
        retraction_length: 5.0,
        retraction_speed: 45.0,
        nozzle_temp: 210.0,
        bed_temp: 70.0,
        fan_percent: 100.0,
    };

    pub fn all() -> &'static [PrinterProfile] {
        &[
            PrinterProfile::ENDER3,
            PrinterProfile::PRUSA_MK3S,
            PrinterProfile::VORON_02,
            PrinterProfile::BAMBU_X1C,
            PrinterProfile::SIDEWINDER_X2,
        ]
    }

    pub fn get(id: &str) -> Option<PrinterProfile> {
        let id = id.to_ascii_lowercase();
        PrinterProfile::all()
            .iter()
            .copied()
            .find(|p| p.id == id || p.name.to_ascii_lowercase() == id)
    }

    /// Reject profiles with impossible geometry or motion limits.
    pub fn validate(&self) -> Result<(), String> {
        if !(20.0..=2000.0).contains(&self.build_x)
            || !(20.0..=2000.0).contains(&self.build_y)
            || !(20.0..=2000.0).contains(&self.build_z)
        {
            return Err(format!("{}: build volume out of range", self.id));
        }
        if !(0.1..=1.5).contains(&self.nozzle_diameter) {
            return Err(format!("{}: nozzle diameter out of range", self.id));
        }
        if !(1.0..=5.0).contains(&self.filament_diameter) {
            return Err(format!("{}: filament diameter out of range", self.id));
        }
        if !(10.0..=2000.0).contains(&self.max_feedrate) {
            return Err(format!("{}: max feedrate out of range", self.id));
        }
        if !(50.0..=100_000.0).contains(&self.max_accel) {
            return Err(format!("{}: acceleration out of range", self.id));
        }
        if !(0.0..=350.0).contains(&self.nozzle_temp)
            || !(0.0..=150.0).contains(&self.bed_temp)
        {
            return Err(format!("{}: temperature out of range", self.id));
        }
        Ok(())
    }

    pub fn build_volume(&self) -> [f64; 3] {
        [self.build_x, self.build_y, self.build_z]
    }

    pub fn filament_area(&self) -> f64 {
        filament_area(self.filament_diameter)
    }
}

/// Cross-sectional area of a round filament in mm^2.
pub fn filament_area(diameter: f64) -> f64 {
    if !diameter.is_finite() || diameter <= 0.0 {
        return 0.0;
    }
    std::f64::consts::PI * (diameter * 0.5) * (diameter * 0.5)
}

/// A material preset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialProfile {
    pub id: &'static str,
    pub name: &'static str,
    pub nozzle_temp: f64,
    pub bed_temp: f64,
    pub fan_percent: f64,
    /// Bulk density in g/cm^3.
    pub density: f64,
    pub max_volumetric_speed: f64,
}

impl MaterialProfile {
    pub const PLA: MaterialProfile = MaterialProfile {
        id: "pla",
        name: "PLA",
        nozzle_temp: 210.0,
        bed_temp: 60.0,
        fan_percent: 100.0,
        density: 1.24,
        max_volumetric_speed: 15.0,
    };

    pub const PETG: MaterialProfile = MaterialProfile {
        id: "petg",
        name: "PETG",
        nozzle_temp: 240.0,
        bed_temp: 80.0,
        fan_percent: 50.0,
        density: 1.27,
        max_volumetric_speed: 10.0,
    };

    pub const ABS: MaterialProfile = MaterialProfile {
        id: "abs",
        name: "ABS",
        nozzle_temp: 250.0,
        bed_temp: 100.0,
        fan_percent: 20.0,
        density: 1.04,
        max_volumetric_speed: 11.0,
    };

    pub fn all() -> &'static [MaterialProfile] {
        &[MaterialProfile::PLA, MaterialProfile::PETG, MaterialProfile::ABS]
    }

    pub fn get(id: &str) -> Option<MaterialProfile> {
        let id = id.to_ascii_lowercase();
        MaterialProfile::all()
            .iter()
            .copied()
            .find(|m| m.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn five_profiles_are_valid() {
        let all = PrinterProfile::all();
        assert_eq!(all.len(), 5);
        for p in all {
            p.validate().unwrap();
            assert!(p.build_x >= 100.0);
            assert!(p.max_feedrate > 50.0);
            let a = p.filament_area();
            assert!((a - 2.405).abs() < 0.01, "{} area {a}", p.id);
        }
    }

    #[test]
    fn lookup_is_case_insensitive() {
        assert_eq!(
            PrinterProfile::get("ENDER3").map(|p| p.id),
            Some("ender3")
        );
        assert_eq!(
            PrinterProfile::get("voron-0.2").map(|p| p.id),
            Some("voron-0.2")
        );
        assert!(PrinterProfile::get("unknown").is_none());
    }

    #[test]
    fn profile_ids_are_unique() {
        let mut ids: Vec<&str> = PrinterProfile::all().iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 5);
    }

    #[test]
    fn invalid_profiles_are_rejected() {
        let mut p = PrinterProfile::ENDER3;
        p.build_x = 0.0;
        assert!(p.validate().is_err());
        let mut p = PrinterProfile::ENDER3;
        p.nozzle_diameter = 5.0;
        assert!(p.validate().is_err());
        let mut p = PrinterProfile::ENDER3;
        p.max_accel = 0.0;
        assert!(p.validate().is_err());
    }

    #[test]
    fn material_profiles() {
        assert_eq!(MaterialProfile::all().len(), 3);
        for m in MaterialProfile::all() {
            assert!(m.density > 0.5);
            assert!(m.nozzle_temp > 150.0);
        }
        assert_eq!(MaterialProfile::get("PETG").unwrap().id, "petg");
    }

    #[test]
    fn filament_area_edges() {
        assert_eq!(filament_area(0.0), 0.0);
        assert_eq!(filament_area(-1.0), 0.0);
        assert_eq!(filament_area(f64::NAN), 0.0);
    }
}
