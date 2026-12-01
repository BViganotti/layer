# Layer

**A local browser 3D-printing slicer and print simulator.**

Layer loads a mesh, repairs it, slices it into layers, generates perimeters,
infill and supports, writes G-code, parses that G-code back and simulates the
print. The workbench is an original, dependency-free Studio served only on
`127.0.0.1`, with the HTML/CSS/JS compiled into the binary.

![Layer Studio](e2e/studio-3d.png)

## What it does

- **Mesh input** — binary and ASCII STL, and OBJ (including negative face
  indices and polygon faces). Every parser has hard byte, triangle, line and
  coordinate limits.
- **Repair** — position welding, degenerate/duplicate face removal, consistent
  orientation, non-manifold fin removal, boundary-loop hole filling, and
  watertight/manifold reporting.
- **Placement** — uniform scale and X/Y/Z rotation applied before the model is
  centred on the bed and checked against the printer envelope.
- **Slicing** — plane/triangle intersection at layer mid-heights, directed
  segment stitching, nesting depth, holes, deterministic ordering, and a second
  exact arrangement cleanup pass.
- **Offsetting** — round joins, limited miters, exact scanline arrangement
  cleanup, hole handling, collapse detection and region re-nesting.
- **Infill** — lines, grids and a real 2D gyroid slice extracted with marching
  squares, all clipped to the layer region.
- **Supports and bridges** — downward-normal overhang detection, bridge
  classification from the supporting layer, sparse support columns clipped by
  the part, and anchored bridge paths.
- **G-code** — a documented Marlin-like subset, relative extrusion, retraction,
  fan/temperature control, five printer profiles, bounded parser and an
  acceleration-limited simulator with per-layer time/filament statistics.
- **Studio** — 3D software renderer, 2D layer inspector, toolpath animation,
  G-code inspector/search/download, live SSE progress, and token-protected
  HTTP API. No CDN, fonts, images or network access.
- **Determinism** — identical inputs produce byte-identical G-code and stable
  slice hashes on the same platform.

## Quick start

```sh
cargo run --release
```

The launcher starts the server on an ephemeral loopback port, prints an
authenticated URL, and opens the browser. No terminal interaction is required
after that. Use `--no-open` for headless runs; `--port` and `--token` exist for
tests.

Load an STL/OBJ, or press **Demo part**, then **Slice**. Choose a printer and a
material preset (PLA/PETG/ABS), rotate/scale the model, and set layer height,
walls, top/bottom solid layers, infill pattern/density/angle, supports,
skirt/brim, speeds and temperatures. The five profiles are Ender 3,
Prusa MK3S+, Voron 0.2, Bambu Lab X1 Carbon and Artillery Sidewinder X2.

## Library

Layer is a Cargo workspace. The crates can be used headlessly:

```rust
use layer::engine::{run_job, SliceSettings};
use layer::mesh::Mesh;

let job = run_job(Mesh::cube(20.0), SliceSettings::default())?;
println!("{} layers, {} g, {}",
    job.analysis.layer_count,
    job.analysis.filament_mass_g,
    job.analysis.time_hms());
std::fs::write("cube.gcode", &job.gcode)?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

For explicit progress:

```rust
let job = layer::engine::run_job_with_progress(mesh, settings, |pct, stage| {
    eprintln!("{pct}% {stage}");
})?;
```

## Workspace

```
layer/                   launcher + integration tests
crates/layer-geom        vectors, bounds, polygons, deterministic RNG/hash
crates/layer-mesh        STL/OBJ, repair, topology, volume, fixtures
crates/layer-slice       plane slicing, contours, winding offsets
crates/layer-fill        lines/grid/gyroid infill, supports, bridges
crates/layer-gcode       profiles, writer, parser, simulator
crates/layer-engine      validated settings and the full pipeline
crates/layer-studio      JSON, HTTP/SSE server, embedded assets
assets/                  original HTML/CSS/JS compiled into the binary
e2e/                     Playwright browser acceptance test
fuzz/                    deterministic malformed-input corpus
bench/                   std-only benchmark harness
examples/                meshes and profile presets
docs/                    architecture, G-code, API, profiles, testing
```

Architecture at a glance:

```
STL/OBJ -> weld/repair -> plane slice -> stitch/nest -> arrangement clean
        -> perimeter offsets -> infill / supports / bridges
        -> G-code writer -> parser -> simulator -> Studio JSON/SSE
```

## Verification

```sh
cargo build --release
cargo test
cargo test --release
cargo run --release -p layer-fuzz -- --count 10000
cargo run --release -p layer-bench
cargo build --release && python3 e2e/studio_e2e.py
```

The acceptance suite includes:

- 100 deterministic closed meshes sliced to closed, non-self-intersecting,
  correctly nested contours, with mean volume error below 0.1% and a 1% ceiling.
- Solid infill volume within 0.1% of the mesh volume for prisms.
- G-code round-trip: parsed extrusion stays inside the model bounds; supports
  only under overhangs and clipped by the part; bridges anchor on both sides.
- 1,000+ malformed mesh/G-code inputs rejected without a panic (the harness
  runs 2,000 cases and reports the count).
- Byte-identical G-code and slice hashes across runs.
- Playwright: load demo, slice, scrub layers, play, inspect G-code, download.

`FINAL_REPORT.md` records the measured LOC, commit count, test count, coverage,
benchmark output and known gaps.

## Design rules

- **Rust standard library only.** No crates, vendored code, CDNs, external
  fonts/images or runtime downloads. `Cargo.lock` contains only workspace
  members.
- **Soundness over speed.** Parsers have explicit limits; malformed input is an
  error, not a panic. Geometry never reports invented results.
- **Local only.** The HTTP server binds to `127.0.0.1`, validates `Host`,
  requires a 128-bit random token, uses a strict CSP, and never serves files
  from disk.
- **No CI/CD.** The project is verified locally. No `.github/workflows`.

## Limitations

Read [LIMITATIONS.md](LIMITATIONS.md) before trusting a print. Notable examples:
support columns are conservative rather than minimal; the simulator has no
junction-speed planning; offsetting has documented edge/event caps; and this is
a single-material FDM slicer, not a printer controller.

## License

MIT. See [LICENSE](LICENSE).
