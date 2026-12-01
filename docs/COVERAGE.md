# Coverage report

Measured on 2026-12-01 after the final Rust test suite with:

```sh
cargo llvm-cov --workspace --summary-only
```

Toolchain: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`, `cargo-llvm-cov 0.8.7`,
macOS 26.6 (Darwin 25.6.0) on Apple M1 Max.

## Totals

| Metric | Covered | Missed | Coverage |
|---|---:|---:|---:|
| Regions | 17,131 | 2,110 | **89.03%** |
| Functions | 856 | 134 | **86.46%** |
| Lines | 9,951 | 1,401 | **87.66%** |

## By file

| File | Lines covered | Lines missed | Line coverage |
|---|---:|---:|---:|
| bench/src/main.rs | 263 | 263 | 0.00% |
| crates/layer-engine/src/job.rs | 868 | 166 | 80.88% |
| crates/layer-engine/src/settings.rs | 231 | 14 | 93.94% |
| crates/layer-fill/src/infill.rs | 538 | 12 | 97.77% |
| crates/layer-fill/src/support.rs | 495 | 41 | 91.72% |
| crates/layer-gcode/src/parser.rs | 592 | 77 | 86.99% |
| crates/layer-gcode/src/profile.rs | 109 | 6 | 94.50% |
| crates/layer-gcode/src/sim.rs | 268 | 17 | 93.66% |
| crates/layer-gcode/src/writer.rs | 505 | 28 | 94.46% |
| crates/layer-geom/src/aabb.rs | 78 | 9 | 88.46% |
| crates/layer-geom/src/poly.rs | 614 | 67 | 89.09% |
| crates/layer-geom/src/rng.rs | 81 | 7 | 91.36% |
| crates/layer-geom/src/vec.rs | 169 | 30 | 82.25% |
| crates/layer-mesh/src/load.rs | 670 | 51 | 92.39% |
| crates/layer-mesh/src/mesh.rs | 747 | 42 | 94.38% |
| crates/layer-mesh/src/repair.rs | 499 | 39 | 92.18% |
| crates/layer-mesh/src/shapes.rs | 155 | 8 | 94.84% |
| crates/layer-slice/src/contour.rs | 490 | 112 | 77.14% |
| crates/layer-slice/src/offset.rs | 615 | 30 | 95.12% |
| crates/layer-slice/src/plane.rs | 402 | 48 | 88.06% |
| crates/layer-studio/src/assets.rs | 26 | 0 | 100.00% |
| crates/layer-studio/src/json.rs | 527 | 40 | 92.41% |
| crates/layer-studio/src/server.rs | 2073 | 200 | 90.35% |
| fuzz/src/lib.rs | 250 | 7 | 97.20% |
| fuzz/src/main.rs | 20 | 20 | 0.00% |
| src/main.rs | 67 | 67 | 0.00% |
| **Total** | **9,951** | **1,401** | **87.66%** |

The launcher (`src/main.rs`), benchmark binary and fuzz binary report 0% because
they are process entry points exercised by the Playwright and shell acceptance
commands, not by `cargo test`. The Playwright browser test is not counted in the
Rust coverage instrument.

## Interpretation

Coverage is not correctness. This project's acceptance argument is the
100-mesh invariant suite, volume identities, round-trip G-code checks,
support/bridge invariants, 2,000-case malformed corpus, malformed JSON corpus
and browser E2E, in addition to these line numbers. The least-covered library
area is `layer-slice/contour.rs` (fallback walks and rare touching loops),
followed by `layer-engine/job.rs` (defensive error branches and multi-profile
paths). Those are the first places to add tests if coverage is extended.

No external coverage service, CI upload, or golden badge is used.
