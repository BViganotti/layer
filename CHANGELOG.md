# Changelog

All notable changes to Layer are recorded here. The project follows semantic
versioning once a 1.0 release exists; before that, the minor version tracks the
milestone set.

## 0.1.0 — 2026-12-01

The first complete local slicer and simulator milestone.

### Added

- Cargo workspace with seven library crates and a launcher binary, using only
  the Rust standard library.
- STL binary/ASCII and OBJ loaders with hard byte, triangle, vertex, line,
  polygon-arity and coordinate limits; binary STL export.
- Mesh topology: welded indices, edge-use maps, boundary loops, watertight and
  manifold predicates, signed volume and surface area.
- Repair pipeline: welding, degenerate and duplicate face removal, consistent
  orientation, non-manifold fin removal, boundary loop filling, compaction and
  a deterministic repair report.
- Parametric fixtures: box, cube, cylinder, sphere, torus, pyramid, tetrahedron,
  open box, demo knob, L bracket, calibration stack and seeded random
  primitives.
- Plane slicing at layer mid-heights with active-triangle sweep, robust
  on-plane handling, directed stitching, endpoint welding, self-intersection
  cleanup, nesting depth and canonical contour ordering.
- Winding polygon offsetting with round joins, limited miters, exact scanline
  arrangement cleanup, positive-fill collapse removal and erosion validation.
- Lines, grid and marching-squares gyroid infill clipped to the region.
- Overhang facet detection, bridge classification, support columns and anchored
  bridge paths.
- Five printer profiles and three material presets, with a material selector in
  the Studio.
- Deterministic G-code writer for a documented Marlin-like subset with relative
  extrusion, retraction, per-role comments, temperatures, fan, skirts and brims.
- Bounded G-code parser with checksums, absolute/relative modes, units, offsets,
  dwell, temperature/fan state and warnings for unknown commands.
- Acceleration-limited print simulator with per-layer time, filament, volume,
  mass, extrusion-only bounds and build-volume checks.
- Pipeline from repair through simulation with area-balanced solid-fill flow,
  top/bottom solid layers, deterministic nearest-neighbour travel ordering,
  rotation/uniform scale placement, deterministic hashes and progress callbacks.
- Loopback HTTP/1.1 + SSE Studio with an embedded original UI, random token,
  cookie authentication, strict CSP, request limits and async slice jobs.
- Software 3D renderer, 2D layer rasterizer, toolpath animation, G-code inspector
  and download, live progress and print report cards.
- Deterministic malformed-input fuzz harness; 2,000 cases, 1,000+ clean errors,
  zero panics in the acceptance run.
- Std-only benchmark harness for mesh loading, volume, slicing, offsetting,
  infill, G-code and the full pipeline.
- Project acceptance tests: 100 meshes, volume conservation, G-code bounds,
  support/bridge rules, determinism, profiles, malformed input, Studio HTTP flow
  and a Playwright browser end-to-end test.
- Documentation: README, architecture, G-code subset, HTTP API, profiles,
  testing/determinism guides, limitations and final report.

### Verification

- 260 Rust tests pass in debug and release.
- The 100-mesh acceptance run sliced 5,511 layers with mean volume error
  0.0349% and maximum 0.3425% at 0.25 mm layers.
- Solid infill extrusion volume is within 0.1% of the mesh volume for prisms.
- The 2,000-case malformed mesh/G-code corpus rejected 1,762 cases and had zero
  panics; the 10,000-case runner also passed with zero panics. The malformed JSON
  corpus rejected 1,999 of 2,000 bodies with zero panics.
- Playwright passes the complete Studio flow: demo, slice, scrub, playback,
  G-code inspection, mesh export and download.
- Line coverage is 87.66% (`cargo llvm-cov`), region coverage 89.03%.
- The repository has 103 commits at this report, all built and tested locally.
- Reproducible benchmark numbers are in `docs/BENCHMARKS.md`; coverage details
  and gaps are in `docs/COVERAGE.md`.

### Known limitations

See [LIMITATIONS.md](LIMITATIONS.md). The main ones are conservative supports,
no junction-speed planning in the simulator, bounded offset event/edge counts,
single material, no arcs in the G-code subset and no physical printer control.
