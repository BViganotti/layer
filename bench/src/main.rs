//! Benchmark harness for Layer. It measures real work with `std::time` and
//! prints the raw numbers; nothing here is fabricated or hard-coded.
//!
//! Run with:
//!   cargo run --release -p layer-bench
//!   cargo run --release -p layer-bench -- --quick
//!   cargo run --release -p layer-bench -- --full

use layer_engine::{run_job, SliceSettings};
use layer_fill::infill::{generate_infill, InfillParams, InfillPattern};
use layer_gcode::parser::parse_gcode;
use layer_gcode::profile::PrinterProfile;
use layer_gcode::sim::{simulate, SimOptions};
use layer_gcode::writer::{write_gcode, GcodeSettings, LayerPaths, PathRole, Toolpath};
use layer_geom::vec::Vec2;
use layer_mesh::{encode_stl_binary, load_mesh, Mesh};
use layer_slice::contour::make_contours;
use layer_slice::offset::{offset_contours, OffsetOptions};
use layer_slice::plane::{slice_uniform, SlicedModel};
use std::hint::black_box;
use std::time::{Duration, Instant};

struct Row {
    name: String,
    iterations: usize,
    total: Duration,
    units: f64,
    unit_name: &'static str,
}

fn measure<F: FnMut()>(
    rows: &mut Vec<Row>,
    name: &str,
    iterations: usize,
    units: f64,
    unit_name: &'static str,
    mut f: F,
) {
    // Warm up once so allocator and branch prediction settle.
    f();
    let start = Instant::now();
    for _ in 0..iterations {
        f();
    }
    let total = start.elapsed();
    rows.push(Row {
        name: name.to_string(),
        iterations,
        total,
        units,
        unit_name,
    });
}

fn square_contours(size: f64) -> Vec<layer_slice::Contour> {
    make_contours(
        &[vec![
            Vec2::new(0.0, 0.0),
            Vec2::new(size, 0.0),
            Vec2::new(size, size),
            Vec2::new(0.0, size),
        ]],
        1e-9,
    )
}

fn circle_contours(radius: f64, segments: usize) -> Vec<layer_slice::Contour> {
    let mut pts = Vec::with_capacity(segments);
    for i in 0..segments {
        let a = i as f64 / segments as f64 * std::f64::consts::TAU;
        pts.push(Vec2::new(a.cos() * radius, a.sin() * radius));
    }
    make_contours(&[pts], 1e-9)
}

fn summary(model: &SlicedModel) -> (usize, f64) {
    (model.layer_count(), model.volume())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let quick = args.iter().any(|a| a == "--quick");
    let full = args.iter().any(|a| a == "--full");
    let base_iters = if quick {
        1
    } else if full {
        12
    } else {
        4
    };
    println!("Layer benchmarks");
    println!("==================");
    println!(
        "profile: {}  layers: {}  build: {:?}",
        "release recommended",
        if quick {
            "quick"
        } else if full {
            "full"
        } else {
            "default"
        },
        std::env::consts::ARCH
    );
    let mut rows: Vec<Row> = Vec::new();

    // ------------------------------------------------------------------ mesh
    let cube = Mesh::cube(20.0);
    let sphere = Mesh::sphere(15.0, 64, 96);
    let torus = Mesh::torus(18.0, 5.0, 64, 32);
    let cube_stl = encode_stl_binary(&cube);
    let sphere_stl = encode_stl_binary(&sphere);
    let cube_tris = cube.triangles.len();
    measure(
        &mut rows,
        "load binary STL (20mm cube, 12 tris)",
        base_iters * 20,
        cube_stl.len() as f64,
        "bytes",
        || {
            let m = load_mesh(black_box(&cube_stl)).unwrap().0;
            black_box(m.triangle_count());
        },
    );
    measure(
        &mut rows,
        "load binary STL (sphere, 12k tris)",
        base_iters.max(1),
        sphere_stl.len() as f64,
        "bytes",
        || {
            let m = load_mesh(black_box(&sphere_stl)).unwrap().0;
            black_box(m.triangle_count());
        },
    );
    measure(
        &mut rows,
        "mesh volume (sphere)",
        base_iters * 20,
        sphere.triangles.len() as f64,
        "triangles",
        || {
            black_box(black_box(&sphere).volume());
        },
    );

    // --------------------------------------------------------------- slicing
    let cube_clone = cube.clone();
    measure(
        &mut rows,
        "slice cube @0.2mm (100 layers)",
        base_iters.max(1),
        cube_tris as f64,
        "triangles",
        || {
            let m = slice_uniform(black_box(&cube_clone), 0.2).unwrap();
            black_box(summary(&m));
        },
    );
    let torus_clone = torus.clone();
    measure(
        &mut rows,
        "slice torus @0.3mm (kernel-heavy)",
        base_iters.max(1),
        torus.triangles.len() as f64,
        "triangles",
        || {
            let m = slice_uniform(black_box(&torus_clone), 0.3).unwrap();
            black_box(summary(&m));
        },
    );

    // --------------------------------------------------------------- offsets
    let square = square_contours(20.0);
    let circle = circle_contours(15.0, 512);
    let opts = OffsetOptions::default();
    measure(
        &mut rows,
        "offset square +1mm",
        base_iters * 40,
        4.0,
        "vertices",
        || {
            let r = offset_contours(black_box(&square), 1.0, &opts);
            black_box(r.contours.len());
        },
    );
    measure(
        &mut rows,
        "offset 512-gon -0.4mm",
        base_iters * 10,
        512.0,
        "vertices",
        || {
            let r = offset_contours(black_box(&circle), -0.4, &opts);
            black_box(r.contours.len());
        },
    );

    // ----------------------------------------------------------------- infill
    let region = square_contours(50.0);
    let params = InfillParams {
        pattern: InfillPattern::Lines,
        density: 0.2,
        line_width: 0.45,
        angle_deg: 45.0,
        layer_index: 0,
        alternate: true,
        layer_height: 0.2,
        z: 0.1,
        max_paths: 50_000,
        min_segment: 0.05,
    };
    measure(
        &mut rows,
        "lines infill 50x50 @20%",
        base_iters * 10,
        2500.0,
        "mm^2",
        || {
            let r = generate_infill(black_box(&region), params);
            black_box(r.total_length);
        },
    );
    let gy = InfillParams {
        pattern: InfillPattern::Gyroid,
        ..params
    };
    measure(
        &mut rows,
        "gyroid infill 50x50",
        base_iters * 2,
        2500.0,
        "mm^2",
        || {
            let r = generate_infill(black_box(&region), gy);
            black_box(r.paths.len());
        },
    );

    // ----------------------------------------------------------------- gcode
    let settings = GcodeSettings::default();
    let layers: Vec<LayerPaths> = (0..200)
        .map(|i| {
            let xx = 20.0 + (i % 40) as f64 * 2.0;
            let mut lp = LayerPaths::new(i, (i + 1) as f64 * 0.2);
            lp.paths.push(Toolpath::new(
                vec![
                    Vec2::new(xx, 20.0),
                    Vec2::new(xx + 30.0, 20.0),
                    Vec2::new(xx + 30.0, 60.0),
                    Vec2::new(xx, 60.0),
                ],
                true,
                PathRole::Perimeter,
                0.45,
                0.2,
                45.0,
            ));
            lp.paths.push(Toolpath::new(
                vec![Vec2::new(20.0, 70.0), Vec2::new(180.0, 70.0)],
                false,
                PathRole::Infill,
                0.45,
                0.2,
                60.0,
            ));
            lp
        })
        .collect();
    let written = write_gcode(&layers, &settings);
    measure(
        &mut rows,
        "write G-code (200 layers, 400 paths)",
        base_iters,
        written.stats.bytes as f64,
        "bytes",
        || {
            let w = write_gcode(black_box(&layers), &settings);
            black_box(w.stats.line_count);
        },
    );
    let gcode = written.gcode.clone();
    measure(
        &mut rows,
        "parse G-code (200 layers)",
        base_iters,
        gcode.len() as f64,
        "bytes",
        || {
            let p = parse_gcode(black_box(&gcode)).unwrap();
            black_box(p.moves.len());
        },
    );
    let program = parse_gcode(&gcode).unwrap();
    measure(
        &mut rows,
        "simulate parsed G-code",
        base_iters,
        program.moves.len() as f64,
        "moves",
        || {
            let s = simulate(
                black_box(&program),
                SimOptions::for_printer(PrinterProfile::ENDER3),
            );
            black_box(s.total_time_s);
        },
    );

    // ---------------------------------------------------------- full pipeline
    let mut s = SliceSettings::default();
    s.layer_height = 0.2;
    s.first_layer_height = 0.2;
    measure(
        &mut rows,
        "full job cube 20mm (repair->gcode->sim)",
        base_iters.max(1),
        cube_tris as f64,
        "triangles",
        || {
            let job = run_job(black_box(Mesh::cube(20.0)), s).unwrap();
            black_box(job.analysis.gcode_hash);
        },
    );
    let mut s2 = SliceSettings::default();
    s2.layer_height = 0.25;
    s2.first_layer_height = 0.25;
    s2.infill_pattern = InfillPattern::Gyroid;
    s2.infill_density = 0.15;
    let sphere_small = Mesh::sphere(15.0, 40, 56);
    measure(
        &mut rows,
        "full job sphere 15mm (gyroid, 0.25mm)",
        base_iters.max(1),
        sphere_small.triangles.len() as f64,
        "triangles",
        || {
            let job = run_job(black_box(sphere_small.clone()), s2).unwrap();
            black_box(job.analysis.gcode_hash);
        },
    );

    // ---------------------------------------------------------------- report
    println!();
    println!(
        "{:<46} {:>7} {:>12} {:>12} {:>14}",
        "benchmark", "iters", "total ms", "per op ms", "throughput"
    );
    println!("{}", "-".repeat(96));
    for r in rows {
        let per_op = r.total.as_secs_f64() / r.iterations as f64;
        let throughput = if per_op > 0.0 { r.units / per_op } else { 0.0 };
        let unit = if r.unit_name == "bytes" {
            format!("{:.2} MB/s", throughput / (1024.0 * 1024.0))
        } else if r.unit_name == "mm^2" {
            format!("{:.1} mm²/s", throughput)
        } else if r.unit_name == "moves" || r.unit_name == "triangles" || r.unit_name == "vertices"
        {
            format!("{:.0} {}/s", throughput, r.unit_name)
        } else {
            format!("{throughput:.1} {}/s", r.unit_name)
        };
        println!(
            "{:<46} {:>7} {:>12.3} {:>12.4} {:>14}",
            r.name,
            r.iterations,
            r.total.as_secs_f64() * 1000.0,
            per_op * 1000.0,
            unit
        );
    }
    println!();
    println!("All numbers come from this run on this machine; no benchmark data is stored.");
}
