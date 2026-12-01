//! End-to-end pipeline acceptance checks shared by the project report.

use layer::engine::{run_job, SliceSettings};
use layer::gcode::profile::PrinterProfile;
use layer::mesh::Mesh;

#[test]
fn profile_estimates_are_plausible() {
    use layer::gcode::profile::PrinterProfile;
    use layer::engine::{run_job, SliceSettings};
    for p in PrinterProfile::all() {
        let mut s = SliceSettings::for_printer(*p);
        s.layer_height = 0.3;
        s.first_layer_height = 0.3;
        s.top_layers = 2;
        s.bottom_layers = 2;
        s.wall_count = 2;
        s.skirt_loops = 0;
        let job = run_job(Mesh::cube(15.0), s).unwrap();
        assert_eq!(job.analysis.out_of_bounds, 0, "{}", p.id);
        assert!(job.analysis.estimated_time_s > 30.0);
        assert!(job.analysis.estimated_time_s < 20_000.0);
        assert!(job.analysis.filament_mass_g > 0.1);
        assert!(job.analysis.filament_mass_g < 200.0);
        assert!(job.analysis.gcode_bytes > 1000);
        assert!(job.analysis.volume_error_pct < 0.1, "{}", p.id);
    }
}

