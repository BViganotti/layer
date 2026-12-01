# Testing and verification

Layer has no external oracle. Correctness is checked with internal invariants,
analytic reference geometry, self-consistency, property-style generated cases,
round-trip parsing and deterministic corpora.

## Commands

```sh
cargo build --release          # zero-warning release build
cargo test                     # workspace unit + integration tests
cargo test --release           # release-mode tests

cargo run --release -p layer-fuzz -- --count 10000 --seed 1
cargo run --release -p layer-bench
cargo llvm-cov --workspace --summary-only   # if cargo-llvm-cov is installed

cargo build --release
python3 e2e/studio_e2e.py      # Playwright browser acceptance (external test tool)
```

`cargo test` runs the unit tests in each crate plus the root integration tests.
The fuzz crate's integration test runs 2,000 generated malformed inputs and
requires at least 1,000 clean rejections and zero panics. The Playwright test
is not part of the Rust build; the product itself has no external dependency.

## Test layers

### Unit tests

Each crate tests its own contract:

- geometry: vector math, bounds, polygon area/orientation, winding, clipping,
  self-intersection, triangulation, simplification, RNG/hash determinism;
- mesh: every fixture is watertight with the expected volume; loaders round-trip
  binary/ASCII STL and OBJ; malformed/truncated/NaN/limit cases fail; repair
  closes holes, fixes orientation, removes duplicates/fins and is deterministic;
- slice: plane intersection cases, cube/torus/sphere layers, nesting depth,
  holes, area, volume, offset growth/shrink/split/merge/collapse, arrangement
  determinism and limits;
- fill: line/grid/gyroid clipping, holes, spacing, density, path caps, support
  detection, bridge classification, interval subtraction, support clipping;
- gcode: profile validity, writer formatting/volume/determinism, parser modes,
  units, checksums, malformed input, simulator timing/limits/bounds, layer
  buckets;
- engine: settings validation, cube/sphere/torus end-to-end, solid volume,
  supports, skirt/brim, repair of an open mesh, determinism, all five profiles;
- studio: JSON parse/write limits, duplicate keys, Unicode, assets, settings
  merge, host allowlist, percent decoding, and a real-socket HTTP/SSE flow
  including a large G-code body regression.

### Acceptance invariants (root `tests/`)

- **100 meshes** (`slice_invariants.rs`): boxes, cylinders, spheres, tori,
  pyramids and seeded random primitives at 0.25 mm layers. Every layer must be
  closed, finite, non-self-intersecting, correctly oriented, have holes inside
  exteriors, and the slice volume must be within 1% (prisms within 0.1%).
  Repeated slicing must produce identical contour hashes. The measured run
  prints its layer count and mean/max error.
- **Pipeline acceptance** (`pipeline_acceptance.rs`): solid infill volume
  within 0.1% for a cube, box and cylinder; every parsed extrusion inside model
  bounds after round-trip; supports only under overhang facets and never inside
  the part; bridges span between anchors; determinism for a gyroid sphere;
  five-profile plausibility; writer/parser/simulator agreement.
- **Profile plausibility** (`pipeline_invariants.rs`): all five printers produce
  bounded time, mass, volume error and no out-of-bounds moves on a 15 mm cube.
- **Fuzz** (`fuzz/tests/malformed.rs`): 2,000 cases, 1,000+ clean errors, zero
  panics, repeated seeds produce identical stats.

### Browser acceptance (`e2e/studio_e2e.py`)

The Playwright test starts the actual launcher on a free loopback port,
authenticates, loads the demo, waits for a slice, checks all report cards,
verifies the 3D camera actually projects the model, scrubs layers with the
keyboard, switches to the 2D layer view, runs/pauses playback, opens/filters the
G-code inspector, downloads the program and checks its size and header. It fails
on any console error or page error. The CSP intentionally forbids
`unsafe-eval`, so the test polls locators from Python rather than using
Playwright's injected `wait_for_function`.

## Why no golden files from another slicer

Using an external slicer as an oracle would violate the project constraints and
would also hide disagreements behind another tool's approximation choices.
Instead:

- volume and area are checked against mesh divergence-theorem volumes and
  analytic primitive formulas;
- closure and self-intersection are checked directly;
- G-code is parsed by the project's own strict parser and simulated;
- offset operations are checked by area identities (grow/shrink/merge/split)
  where possible and by arrangement properties otherwise;
- malformed input is checked for clean failure, not for a particular error text.

## Determinism

Tests hash slice contours and G-code bytes across repeated runs. The acceptance
suite requires equality. See `DETERMINISM.md`.

## Coverage

`cargo-llvm-cov --workspace --summary-only` is used to measure line coverage
when available. `FINAL_REPORT.md` records the command, tool version, totals and
coverage measurement date. Coverage is a map of untested branches, not a
correctness claim. The 1,000-malformed-input requirement is verified by the fuzz
test, not inferred from coverage.

## Performance

`bench/` measures real work with `std::time`; it does not store fake numbers.
`FINAL_REPORT.md` includes a complete run with the command, machine and date.
There are no CI performance gates, by project policy.
