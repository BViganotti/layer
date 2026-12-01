# Coverage report

Measured on 2026-12-01 with:

```sh
cargo llvm-cov --workspace --summary-only
```

Toolchain: `rustc 1.99.1 (58cf8f9c3 2026-10-13)`, `cargo-llvm-cov 0.8.7`,
macOS 26.6 (Darwin 25.6.0) on Apple M1 Max.

## Totals

| Metric | Covered | Missed | Coverage |
|---|---:|---:|---:|
| Regions | 17,100 | 2,143 | **88.86%** |
| Functions | 856 | 134 | **86.46%** |
| Lines | 9,824 | 1,390 | **87.60%** |

## By crate

| File | Lines covered | Lines missed | Line coverage |
|---|---:|---:|---:|
| layer-engine/job.rs | 708 | 166 | 81.01% |
| layer-engine/settings.rs | 218 | 14 | 93.97% |
| layer-fill/infill.rs | 514 | 12 | 97.72% |
| layer-fill/support.rs | 464 | 42 | 91.70% |
| layer-gcode/parser.rs | 490 | 77 | 86.42% |
| layer-gcode/profile.rs | 104 | 6 | 94.55% |
| layer-gcode/sim.rs | 248 | 17 | 93.58% |
| layer-gcode/writer.rs | 437 | 27 | 94.18% |
| layer-geom/aabb.rs | 69 | 9 | 88.46% |
| layer-geom/poly.rs | 550 | 67 | 89.14% |
| layer-geom/rng.rs | 72 | 7 | 91.14% |
| layer-geom/vec.rs | 141 | 30 | 82.46% |
| layer-mesh/load.rs | 607 | 54 | 91.83% |
| layer-mesh/mesh.rs | 685 | 42 | 94.22% |
| layer-mesh/repair.rs | 456 | 38 | 92.31% |
| layer-mesh/shapes.rs | 147 | 8 | 94.84% |
| layer-slice/contour.rs | 382 | 112 | 77.33% |
| layer-slice/offset.rs | 600 | 30 | 95.24% |
| layer-slice/plane.rs | 350 | 52 | 87.06% |
| layer-studio/assets.rs | 30 | 0 | 100.00% |
| layer-studio/json.rs | 474 | 51 | 90.29% |
| layer-studio/server.rs | 1,839 | 180 | 91.08% |
| fuzz/lib.rs | 239 | 7 | 97.15% |
| **Total** | **9,824** | **1,390** | **87.60%** |

The launcher (`src/main.rs`) and benchmark/fuzz binaries report 0% because they
are process entry points exercised by the Playwright and shell acceptance
commands, not by `cargo test`. The Playwright browser test is not counted in the
Rust coverage instrument either.

## Interpretation

Coverage is not correctness. This project's acceptance argument is the
100-mesh invariant suite, volume identities, round-trip G-code checks,
support/bridge invariants, 2,000-case malformed corpus, JSON corpus and browser
E2E, in addition to these line numbers. The least-covered library area is
`layer-slice/contour.rs` (fallback walks and rare touching loops), followed by
`layer-engine/job.rs` (defensive error branches and all-profiler combinations).
Those are the first places to add tests if coverage is extended.

No external coverage service, CI upload, or golden badge is used.
