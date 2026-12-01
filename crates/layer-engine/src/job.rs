//! The slicing pipeline: repair, slice, offset, fill, support, G-code and
//! simulation. This is the single entry point used by the Studio and tests.

use crate::settings::SliceSettings;
use layer_fill::infill::{generate_infill, InfillParams, InfillPattern};
use layer_fill::support::{generate_supports, OverhangParams, SupportParams, SupportPlan};
use layer_gcode::parser::{parse_gcode, Program};
use layer_gcode::profile::PrinterProfile;
use layer_gcode::sim::{simulate_for_printer, Simulation};
use layer_gcode::writer::{write_gcode, GcodeSettings, LayerPaths, PathRole, Toolpath};
use layer_geom::vec::{Vec2, Vec3};
use layer_geom::{fnv1a, Aabb};
use layer_mesh::repair::{repair, RepairOptions, RepairReport};
use layer_mesh::Mesh;
use layer_slice::offset::{offset_contours, OffsetOptions};
use layer_slice::plane::{slice_mesh, SliceError, SliceParams, SlicedModel};
use layer_slice::Contour;
use std::time::Instant;

/// A failure that prevents producing a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobError {
    InvalidSettings(String),
    EmptyMesh,
    DoesNotFit(String),
    Slice(SliceError),
    GcodeParse(String),
    Internal(String),
}

impl std::fmt::Display for JobError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            JobError::InvalidSettings(s) => write!(f, "invalid settings: {s}"),
            JobError::EmptyMesh => write!(f, "mesh contains no triangles"),
            JobError::DoesNotFit(s) => write!(f, "model does not fit the build volume: {s}"),
            JobError::Slice(e) => write!(f, "slice failed: {e}"),
            JobError::GcodeParse(s) => write!(f, "generated G-code did not parse: {s}"),
            JobError::Internal(s) => write!(f, "internal error: {s}"),
        }
    }
}

impl std::error::Error for JobError {}

impl From<SliceError> for JobError {
    fn from(e: SliceError) -> Self {
        JobError::Slice(e)
    }
}

/// Mesh facts recorded before and after repair.
#[derive(Debug, Clone, PartialEq)]
pub struct MeshStats {
    pub input_vertices: usize,
    pub input_triangles: usize,
    pub vertices: usize,
    pub triangles: usize,
    pub watertight: bool,
    pub manifold: bool,
    pub volume: f64,
    pub surface_area: f64,
    pub bounds: Aabb,
    pub repair: RepairReport,
}

/// Per-layer job data. 2D contours live in `model.layers`; this holds the
/// ordered extrusion paths handed to the writer.
#[derive(Debug, Clone, PartialEq)]
pub struct JobLayer {
    pub index: usize,
    pub z: f64,
    pub z_bottom: f64,
    pub z_top: f64,
    pub solid: bool,
    pub area: f64,
    pub paths: Vec<Toolpath>,
    pub perimeter_length: f64,
    pub infill_length: f64,
    pub support_length: f64,
    pub bridge_length: f64,
}

impl JobLayer {
    pub fn path_count(&self) -> usize {
        self.paths.len()
    }

    pub fn total_length(&self) -> f64 {
        self.paths.iter().map(|p| p.length()).sum()
    }

    pub fn extrusion_volume(&self) -> f64 {
        self.paths.iter().map(|p| p.material_volume()).sum()
    }
}

/// Aggregate analysis used by the Studio and the final report.
#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    pub layer_count: usize,
    pub height_mm: f64,
    pub mesh_volume: f64,
    pub slice_volume: f64,
    pub extrusion_volume: f64,
    /// Percent difference between mesh volume and slice volume.
    pub volume_error_pct: f64,
    /// Percent difference between extrusion volume and slice volume.
    pub extrusion_error_pct: f64,
    pub surface_area: f64,
    pub filament_length: f64,
    pub filament_mass_g: f64,
    pub estimated_time_s: f64,
    pub extrusion_time_s: f64,
    pub travel_time_s: f64,
    pub travel_length: f64,
    pub extrusion_path_length: f64,
    pub path_count: usize,
    pub perimeter_length: f64,
    pub infill_length: f64,
    pub support_length: f64,
    pub bridge_count: usize,
    pub support_volume: f64,
    pub gcode_bytes: usize,
    pub gcode_lines: usize,
    pub gcode_hash: u64,
    pub slice_hash: u64,
    pub out_of_bounds: usize,
    pub bounds: Aabb,
    pub watertight: bool,
    pub manifold: bool,
    pub first_layer_time_s: f64,
    pub longest_layer_time_s: f64,
}

impl Analysis {
    pub fn time_hms(&self) -> String {
        let total = self.estimated_time_s.max(0.0).round() as u64;
        format!(
            "{}:{:02}:{:02}",
            total / 3600,
            (total / 60) % 60,
            total % 60
        )
    }

    pub fn layer_time_hms(&self, seconds: f64) -> String {
        let total = seconds.max(0.0).round() as u64;
        format!(
            "{}:{:02}:{:02}",
            total / 3600,
            (total / 60) % 60,
            total % 60
        )
    }
}

/// Wall-clock measurements for one job (not part of any output hash).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct JobTiming {
    pub total_ms: u64,
    pub repair_slice_ms: u64,
    pub fill_ms: u64,
    pub gcode_ms: u64,
    pub parse_simulate_ms: u64,
}

/// A complete slicing job.
#[derive(Debug, Clone)]
pub struct SliceJob {
    pub settings: SliceSettings,
    pub mesh: Mesh,
    pub mesh_stats: MeshStats,
    pub model: SlicedModel,
    pub layers: Vec<JobLayer>,
    pub supports: SupportPlan,
    pub gcode: String,
    pub program: Program,
    pub simulation: Simulation,
    pub analysis: Analysis,
    pub warnings: Vec<String>,
    pub timing: JobTiming,
}

impl SliceJob {
    pub fn layer_count(&self) -> usize {
        self.model.layers.len()
    }

    pub fn layer(&self, index: usize) -> Option<&JobLayer> {
        self.layers.get(index)
    }

    pub fn summary_line(&self) -> String {
        format!(
            "{} layers, {:.1} cm^3, {:.1} g, {}",
            self.analysis.layer_count,
            self.analysis.extrusion_volume / 1000.0,
            self.analysis.filament_mass_g,
            self.analysis.time_hms()
        )
    }
}

fn push_warning(list: &mut Vec<String>, msg: String) {
    if list.len() < 100 {
        list.push(msg);
    }
}

/// Run the whole pipeline on a mesh.
pub fn run_job(mesh: Mesh, settings: SliceSettings) -> Result<SliceJob, JobError> {
    run_job_inner(mesh, settings, |_, _| {})
}

/// Run the pipeline with a progress callback. Progress is 0..=100 with a short
/// human readable stage name; it is advisory and never affects the output.
pub fn run_job_with_progress<F: FnMut(u8, &str)>(
    mesh: Mesh,
    settings: SliceSettings,
    progress: F,
) -> Result<SliceJob, JobError> {
    run_job_inner(mesh, settings, progress)
}

fn run_job_inner<F: FnMut(u8, &str)>(
    mut mesh: Mesh,
    settings: SliceSettings,
    mut progress: F,
) -> Result<SliceJob, JobError> {
    let start = Instant::now();
    progress(1, "validating settings");
    settings.validate().map_err(JobError::InvalidSettings)?;
    if !settings.all_finite() {
        return Err(JobError::InvalidSettings("non-finite setting".into()));
    }
    if mesh.triangles.is_empty() || mesh.vertices.is_empty() {
        return Err(JobError::EmptyMesh);
    }
    let input_vertices = mesh.vertices.len();
    let input_triangles = mesh.triangles.len();
    let repair_report = repair(&mut mesh, RepairOptions::default());
    if mesh.triangles.is_empty() {
        return Err(JobError::EmptyMesh);
    }
    progress(10, "mesh repaired");
    let mut warnings = Vec::new();
    for w in &repair_report.warnings {
        push_warning(&mut warnings, w.clone());
    }

    // User transform: uniform scale, then X/Y/Z rotations. Translation to the
    // bed happens afterwards so the transformed bounds are what must fit.
    if (settings.scale_percent - 100.0).abs() > 1e-9 {
        mesh.scale_uniform(settings.scale_percent / 100.0);
    }
    if settings.rotation_x_deg.abs() > 1e-9 {
        mesh.rotate_x(settings.rotation_x_deg.to_radians());
    }
    if settings.rotation_y_deg.abs() > 1e-9 {
        mesh.rotate_y(settings.rotation_y_deg.to_radians());
    }
    if settings.rotation_z_deg.abs() > 1e-9 {
        mesh.rotate_z(settings.rotation_z_deg.to_radians());
    }

    // Position the model: XY centre on the bed when requested, Z min at zero.
    let raw = mesh.bounds();
    if raw.is_empty() {
        return Err(JobError::EmptyMesh);
    }
    let build = [
        settings.printer.build_x,
        settings.printer.build_y,
        settings.printer.build_z,
    ];
    let margin = 0.5
        + settings.brim_width.max(0.0)
        + if settings.skirt_loops > 0 {
            settings.skirt_gap + settings.skirt_loops as f64 * settings.effective_line_width()
        } else {
            0.0
        };
    let (dx, dy) = if settings.center_on_bed {
        (
            build[0] * 0.5 - (raw.min.x + raw.max.x) * 0.5,
            build[1] * 0.5 - (raw.min.y + raw.max.y) * 0.5,
        )
    } else {
        let dx = if raw.min.x < margin {
            margin - raw.min.x
        } else {
            0.0
        };
        let dy = if raw.min.y < margin {
            margin - raw.min.y
        } else {
            0.0
        };
        (dx, dy)
    };
    let dz = -raw.min.z;
    mesh.translate(Vec3::new(dx, dy, dz));
    let placed = mesh.bounds();
    if placed.min.x < -1e-6
        || placed.min.y < -1e-6
        || placed.max.x > build[0] + 1e-6
        || placed.max.y > build[1] + 1e-6
        || placed.max.z > build[2] + 1e-6
    {
        return Err(JobError::DoesNotFit(format!(
            "model {:.1}x{:.1}x{:.1} mm, printer {:.1}x{:.1}x{:.1} mm",
            placed.size().x,
            placed.size().y,
            placed.size().z,
            build[0],
            build[1],
            build[2]
        )));
    }

    // Slice.
    let slice_params = SliceParams {
        layer_height: settings.layer_height,
        first_layer_height: settings.first_layer_height,
        max_layers: settings.max_layers,
        tolerance: 1e-6,
        min_contour_area: 1e-6,
    };
    let model = slice_mesh(&mesh, slice_params)?;
    progress(30, "mesh sliced");
    if model.layers.is_empty() {
        return Err(JobError::Slice(SliceError::NoLayers));
    }
    if model.open_chains > 0 {
        push_warning(
            &mut warnings,
            format!(
                "{} open slice chains were discarded; the mesh may not be watertight",
                model.open_chains
            ),
        );
    }
    if model.dropped_contours > 0 {
        push_warning(
            &mut warnings,
            format!("{} tiny contours were discarded", model.dropped_contours),
        );
    }
    let repair_slice_ms = start.elapsed().as_millis() as u64;
    let fill_start = Instant::now();

    let support_params = SupportParams {
        enabled: settings.support_enabled,
        overhang: OverhangParams {
            max_angle_deg: settings.support_angle_deg,
            min_area: 0.05,
            bed_epsilon: 1e-4,
        },
        density: settings.support_density,
        line_width: settings.effective_line_width(),
        margin: settings.support_margin,
        z_clearance: settings.support_clearance,
        max_bridge_span: settings.bridge_max_span,
        min_bridge_span: 1.0,
        x_clearance: settings.effective_line_width().max(0.4),
        max_paths_per_layer: 20_000,
    };
    let supports = generate_supports(&mesh, &model, support_params);
    for w in &supports.warnings {
        push_warning(&mut warnings, w.clone());
    }

    let width = settings.effective_line_width();
    let opts = OffsetOptions {
        tolerance: 1e-6,
        min_area: 1e-6,
        ..Default::default()
    };
    let n_layers = model.layers.len();
    let mut job_layers: Vec<JobLayer> = Vec::with_capacity(n_layers);
    for (index, layer) in model.layers.iter().enumerate() {
        let height = (layer.z_top - layer.z_bottom).max(1e-6);
        let solid = index < settings.bottom_layers || index + settings.top_layers >= n_layers;
        let mut paths: Vec<Toolpath> = Vec::new();
        let mut perimeter_length = 0.0;
        let mut infill_length = 0.0;
        let mut support_length = 0.0;
        let mut bridge_length = 0.0;
        let area: f64 = layer.contours.iter().map(|c| c.signed_area()).sum();

        // Bed adhesion on the first layer.
        if index == 0 && !layer.contours.is_empty() {
            let base = if settings.brim_width > 0.0 {
                settings.brim_width + settings.skirt_gap.max(0.0)
            } else {
                settings.skirt_gap.max(0.0)
            };
            if settings.brim_width > 0.0 {
                let loops = (settings.brim_width / width).floor().max(1.0) as usize;
                for i in 0..loops.min(24) {
                    let outset = width * (0.5 + i as f64);
                    if outset > settings.brim_width + 1e-9 {
                        break;
                    }
                    let brim = offset_contours(&layer.contours, outset, &opts);
                    for c in brim.contours {
                        if c.points.len() >= 3 {
                            paths.push(Toolpath::new(
                                c.points,
                                true,
                                PathRole::Brim,
                                width,
                                height,
                                settings.first_layer_speed,
                            ));
                        }
                    }
                }
            }
            for i in 0..settings.skirt_loops {
                let outset = base + width * (0.5 + i as f64);
                let skirt = offset_contours(&layer.contours, outset, &opts);
                for c in skirt.contours {
                    if c.points.len() >= 3 {
                        paths.push(Toolpath::new(
                            c.points,
                            true,
                            PathRole::Skirt,
                            width,
                            height,
                            settings.first_layer_speed,
                        ));
                    }
                }
            }
        }

        // Perimeters, outwards to inwards.
        for wall in 0..settings.wall_count {
            let inset = width * (0.5 + wall as f64);
            let offset = offset_contours(&layer.contours, -inset, &opts);
            if offset.contours.is_empty() && wall == 0 {
                // Thin feature: print the original boundary as a single wall
                // rather than dropping the layer.
                for c in &layer.contours {
                    if c.points.len() >= 3 {
                        let len = c.perimeter.max(0.0);
                        perimeter_length += len;
                        paths.push(Toolpath::new(
                            c.points.clone(),
                            true,
                            PathRole::Perimeter,
                            width,
                            height,
                            settings.perimeter_speed,
                        ));
                    }
                }
                break;
            }
            for c in &offset.contours {
                if c.points.len() >= 3 {
                    perimeter_length += c.perimeter;
                    paths.push(Toolpath::new(
                        c.points.clone(),
                        true,
                        PathRole::Perimeter,
                        width,
                        height,
                        settings.perimeter_speed,
                    ));
                }
            }
        }

        // Interior region and infill.
        let interior = if settings.wall_count == 0 {
            layer.contours.clone()
        } else {
            let inset = width * settings.wall_count as f64;
            offset_contours(&layer.contours, -inset, &opts).contours
        };
        let interior_area: f64 = interior.iter().map(|c| c.signed_area()).sum();
        if interior_area > 1e-6 {
            let solid_fill = solid || settings.infill_density >= 0.999;
            let params = InfillParams {
                pattern: if solid_fill {
                    InfillPattern::Lines
                } else {
                    settings.infill_pattern
                },
                density: if solid_fill {
                    1.0
                } else {
                    settings.infill_density
                },
                line_width: width,
                angle_deg: settings.infill_angle_deg,
                layer_index: index,
                alternate: true,
                layer_height: height,
                z: layer.z,
                max_paths: 100_000,
                min_segment: 0.05,
            };
            let infill = generate_infill(&interior, params);
            if infill.truncated {
                push_warning(&mut warnings, format!("infill truncated on layer {index}"));
            }
            let total_len: f64 = infill.paths.iter().map(|p| p.length()).sum();
            let target_volume = if solid_fill {
                interior_area.max(0.0) * height
            } else {
                0.0
            };
            for p in &infill.paths {
                if p.points.len() < 2 {
                    continue;
                }
                let mut tp = Toolpath::new(
                    p.points.clone(),
                    p.closed,
                    if solid_fill {
                        PathRole::SolidInfill
                    } else {
                        PathRole::Infill
                    },
                    width,
                    height,
                    settings.infill_speed,
                );
                if solid_fill && total_len > 1e-9 {
                    let v = target_volume * (p.length() / total_len);
                    tp = tp.with_volume(v);
                }
                infill_length += p.length();
                paths.push(tp);
            }
        }

        // Supports and bridges.
        if settings.support_enabled {
            if let Some(sl) = supports.layers.iter().find(|l| l.layer_index == index) {
                for p in &sl.paths {
                    if p.len() < 2 {
                        continue;
                    }
                    support_length += p[0].distance(p[1]);
                    paths.push(Toolpath::new(
                        p.clone(),
                        false,
                        PathRole::Support,
                        width,
                        height,
                        settings.support_speed,
                    ));
                }
            }
            for b in supports.bridges.iter().filter(|b| b.layer_index == index) {
                if b.points.len() < 2 {
                    continue;
                }
                bridge_length += b.points[0].distance(b.points[1]);
                paths.push(Toolpath::new(
                    b.points.clone(),
                    false,
                    PathRole::Bridge,
                    width,
                    height,
                    settings.infill_speed.min(30.0).max(5.0),
                ));
            }
        }

        let pct = 35 + ((50.0 * index as f64 / n_layers.max(1) as f64) as u8).min(50);
        progress(pct, "generating toolpaths");
        if settings.optimize_travel && paths.len() > 1 {
            paths = order_paths(paths, Vec2::ZERO);
        }
        job_layers.push(JobLayer {
            index,
            z: layer.z_top,
            z_bottom: layer.z_bottom,
            z_top: layer.z_top,
            solid,
            area,
            paths,
            perimeter_length,
            infill_length,
            support_length,
            bridge_length,
        });
    }
    let fill_ms = fill_start.elapsed().as_millis() as u64;
    progress(85, "toolpaths complete");

    let gcode_start = Instant::now();
    let mut gcode_settings = GcodeSettings::new(settings.printer);
    gcode_settings.nozzle_temp = settings.nozzle_temp;
    gcode_settings.bed_temp = settings.bed_temp;
    gcode_settings.fan_percent = settings.fan_percent;
    gcode_settings.travel_speed = settings.travel_speed;
    gcode_settings.first_layer_speed = settings.first_layer_speed;
    gcode_settings.retraction_length = settings.retraction_length;
    gcode_settings.retraction_speed = settings.retraction_speed;
    gcode_settings.filament_diameter = settings.printer.filament_diameter;
    let layer_paths: Vec<LayerPaths> = job_layers
        .iter()
        .map(|l| LayerPaths {
            index: l.index,
            z: l.z,
            paths: l.paths.clone(),
        })
        .collect();
    let written = write_gcode(&layer_paths, &gcode_settings);
    let gcode_ms = gcode_start.elapsed().as_millis() as u64;
    progress(92, "G-code written");
    for _ in 0..written.stats.out_of_bounds.min(1) {
        push_warning(
            &mut warnings,
            format!(
                "{} toolpath points are outside the printer build volume",
                written.stats.out_of_bounds
            ),
        );
    }

    let parse_start = Instant::now();
    let program = parse_gcode(&written.gcode).map_err(|e| JobError::GcodeParse(e.to_string()))?;
    let simulation = simulate_for_printer(&program, settings.printer, 1.24);
    let parse_simulate_ms = parse_start.elapsed().as_millis() as u64;
    for w in &simulation.warnings {
        push_warning(&mut warnings, w.clone());
    }
    if simulation.out_of_bounds > 0 {
        push_warning(
            &mut warnings,
            format!(
                "{} moves fall outside the build volume; check placement and brim/skirt",
                simulation.out_of_bounds
            ),
        );
    }
    if written.stats.filament_length > 1e-6 {
        let diff = (simulation.filament_length - written.stats.filament_length).abs()
            / written.stats.filament_length;
        if diff > 0.02 {
            push_warning(
                &mut warnings,
                format!(
                    "G-code round-trip filament differs by {:.1}% ({:.3} vs {:.3} mm)",
                    diff * 100.0,
                    simulation.filament_length,
                    written.stats.filament_length
                ),
            );
        }
    }
    if simulation.layer_count() > n_layers {
        push_warning(
            &mut warnings,
            format!(
                "parsed G-code has {} extrusion heights but the model has {} layers",
                simulation.layer_count(),
                n_layers
            ),
        );
    }

    let mesh_volume = mesh.volume();
    let slice_volume = model.volume();
    let volume_error_pct = if mesh_volume > 1e-9 {
        ((slice_volume - mesh_volume).abs() / mesh_volume) * 100.0
    } else {
        0.0
    };
    if volume_error_pct > 1.0 {
        push_warning(
            &mut warnings,
            format!("slice volume differs from mesh volume by {volume_error_pct:.2}%"),
        );
    }
    let extrusion_volume = job_layers.iter().map(|l| l.extrusion_volume()).sum::<f64>();
    let extrusion_error_pct = if slice_volume > 1e-9 {
        ((extrusion_volume - slice_volume).abs() / slice_volume) * 100.0
    } else {
        0.0
    };
    let path_count: usize = job_layers.iter().map(|l| l.paths.len()).sum();
    let perimeter_length = job_layers.iter().map(|l| l.perimeter_length).sum();
    let infill_length = job_layers.iter().map(|l| l.infill_length).sum();
    let support_length = job_layers.iter().map(|l| l.support_length).sum();
    let bridge_count = supports.bridges.len();
    let gcode_hash = fnv1a(written.gcode.as_bytes());
    let slice_hash = hash_slices(&model);
    let first_layer_time_s = simulation.layers.first().map(|l| l.time_s).unwrap_or(0.0);
    let longest_layer_time_s = simulation
        .layers
        .iter()
        .map(|l| l.time_s)
        .fold(0.0, f64::max);
    let height_mm = model.layers.last().map(|l| l.z_top).unwrap_or(0.0);

    let analysis = Analysis {
        layer_count: n_layers,
        height_mm,
        mesh_volume,
        slice_volume,
        extrusion_volume,
        volume_error_pct,
        extrusion_error_pct,
        surface_area: mesh.surface_area(),
        filament_length: simulation.filament_length,
        filament_mass_g: simulation.mass_g,
        estimated_time_s: simulation.total_time_s,
        extrusion_time_s: simulation.extrusion_time_s,
        travel_time_s: simulation.travel_time_s,
        travel_length: simulation.travel_length,
        extrusion_path_length: simulation.extrusion_length,
        path_count,
        perimeter_length,
        infill_length,
        support_length,
        bridge_count,
        support_volume: supports.support_volume,
        gcode_bytes: written.gcode.len(),
        gcode_lines: written.stats.line_count,
        gcode_hash,
        slice_hash,
        out_of_bounds: written.stats.out_of_bounds.max(simulation.out_of_bounds),
        bounds: simulation.extrusion_bounds,
        watertight: mesh.is_watertight(),
        manifold: mesh.is_manifold(),
        first_layer_time_s,
        longest_layer_time_s,
    };
    let mesh_stats = MeshStats {
        input_vertices,
        input_triangles,
        vertices: mesh.vertices.len(),
        triangles: mesh.triangles.len(),
        watertight: mesh.is_watertight(),
        manifold: mesh.is_manifold(),
        volume: mesh.volume(),
        surface_area: mesh.surface_area(),
        bounds: mesh.bounds(),
        repair: repair_report,
    };
    let total_ms = start.elapsed().as_millis() as u64;
    progress(100, "print simulated");
    Ok(SliceJob {
        settings,
        mesh,
        mesh_stats,
        model,
        layers: job_layers,
        supports,
        gcode: written.gcode,
        program,
        simulation,
        analysis,
        warnings,
        timing: JobTiming {
            total_ms,
            repair_slice_ms,
            fill_ms,
            gcode_ms,
            parse_simulate_ms,
        },
    })
}

/// Order paths within each role group by a greedy nearest-neighbour walk.
/// This reduces travel without mixing print roles (skirts stay first, supports
/// stay after the part). A candidate order is accepted only when its measured
/// travel cost is lower than the generation order, so optimization can never
/// make travel worse. Ties keep the generation order.
fn order_paths(paths: Vec<Toolpath>, start: Vec2) -> Vec<Toolpath> {
    if paths.len() > 1500 {
        return paths;
    }
    const ROLES: [PathRole; 7] = [
        PathRole::Skirt,
        PathRole::Brim,
        PathRole::Perimeter,
        PathRole::SolidInfill,
        PathRole::Infill,
        PathRole::Support,
        PathRole::Bridge,
    ];
    let mut groups: Vec<Vec<Toolpath>> = Vec::with_capacity(ROLES.len());
    for role in ROLES {
        let mut group: Vec<Toolpath> = Vec::new();
        for p in &paths {
            if p.role == role {
                group.push(p.clone());
            }
        }
        groups.push(group);
    }
    let mut out = Vec::with_capacity(paths.len());
    let mut pos = start;
    for group in groups {
        if group.is_empty() {
            continue;
        }
        let (original_cost, original_end) = group_travel(&group, pos);
        let (candidate, candidate_cost, candidate_end) = nearest_order(group.clone(), pos);
        if candidate_cost + 1e-9 < original_cost {
            pos = candidate_end;
            out.extend(candidate);
        } else {
            pos = original_end;
            out.extend(group);
        }
    }
    out
}

fn path_entry(p: &Toolpath) -> Vec2 {
    p.points[0]
}

fn path_exit(p: &Toolpath) -> Vec2 {
    if p.closed {
        p.points[0]
    } else {
        *p.points.last().unwrap_or(&p.points[0])
    }
}

fn group_travel(paths: &[Toolpath], mut pos: Vec2) -> (f64, Vec2) {
    let mut cost = 0.0;
    for p in paths {
        cost += pos.distance(path_entry(p));
        pos = path_exit(p);
    }
    (cost, pos)
}

fn nearest_order(mut remaining: Vec<Toolpath>, mut pos: Vec2) -> (Vec<Toolpath>, f64, Vec2) {
    let mut out = Vec::with_capacity(remaining.len());
    let mut cost = 0.0;
    while !remaining.is_empty() {
        let mut best = 0usize;
        let mut best_entry = f64::INFINITY;
        let mut reverse = false;
        for (i, p) in remaining.iter().enumerate() {
            let first = p.points[0];
            let last = *p.points.last().unwrap_or(&first);
            let candidates = if p.closed {
                [(first, first, false), (last, last, true)]
            } else {
                [(first, last, false), (last, first, true)]
            };
            for (entry, _exit, rev) in candidates {
                let d = pos.distance(entry);
                if d < best_entry - 1e-12 {
                    best_entry = d;
                    best = i;
                    reverse = rev;
                }
            }
        }
        let mut p = remaining.remove(best);
        if reverse && p.points.len() > 1 {
            p.points.reverse();
        }
        cost += pos.distance(path_entry(&p));
        pos = path_exit(&p);
        out.push(p);
    }
    (out, cost, pos)
}

fn hash_slices(model: &SlicedModel) -> u64 {
    let mut bytes: Vec<u8> = Vec::with_capacity(64 * 1024);
    for layer in &model.layers {
        bytes.extend_from_slice(&layer.z_bottom.to_bits().to_le_bytes());
        bytes.extend_from_slice(&layer.z_top.to_bits().to_le_bytes());
        for c in &layer.contours {
            bytes.extend_from_slice(&(c.points.len() as u32).to_le_bytes());
            for p in &c.points {
                bytes.extend_from_slice(&p.x.to_bits().to_le_bytes());
                bytes.extend_from_slice(&p.y.to_bits().to_le_bytes());
            }
        }
    }
    fnv1a(&bytes)
}

/// Convenience for tests and benchmarks: slice with settings for a printer.
pub fn slice_with_printer(mesh: Mesh, printer: PrinterProfile) -> Result<SliceJob, JobError> {
    run_job(mesh, SliceSettings::for_printer(printer))
}

/// Layer contours as a flat list for JSON/UI helpers.
pub fn layer_contours(model: &SlicedModel, index: usize) -> Vec<&Contour> {
    model
        .layers
        .get(index)
        .map(|l| l.contours.iter().collect())
        .unwrap_or_default()
}

/// Total area of a layer.
pub fn layer_area(model: &SlicedModel, index: usize) -> f64 {
    model.layers.get(index).map(|l| l.area()).unwrap_or(0.0)
}

/// Convenience point conversion for callers that only have a Vec3.
pub fn project(p: Vec3) -> Vec2 {
    p.xy()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube_job(mut settings: SliceSettings) -> SliceJob {
        settings.center_on_bed = true;
        run_job(Mesh::cube(20.0), settings).unwrap()
    }

    #[test]
    fn cube_end_to_end() {
        let job = cube_job(SliceSettings::default());
        assert!(job.layer_count() > 90, "{}", job.layer_count());
        assert!(job.analysis.watertight);
        assert!((job.analysis.mesh_volume - 8000.0).abs() < 1e-6);
        assert!(
            job.analysis.volume_error_pct < 0.1,
            "{}",
            job.analysis.volume_error_pct
        );
        assert!(job.analysis.path_count > 0);
        assert!(job.analysis.gcode_bytes > 1000);
        assert!(job.analysis.estimated_time_s > 10.0);
        assert!(job.analysis.estimated_time_s < 20_000.0);
        assert!(!job.gcode.is_empty());
        assert_eq!(job.simulation.out_of_bounds, 0);
        assert!(job.warnings.iter().all(|w| !w.contains("internal")));
        assert!(job.analysis.bounds.max.x <= 220.0);
        assert!(job.analysis.bounds.min.x >= 0.0);
        for l in &job.layers {
            assert!(!l.paths.is_empty(), "layer {} has no paths", l.index);
            assert!(l.extrusion_volume() > 0.0);
            for p in &l.paths {
                assert!(p.points.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
            }
        }
    }

    #[test]
    fn deterministic_output_hash() {
        let a = cube_job(SliceSettings::default());
        let b = cube_job(SliceSettings::default());
        assert_eq!(a.analysis.gcode_hash, b.analysis.gcode_hash);
        assert_eq!(a.analysis.slice_hash, b.analysis.slice_hash);
        assert_eq!(a.gcode, b.gcode);
    }

    #[test]
    fn solid_infill_conserves_volume() {
        let mut s = SliceSettings::default();
        s.wall_count = 0;
        s.top_layers = 0;
        s.bottom_layers = 0;
        s.infill_density = 1.0;
        s.infill_pattern = InfillPattern::Lines;
        s.skirt_loops = 0;
        s.support_enabled = false;
        let job = cube_job(s);
        assert!(
            job.analysis.volume_error_pct < 0.1,
            "{}",
            job.analysis.volume_error_pct
        );
        assert!(
            job.analysis.extrusion_error_pct < 0.1,
            "extrusion {} slice {} error {}",
            job.analysis.extrusion_volume,
            job.analysis.slice_volume,
            job.analysis.extrusion_error_pct
        );
    }

    #[test]
    fn supports_and_bridges_end_to_end() {
        let mesh = layer_mesh::shapes::demo_bracket(30.0, 20.0, 30.0, 8.0);
        let mut s = SliceSettings::default();
        s.support_enabled = true;
        s.support_angle_deg = 55.0;
        s.layer_height = 0.3;
        s.first_layer_height = 0.3;
        s.infill_density = 0.15;
        let job = run_job(mesh, s).unwrap();
        assert!(job.analysis.support_length > 0.0);
        assert!(job.gcode.contains(";TYPE:SUPPORT"));
        assert!(job.analysis.support_volume > 0.0);
        assert_eq!(job.analysis.out_of_bounds, 0);
    }

    #[test]
    fn skirt_and_brim_on_first_layer() {
        let mut s = SliceSettings::default();
        s.skirt_loops = 2;
        s.brim_width = 3.0;
        s.layer_height = 0.4;
        s.first_layer_height = 0.4;
        let job = cube_job(s);
        let first = &job.layers[0];
        assert!(first.paths.iter().any(|p| p.role == PathRole::Skirt));
        assert!(first.paths.iter().any(|p| p.role == PathRole::Brim));
        for l in &job.layers[1..] {
            assert!(!l.paths.iter().any(|p| p.role == PathRole::Skirt));
        }
    }

    #[test]
    fn negative_mesh_is_centered() {
        let mut mesh = Mesh::cube(10.0);
        mesh.translate(Vec3::new(-50.0, -50.0, -10.0));
        let mut s = SliceSettings::default();
        s.layer_height = 0.5;
        s.first_layer_height = 0.5;
        let job = run_job(mesh, s).unwrap();
        assert!(job.mesh_stats.bounds.min.x > 0.0);
        assert!(job.mesh_stats.bounds.min.z.abs() < 1e-9);
        assert!((job.analysis.bounds.max.z - 10.0).abs() < 0.6);
    }

    #[test]
    fn too_large_model_is_rejected() {
        let mut s = SliceSettings::for_printer(PrinterProfile::VORON_02);
        s.layer_height = 0.5;
        let e = run_job(Mesh::cube(300.0), s).unwrap_err();
        assert!(matches!(e, JobError::DoesNotFit(_)));
    }

    #[test]
    fn transforms_are_applied_before_placement() {
        let mut s = SliceSettings::default();
        s.layer_height = 0.4;
        s.first_layer_height = 0.4;
        s.rotation_z_deg = 90.0;
        s.scale_percent = 50.0;
        let mut boxed = Mesh::box_mesh(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 8.0));
        let original_volume = boxed.volume();
        boxed.rotate_z(90.0f64.to_radians());
        boxed.scale_uniform(0.5);
        let expected = boxed.volume();
        let job = run_job(
            Mesh::box_mesh(Vec3::new(0.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 8.0)),
            s,
        )
        .unwrap();
        assert!((job.analysis.mesh_volume - expected).abs() < 1e-6);
        assert!((job.analysis.mesh_volume - original_volume / 8.0).abs() < 1e-6);
        let size = job.mesh_stats.bounds.size();
        assert!((size.x - 5.0).abs() < 1e-6, "{size:?}");
        assert!((size.y - 10.0).abs() < 1e-6, "{size:?}");
        assert!((size.z - 4.0).abs() < 1e-6, "{size:?}");
        assert_eq!(job.analysis.out_of_bounds, 0);
    }

    #[test]
    fn scaled_up_model_must_fit() {
        let mut s = SliceSettings::for_printer(PrinterProfile::VORON_02);
        s.scale_percent = 400.0;
        let e = run_job(Mesh::cube(60.0), s).unwrap_err();
        assert!(matches!(e, JobError::DoesNotFit(_)));
    }

    #[test]
    fn invalid_settings_are_rejected() {
        let mut s = SliceSettings::default();
        s.layer_height = -1.0;
        let e = run_job(Mesh::cube(10.0), s).unwrap_err();
        assert!(matches!(e, JobError::InvalidSettings(_)));
    }

    #[test]
    fn empty_mesh_is_rejected() {
        let e = run_job(Mesh::default(), SliceSettings::default()).unwrap_err();
        assert_eq!(e, JobError::EmptyMesh);
    }

    #[test]
    fn open_mesh_is_repaired_and_sliced() {
        let mut s = SliceSettings::default();
        s.layer_height = 0.5;
        let job = run_job(Mesh::open_box(10.0), s).unwrap();
        assert!(job.mesh_stats.repair.filled_holes > 0);
        assert!(job.mesh_stats.watertight);
        assert!(job.layer_count() > 0);
    }

    #[test]
    fn torus_has_holes_without_infill_in_hole() {
        let torus = Mesh::torus(12.0, 3.0, 40, 20);
        let mut s = SliceSettings::default();
        s.layer_height = 0.4;
        s.first_layer_height = 0.4;
        s.wall_count = 1;
        s.infill_density = 0.2;
        let job = run_job(torus, s).unwrap();
        let mid = &job.model.layers[job.model.layers.len() / 2];
        assert!(mid.contours.iter().any(|c| c.is_hole()));
        // No infill in the hole: sample path midpoints against the part.
        for l in &job.layers {
            let model_layer = &job.model.layers[l.index];
            for p in &l.paths {
                if p.role == PathRole::Infill {
                    let mid = p.points[0].lerp(p.points[p.points.len() - 1], 0.5);
                    assert!(model_layer.contains_point(mid), "infill escapes the part");
                }
            }
        }
    }

    #[test]
    fn gyroid_job_runs() {
        let mut s = SliceSettings::default();
        s.infill_pattern = InfillPattern::Gyroid;
        s.infill_density = 0.15;
        s.layer_height = 0.4;
        s.first_layer_height = 0.4;
        s.top_layers = 1;
        s.bottom_layers = 1;
        let job = cube_job(s);
        assert!(job.analysis.infill_length > 0.0);
        assert_eq!(job.analysis.out_of_bounds, 0);
    }

    #[test]
    fn travel_ordering_does_not_cost_travel() {
        let mut base = SliceSettings::default();
        base.layer_height = 0.4;
        base.first_layer_height = 0.4;
        base.infill_density = 0.25;
        base.skirt_loops = 1;
        base.optimize_travel = false;
        let a = run_job(Mesh::cube(20.0), base).unwrap();
        base.optimize_travel = true;
        let b = run_job(Mesh::cube(20.0), base).unwrap();
        assert_eq!(a.analysis.path_count, b.analysis.path_count);
        assert!((a.analysis.extrusion_volume - b.analysis.extrusion_volume).abs() < 1e-9);
        assert!(
            b.analysis.travel_length <= a.analysis.travel_length + 1e-6,
            "ordered {} vs unordered {}",
            b.analysis.travel_length,
            a.analysis.travel_length
        );
        assert_eq!(a.analysis.slice_hash, b.analysis.slice_hash);
        assert_ne!(a.analysis.gcode_hash, b.analysis.gcode_hash);
    }

    #[test]
    fn gcode_roundtrip_filament_matches() {
        let job = cube_job(SliceSettings::default());
        assert!(job.analysis.filament_length > 0.0);
        let p = parse_gcode(&job.gcode).unwrap();
        let rel =
            (p.extruded_length - job.analysis.filament_length).abs() / job.analysis.filament_length;
        assert!(rel < 0.02, "relative {rel}");
    }

    #[test]
    fn all_profiles_run_a_small_cube() {
        for printer in PrinterProfile::all() {
            let mut s = SliceSettings::for_printer(*printer);
            s.layer_height = 0.4;
            s.first_layer_height = 0.4;
            s.top_layers = 1;
            s.bottom_layers = 1;
            s.wall_count = 1;
            s.skirt_loops = 0;
            let job = run_job(Mesh::cube(10.0), s).unwrap();
            assert_eq!(job.analysis.out_of_bounds, 0);
            assert!(job.analysis.estimated_time_s > 0.0);
        }
    }
}
