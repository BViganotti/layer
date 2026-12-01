# Layer — Implementation Plan

Status: ready for one-shot implementation.

## Mission

Layer is a local browser 3D-printing slicer and print simulator: load a mesh,
repair it, slice it into layers, generate perimeters and infill, add supports,
emit G-code, and simulate the print. It is a real CAM toolchain, not a viewer.

No database, no CRDT, no crash analysis, no observability, no CLI product.

## Product shape

- `layer-mesh`: STL/OBJ loading, repair, topology, volume and bounds.
- `layer-slice`: plane intersection, contour stitching, polygon offset.
- `layer-fill`: infill patterns, supports, bridges, overhang detection.
- `layer-gcode`: G-code writer, parser, toolpath simulator, time/filament model.
- `layer-studio`: local loopback HTTP/SSE Studio with embedded assets.
- `examples/`: models and printer profiles.
- `tests/`, `fuzz/`, `bench/`.

The user-facing product is the Studio and the library. A CLI may exist only for
tests, benchmarks and batch slicing.

## Scope

### In v1
- STL (binary/ASCII) and OBJ loading; triangle soup to indexed mesh.
- Mesh repair: duplicate vertices, degenerate faces, holes, non-manifold edges.
- Plane slicing, segment chaining, closed contours, orientation.
- Polygon offsetting for perimeters, holes and thin walls.
- Infill: grid, lines, gyroid.
- Overhang detection, supports, bridges.
- G-code for a documented Marlin-like subset.
- G-code parser and simulator: extrusion, travel, bounds, time/filament.
- Layer viewer, toolpath animation, statistics, G-code inspector.
- Five printer profiles.
- Deterministic slicing and G-code output.

### Out of v1
- Multi-material, resin printers, tree supports, STEP input, printer control.
- External slicers, mesh libraries, computational geometry libraries.
- Databases, CRDTs, crash analysis, observability.

## Architecture

```
layer/
  Cargo.toml
  crates/
    layer-mesh/
      src/load.rs        # STL/OBJ
      src/repair.rs      # topology, holes, degenerates
      src/mesh.rs        # indexed mesh, volume, bounds
    layer-slice/
      src/plane.rs       # plane/triangle intersection
      src/contour.rs     # stitching, orientation, nesting
      src/offset.rs      # polygon offset, winding, cleanup
    layer-fill/
      src/infill.rs      # grid/lines/gyroid
      src/support.rs     # overhang, supports, bridges
    layer-gcode/
      src/writer.rs
      src/parser.rs
      src/sim.rs
    layer-studio/
      src/server.rs
      src/json.rs
      src/assets.rs
  assets/
  examples/
  tests/ fuzz/ bench/
```

Rust std only. Own JSON, HTTP/SSE, rasterizer and UI assets.

## LOC budget (target 16–18k)

| Module | LOC |
|---|---:|
| Mesh load/repair | 2,000 |
| Slicing/contours | 2,600 |
| Polygon offset | 2,200 |
| Infill/supports | 2,000 |
| G-code writer/parser/sim | 2,200 |
| Printer profiles | 500 |
| Studio server/API | 1,200 |
| UI/3D viewer | 2,000 |
| Tests/fuzz/bench | 1,800 |

## Milestones and commit ranges

### P0 Scaffold (commits 1–8)
Cargo workspace, test harness, README, LICENSE, Makefile, no CI, no crates.

### P1 Mesh (commits 9–20)
STL/OBJ → indexed mesh → bounds/volume → repair → holes/non-manifold → tests.

### P2 Slicing (commits 21–36)
Plane/triangle intersection → segment chaining → contour closure → orientation →
nesting → self-intersection cleanup → layer fixtures.

### P3 Offsets and infill (commits 37–52)
Polygon offset → perimeters → holes → grid/lines/gyroid → clipping → fill tests.

### P4 Supports and G-code (commits 53–68)
Overhang detection → supports/bridges → G-code writer → parser → simulator →
bounds/time/filament → profiles.

### P5 Studio (commits 69–82)
HTTP/JSON/SSE → embedded assets → layer viewer → toolpath animation → stats →
G-code inspector.

### P6 Hardening (commits 83–98)
100 meshes → volume/closure invariants → malformed mesh fuzz → G-code round-trip →
benchmarks → docs → FINAL_REPORT.

## Testing

- 100 meshes slice to closed, non-self-intersecting contours.
- Volume conserved within 0.1% for solid infill.
- Every extrusion stays inside layer bounds after G-code round-trip.
- Supports only under overhangs; bridges span correctly.
- 1,000 malformed meshes and G-code files fail cleanly.
- Deterministic slice/G-code hashes.
- Studio Playwright: load, slice, scrub layers, export.

## Acceptance criteria

- Build zero warnings; tests pass.
- 100 meshes pass closure/self-intersection invariants.
- Volume within 0.1%.
- G-code parses and simulates within bounds.
- Five profiles produce plausible estimates.
- Studio runs the full flow.
- No external crates; no external slicer; no CI; no CLI-only product.

## Risks and fallbacks

- Robust polygon offset is hard: use winding-number offsetting and self-intersection
  removal; document pathological cases.
- Supports can explode: scope to a documented overhang rule and validate bounds.
- G-code dialects: support a documented Marlin-like subset and round-trip it.
