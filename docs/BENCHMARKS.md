# Benchmark results

Recorded 2026-12-01 on:

- Apple M1 Max, 10 cores, 32 GB (macOS 26.6, Darwin 25.6.0 arm64)
- `rustc 1.99.1 (58cf8f9c3 2026-10-13)`
- command: `cargo run --release -p layer-bench -- --full`
- 12 iterations per case (240/480 for cheap micro-cases), one warm-up

These are actual numbers from that run, not stored constants. Re-run the command
to measure your machine; absolute values are not comparable across hardware.

| Benchmark | Iters | Total ms | Per op ms | Throughput |
|---|---:|---:|---:|---:|
| load binary STL, 20 mm cube, 12 tris | 240 | 3.026 | 0.0126 | 51.74 MB/s |
| load binary STL, 12k-tri sphere | 12 | 238.118 | 19.8432 | 29.07 MB/s |
| mesh volume, 12k-tri sphere | 240 | 4.714 | 0.0196 | 616M tris/s |
| slice 20 mm cube, 0.2 mm, 100 layers | 12 | 9.288 | 0.7740 | 15.5k tris/s |
| slice 36 mm torus, 0.3 mm | 12 | 223.267 | 18.6056 | 220k tris/s |
| offset square +1 mm | 480 | 9.996 | 0.0208 | 192k vertices/s |
| offset 512-gon −0.4 mm | 120 | 174.209 | 1.4517 | 353k vertices/s |
| lines infill, 50×50, 20% | 120 | 0.832 | 0.0069 | 361M mm²/s |
| gyroid infill, 50×50 | 24 | 97.722 | 4.0718 | 614k mm²/s |
| write G-code, 200 layers/400 paths | 12 | 89.644 | 7.4703 | 9.66 MB/s |
| parse G-code, 200 layers | 12 | 20.608 | 1.7173 | 42.0 MB/s |
| simulate parsed G-code | 12 | 7.144 | 0.5954 | 4.03M moves/s |
| full job 20 mm cube (repair → G-code → sim) | 12 | 403.514 | 33.626 | 357 tris/s |
| full job 15 mm sphere, gyroid 0.25 mm | 12 | 5528.651 | 460.721 | 9.5k tris/s |

## What dominates

- **Slicing curved models** is the largest geometry cost because every layer
  runs segment stitching, nesting and a scanline arrangement cleanup. The cube
  is cheap (constant 4-edge cross-sections); the torus has moving, curved
  contours and many more edges.
- **Full pipeline** adds per-layer offsets, infill generation, support (when
  enabled), G-code writing, parsing and simulation. The sphere case with gyroid
  and 0.25 mm layers is intentionally heavy; it is still under half a second per
  job on this machine in release mode.
- **STL loading** is dominated by welding. The 12k-triangle sphere takes ~20 ms.
- **Infill** is fast; the gyroid marching-squares grid is the expensive pattern.
- **G-code** parse/simulation are linear in moves and comfortably fast.

## Limits of these numbers

- No memory benchmark. Rust's standard library has no portable allocator
  accounting, and this project refuses to invent one. Bounded-memory claims are
  enforced by parser limits and tested by the malformed corpus.
- No multi-threaded slicing; the engine is single-threaded by design.
- The simulator has no junction-speed planning; time benchmarks include its
  conservative per-segment acceleration model.
- `cargo bench` is not used. `bench/` is a plain binary so the numbers are easy
  to reproduce without a benchmark crate or nightly toolchain.
