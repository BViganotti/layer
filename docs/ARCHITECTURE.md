# Architecture

Layer is a Cargo workspace with one launcher binary, seven libraries, and
verification tools. It uses only the Rust standard library at compile and
runtime.

## Data flow

```
                +-----------+     +-----------+     +-------------------+
 STL / OBJ ---> | layer-mesh| --> |layer-slice| --> |    layer-fill     |
                | load+fix  |     | contours  |     | walls, infill,    |
                +-----------+     +-----------+     | supports, bridges |
                      |                 |           +-------------------+
                      |                 v                     |
                      |         per-layer Contours           |
                      |                                      v
                      |                            +-------------------+
                      +---- mesh volume/health --->|   layer-engine    |
                                                   | settings, pipeline|
                                                   +---------+---------+
                                                             |
                                       +---------------------+--------------------+
                                       v                     v                    v
                               +---------------+    +---------------+    +-------------+
                               | layer-gcode   |    | layer-gcode   |    | layer-studio|
                               | writer        |    | parser + sim  |    | JSON+HTTP   |
                               +-------+-------+    +-------+-------+    +------+------+
                                       |                    |                   |
                                       +--------------------+-------------------+
                                                            v
                                                G-code, layers, stats, errors
```

## Crates

### `layer-geom`

Dependency-free primitives: `Vec2`, `Vec3`, `Aabb`, polygon area/orientation,
point-in-polygon winding, segment intersection, self-intersection counting,
ear clipping, region scanlines, a deterministic xorshift64* RNG and FNV-1a.
All geometry is `f64` millimetres. This crate deliberately knows nothing about
meshes or printers.

### `layer-mesh`

- `load.rs`: binary/ASCII STL and OBJ with every parse bounded. STL uses a
  `MeshBuilder` that welds as it reads, avoiding a full triangle soup.
- `mesh.rs`: indexed mesh, edge-use maps, boundary loops, watertight and
  manifold predicates, signed volume (divergence theorem), surface area,
  compaction, welding, parametric fixtures.
- `repair.rs`: repair pipeline and report. The report is the contract for the
  Studio and tests: what was welded, removed, flipped, filled and whether the
  result is clean.
- `shapes.rs`: demo models and fixtures used by tests and benchmarks.

### `layer-slice`

- `plane.rs`: triangle/plane intersection with on-plane vertices treated as
  above, directed segments (material on the left), layer planning from the Z
  bounds, active-triangle sweep, mid-height sampling, and `SlicedModel`.
- `contour.rs`: endpoint welding, directed stitching with a left-turn tie-break,
  a fallback undirected pass, collinear cleanup, nesting depth by near-boundary
  interior points, canonical orientation and deterministic sorting.
- `offset.rs`: raw offsets with round/miter joins, a positive-winding scanline
  arrangement into trapezoids, XOR horizontal-edge extraction, directed
  stitching, erosion collapse validation, and region re-nesting.

The scanline arrangement is the heart of the geometry engine. All vertex and
segment-intersection heights become slab boundaries. Within a slab no edges
cross, so the non-zero-winding intervals are exact trapezoids. The symmetric
difference of the interval sets above and below each boundary yields horizontal
edges; slanted boundaries come from the trapezoids. This makes cleanup exact for
polygonal input up to floating point and avoids a general-purpose Boolean
library.

### `layer-fill`

- `infill.rs`: scanline clipping for lines/grid in a rotated frame; marching
  squares for a real 2D gyroid slice; per-path length and truncation accounting.
- `support.rs`: normal-based overhang facets, support classification from the
  layer below, footprint unions and offsets, sparse support scanlines subtracted
  from part spans, and anchored bridge lines.

### `layer-gcode`

- `profile.rs`: five printer envelopes and three material presets with range
  validation and filament area.
- `writer.rs`: role-tagged toolpaths; deterministic formatting; relative
  extrusion; retraction/prime; per-layer comments; start/end blocks. A path can
  carry an explicit material volume, which the engine uses for area-balanced
  solid fill.
- `parser.rs`: bounded Marlin-subset parser. It detects arcs, validates numbers
  and checksums, tracks modes/units/offsets/temperatures/fan, and counts
  extrusion, retraction, prime, travel and dwell.
- `sim.rs`: acceleration-limited duration per straight move
  (triangular/trapezoidal profile), per-layer aggregation, extrusion-only
  bounds, filament volume/mass and build-volume checks.

### `layer-engine`

`settings.rs` validates every parameter. `job.rs` is the only orchestration
point: repair, placement, slicing, supports, per-layer wall offsets, interior
offset, infill, skirt/brim, bridge/support paths, writer, parser and simulator.
It reports warnings, timing, deterministic hashes, and flat analysis suitable
for JSON. Progress is delivered by a bounded callback (`u8` percent + stage).

### `layer-studio`

- `json.rs`: bounded parser (depth/nodes/string/input), duplicate-key rejection,
  Unicode surrogate handling, deterministic writer.
- `assets.rs`: `include_bytes!` of the original UI. No runtime filesystem or
  network access.
- `server.rs`: a small HTTP/1.1 server with one thread per connection (bounded),
  token auth (header/cookie/query bootstrap), Host allowlist, request limits,
  CSP and security headers, static assets, JSON API, async slice worker, SSE
  event bus and an in-memory app state guarded by a mutex.

The server is not a framework and does not attempt HTTP/2, chunked request
bodies, keep-alive, TLS or proxying. Every response is `Connection: close`
except SSE, which uses chunked framing and heartbeats. Accepted sockets are
forced to blocking mode because BSD/macOS can inherit the non-blocking flag from
the listener; this was a real truncation bug caught by the Studio E2E test and
is covered by a regression test.

## Concurrency

- The HTTP accept loop is non-blocking and checks a shutdown flag.
- Each connection has its own thread; a global active-connection counter
  rejects excess connections with 503.
- One slice worker thread at a time. The state machine rejects uploads/slices
  while `slicing`.
- SSE clients are bounded to 16 and receive status events through an mpsc
  channel. Slow clients are removed when the channel send fails.
- The job worker updates progress under the state mutex and broadcasts after
  releasing it, so a slow SSE client cannot block the slicer.

## Determinism

There is no randomness in the product path. Test fixtures use a seeded
deterministic RNG. Hash maps are used only where iteration order cannot affect
output, or are followed by sorting. Slice contours and paths are canonically
ordered; G-code uses fixed decimal formatting. The engine exposes FNV-1a hashes
of both the slices and the G-code, and the acceptance tests require equality
across repeated runs.

## Bounded memory and failure policy

Every parser has explicit limits (STL/OBJ counts and bytes, G-code lines/moves,
JSON depth/nodes/string, HTTP headers/body/connections, layer count, infill
paths, support paths, offset events/edges). Malformed input produces an error
or a warning, never a panic. The fuzz acceptance corpus runs 2,000 malformed
cases and requires zero panics. Repair and slicing can degrade (report a hole
or drop a tiny contour) but never fabricate geometry silently: dropped/open
items are counted in reports and warnings.
