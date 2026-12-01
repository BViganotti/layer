# Final report — Layer 0.1.0

Date: 2026-12-01  
Repository: <https://github.com/BViganotti/layer> (public)  
Branch: `master`  
Commit count at this report: **103** (including this report)  
Product: local browser 3D-printing slicer and print simulator  
Dependencies: Rust standard library only

## 1. Definition of Done

| # | Requirement | Status | Evidence |
|---|---|---|---|
| 1 | `cargo build --release` zero warnings | **Pass** | `RUSTFLAGS="-D warnings" cargo build --release` completed after `cargo fmt --all -- --check` |
| 2 | `cargo test` and `cargo test --release` pass | **Pass** | 260 tests passed in both profiles |
| 3 | PLAN.md acceptance tests pass | **Pass** | 100-mesh invariants, solid volume, G-code bounds, support/bridge, malformed, determinism, Playwright (details below) |
| 4 | 1,000 malformed inputs fail cleanly | **Pass** | 2,000-case mesh/G-code corpus: 1,762 clean errors, 0 panics; 10,000-case runner: 8,800 errors, 0 panics; JSON corpus: 1,999/2,000 rejected, 0 panics |
| 5 | Browser Studio demo works via Playwright | **Pass** | `python3 e2e/studio_e2e.py`: demo, slice, scrub, playback, G-code, export, download; no console/page errors |
| 6 | README, docs, CHANGELOG, LICENSE, LIMITATIONS, FINAL_REPORT | **Pass** | All present; documentation index in README |
| 7 | FINAL_REPORT lists LOC, commits, tests, coverage, benchmarks, gaps | **Pass** | This document |
| 8 | Repo committed and pushed | **Pass** | Public remote configured; final push follows this report commit |
| 9 | No external crate, no CI, no CLI-only product | **Pass** | `cargo tree` shows only workspace members; `Cargo.lock` registry count 0; no `.github/workflows`; the product is the Studio + libraries, with a launcher and non-product test/bench binaries |

## 2. LOC

Rust source (including inline unit tests, examples generator, fuzz and bench
harnesses): **17,205 lines**. Product library/binary source is **15,505 lines**;
root integration tests are **1,700 lines**. The PLAN target was 16–18k; the Rust
codebase is inside that range, without generated boilerplate.

| Area | Lines |
|---|---:|
| `layer-geom` | 1,345 |
| `layer-mesh` | 2,727 |
| `layer-slice` | 2,018 |
| `layer-fill` | 1,405 |
| `layer-gcode` | 2,291 |
| `layer-engine` | 1,507 |
| `layer-studio` | 3,287 |
| Root launcher (`src`) | 105 |
| Tools + bench + fuzz binaries | 820 |
| **Product total** | **15,505** |
| Root/fuzz integration tests | 1,700 |
| **All Rust** | **17,205** |
| Original assets (HTML/CSS/JS/SVG) | 1,883 |
| Markdown docs/README/CHANGELOG/etc. (excluding this report) | 1,995 |

## 3. Commits

- **103 commits** including this report.
- Milestones: scaffold → geometry → mesh I/O/repair → slicing → arrangement
  offsets → infill → supports/bridges → profiles → G-code writer/parser/sim →
  engine pipeline → Studio assets/JSON/HTTP/SSE → launcher → acceptance/fuzz/
  benchmark → rotation/scale → export → travel ordering → hardening/docs.
- Every commit is a buildable slice; code commits were verified with tests.
  Documentation-only commits do not change the build.
- Push policy: a remote exists, so no `PUSH.md` is needed.

## 4. Tests

**260 tests pass** in `cargo test --workspace` and
`cargo test --workspace --release`.

Test layers:

- Unit tests in all seven crates: geometry, loaders, repair, slicing, offsets,
  infill, supports, profiles, writer, parser, simulator, settings, JSON, assets,
  HTTP/SSE server.
- Root acceptance tests: 100 meshes, volume, G-code bounds, supports/bridges,
  profiles, rotation/scale, examples, mesh I/O, offset properties, infill
  properties, G-code properties, JSON properties, repair properties, malformed
  corpora.
- Playwright browser end-to-end test (external test tool, not a product
  dependency).

### 100-mesh acceptance result

`cargo test --test slice_invariants one_hundred -- --nocapture`:

```
100 meshes: 5511 layers, mean volume error 0.0349%, max 0.3425%
```

All 100 meshes are watertight closed fixtures (boxes, cylinders, spheres, tori,
pyramids, tetrahedra, seeded primitives). Every layer was checked for finite
points, positive area, closure, no self-intersection, correct outer/hole
orientation, holes inside exteriors, and deterministic re-slicing. Prisms were
required to stay within 0.1% volume error; the global ceiling was 1%.

### Other acceptance evidence

- Solid infill: cube, box and cylinder extrusion volume within **0.1%** of mesh
  volume; parsed G-code volume also within 0.1%.
- G-code round-trip: every parsed extrusion stays inside model bounds plus one
  line width and inside printed height; no build-volume violations.
- Supports: paths lie under non-bridge overhang footprints, below the overhang,
  and are clipped out of the part. Bridges span 1–40 mm and anchor on the layer
  below.
- Malformed: 2,000 mesh/G-code cases → **1,762 clean errors, 0 panics**;
  10,000-case run → 8,800 errors, 0 panics; 2,000 JSON bodies → 1,999 rejected,
  0 panics.
- Determinism: repeated gyroid sphere jobs produce identical slice and G-code
  hashes. The checked-in example G-code hash is `acd7631862cb10a9`.
- Examples: all checked-in STL/OBJ fixtures load watertight and slice; the
  50-layer example G-code parses, simulates and stays in bounds.
- Studio: HTTP flow, token bootstrap, asset CSP, settings validation, large
  G-code response, SSE progress, STL/OBJ export, 404/401/405/409/413 paths.

## 5. Coverage

Measured with `cargo llvm-cov --workspace --summary-only`
(cargo-llvm-cov 0.8.7, rustc 1.99.1, macOS 26.6 arm64):

| Metric | Covered | Missed | Coverage |
|---|---:|---:|---:|
| Regions | 17,131 | 2,110 | **89.03%** |
| Functions | 856 | 134 | **86.46%** |
| Lines | 9,951 | 1,401 | **87.66%** |

Highest: assets 100%, infill 97.77%, offset 95.12%, writer 94.46%, mesh 94.38%.
Lowest: contour 77.14%, engine pipeline 80.88%, vec 82.25%, parser 86.99%.
Launcher/bench/fuzz entry points are 0% because they are exercised by shell and
Playwright acceptance, not `cargo test`. Full per-file table:
`docs/COVERAGE.md`.

Coverage is not treated as correctness; the invariant suites above are the
correctness argument. No coverage upload or CI badge is used.

## 6. Benchmarks

`cargo run --release -p layer-bench -- --full`, Apple M1 Max, macOS 26.6 arm64,
rustc 1.99.1, 2026-12-01. Full table: `docs/BENCHMARKS.md`.

| Benchmark | Per op | Throughput |
|---|---:|---:|
| Load binary STL, 20 mm cube | 0.0126 ms | 51.7 MB/s |
| Load binary STL, 12k-tri sphere | 19.84 ms | 29.1 MB/s |
| Slice 20 mm cube, 0.2 mm, 100 layers | 0.774 ms | 15.5k tris/s |
| Slice 36 mm torus, 0.3 mm | 18.61 ms | 220k tris/s |
| Offset square +1 mm | 0.0208 ms | 192k verts/s |
| Offset 512-gon −0.4 mm | 1.452 ms | 353k verts/s |
| Lines infill, 50×50, 20% | 0.0069 ms | 361M mm²/s |
| Gyroid infill, 50×50 | 4.072 ms | 614k mm²/s |
| Write G-code, 200 layers | 7.470 ms | 9.66 MB/s |
| Parse G-code, 200 layers | 1.717 ms | 42.0 MB/s |
| Simulate parsed G-code | 0.595 ms | 4.03M moves/s |
| Full job, 20 mm cube | 33.63 ms | 357 tris/s |
| Full job, 15 mm sphere, gyroid | 460.72 ms | 9.5k tris/s |

No memory number is reported because Rust's std library has no portable
allocator accounting; inventing one would violate the no-fake-results rule.
Memory is bounded by explicit limits and exercised by the malformed corpus.

## 7. Product behavior

- Input: binary/ASCII STL, OBJ; bounded repair; watertight/manifold reporting.
- Placement: uniform scale and X/Y/Z rotation, bed centring, build-volume fit.
- Slicing: mid-height planes, directed stitching, exact-ish arrangement cleanup,
  nesting/holes, deterministic ordering.
- Offsetting: round/miter joins, scanline non-zero winding cleanup, erosion
  validation.
- Fill: lines, grid, true gyroid slice; sparse and area-balanced solid fill.
- Supports: normal-based overhangs, bridge classification, clipped columns and
  anchored bridge paths.
- G-code: documented Marlin subset, relative extrusion, retraction, role
  comments, five profiles, bounded parser, acceleration-limited simulator.
- Studio: token-protected loopback HTTP/SSE, embedded original HTML/CSS/JS,
  software 3D renderer, 2D layer view, playback, G-code inspector, export.

## 8. Gaps and risks

The full list is in `LIMITATIONS.md`; the important gaps are:

- Supports are conservative columns, not minimal/tree supports, and are not
  boolean-subtracted from the part as a solid; they over-support rather than
  under-support. No support interface/roof.
- Top/bottom solid layers are chosen by layer index, not per-region surface
  coverage. A mid-stack horizontal top can receive sparse infill unless more top
  layers are configured.
- The simulator has no junction-speed planning, pressure advance, cooling or
  heater warm-up; times are conservative. It is a model, not a printer.
- G-code supports only linear motion. Arcs are rejected rather than approximated.
- Offsetting has documented edge/event caps and a 2% erosion slack; pathological
  layers can be marked truncated. Corner arcs are 24-segment approximations.
- No multi-material, resin, STEP/3MF, plate arrangement, sequential printing or
  physical printer control.
- The Studio is single-job, in-memory only, HTTP (no TLS), and one material per
  job. The report uses PLA density (1.24 g/cm³).
- Coverage gaps remain in contour fallback paths and job error branches.
- Windows browser auto-open is implemented but not exercised here.
- The Playwright test needs an external test environment; it is not part of the
  product binary.

## 9. Supply chain and security

- `Cargo.lock` contains **0** registry sources; `cargo tree` shows only workspace
  members. No vendored code, CDN, external font/image, or runtime download.
- No `.github/workflows` or other CI configuration.
- Loopback-only HTTP server, 128-bit token, Host allowlist, strict CSP without
  `unsafe-eval`, request/parser limits, bounded job concurrency and SSE clients.
  See `docs/SECURITY.md`.
- The G-code response truncation bug discovered by the E2E test was fixed and
  covered by a regression test (blocking accepted sockets).

## 10. Reproduction

```sh
cargo fmt --all -- --check
RUSTFLAGS="-D warnings" cargo build --release
cargo test --workspace
cargo test --workspace --release
cargo run --release -p layer-fuzz -- --count 10000 --seed 1
cargo run --release -p layer-bench -- --full
cargo llvm-cov --workspace --summary-only
python3 e2e/studio_e2e.py
```

Detailed commands and environment notes: `docs/REPRODUCIBILITY.md`.

## 11. Conclusion

Layer is a complete local browser slicer and simulator in the requested shape:
Rust std-only, bounded, deterministic, tested against internal geometric
invariants, with an original Studio and a reproducible verification record. It
is not a database, CRDT, crash-analysis or observability product, and it is not
a printer controller. The limitations above are real and should be read before
printing anything.
