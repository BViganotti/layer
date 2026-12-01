//! Regenerate the checked-in examples from the same primitives the tests and
//! Studio use. Deterministic, offline, standard library only.
//!
//!   cargo run --release -p layer-examples
//!   cargo run --release -p layer-examples -- /tmp/out

use layer_engine::{run_job, SliceSettings};
use layer_mesh::encode_stl_binary;
use layer_mesh::shapes::{demo_bracket, demo_knob};
use layer_mesh::Mesh;
use std::fs;
use std::path::{Path, PathBuf};

fn write_stl(dir: &Path, name: &str, mesh: &Mesh) -> std::io::Result<()> {
    let bytes = encode_stl_binary(mesh);
    fs::write(dir.join(name), bytes)?;
    println!("wrote {name} ({} triangles)", mesh.triangles.len());
    Ok(())
}

fn write_obj(dir: &Path, name: &str, mesh: &Mesh) -> std::io::Result<()> {
    let mut s = String::from("# Layer example mesh\n# units: millimetres\n");
    for v in &mesh.vertices {
        s.push_str(&format!("v {:.4} {:.4} {:.4}\n", v.x, v.y, v.z));
    }
    for t in &mesh.triangles {
        s.push_str(&format!("f {} {} {}\n", t[0] + 1, t[1] + 1, t[2] + 1));
    }
    fs::write(dir.join(name), s)?;
    println!("wrote {name} ({} triangles)", mesh.triangles.len());
    Ok(())
}

fn main() -> std::io::Result<()> {
    let root: PathBuf = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("examples"));
    let stl = root.join("stl");
    let obj = root.join("obj");
    let gcode = root.join("gcode");
    fs::create_dir_all(&stl)?;
    fs::create_dir_all(&obj)?;
    fs::create_dir_all(&gcode)?;

    let cube = Mesh::cube(20.0);
    let bracket = demo_bracket(30.0, 20.0, 30.0, 8.0);
    let knob = demo_knob(16.0, 30.0);
    let sphere = Mesh::sphere(15.0, 24, 32);
    let torus = Mesh::torus(18.0, 5.0, 32, 16);
    write_stl(&stl, "cube-20mm.stl", &cube)?;
    write_stl(&stl, "bracket-30mm.stl", &bracket)?;
    write_stl(&stl, "knob-30mm.stl", &knob)?;
    write_stl(&stl, "sphere-30mm.stl", &sphere)?;
    write_stl(&stl, "torus-36mm.stl", &torus)?;
    write_obj(&obj, "cube-20mm.obj", &cube)?;

    let mut settings = SliceSettings::default();
    settings.layer_height = 0.4;
    settings.first_layer_height = 0.4;
    settings.wall_count = 2;
    settings.top_layers = 2;
    settings.bottom_layers = 2;
    settings.infill_density = 0.2;
    settings.support_enabled = false;
    let job = run_job(Mesh::cube(20.0), settings).expect("example cube job");
    fs::write(gcode.join("cube-20mm.gcode"), &job.gcode)?;
    println!(
        "wrote cube-20mm.gcode ({} layers, {} bytes, hash {:016x})",
        job.analysis.layer_count,
        job.gcode.len(),
        job.analysis.gcode_hash
    );
    Ok(())
}
