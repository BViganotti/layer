# Benchmarks

Layer ships a dependency-free benchmark harness rather than pulling in a
benchmark crate. Every number is measured at runtime with `std::time::Instant`.

```sh
cargo run --release -p layer-bench            # default corpus
cargo run --release -p layer-bench -- --quick # one iteration per case
cargo run --release -p layer-bench -- --full  # more iterations
```

The harness covers:

- binary STL parsing (small cube and a 12k-triangle sphere)
- mesh volume computation
- plane slicing of a cube and a torus
- polygon offsetting (square and a 512-gon)
- lines and gyroid infill
- G-code writing, parsing and simulation
- the full repair → slice → fill → G-code → simulate pipeline for a cube and a
  gyroid sphere

Results are machine-dependent. `FINAL_REPORT.md` records one complete run,
including the command and platform, so the numbers can be reproduced rather
than trusted.

The harness deliberately does not report memory use: there is no portable,
std-only allocator accounting in Rust, and inventing a number would violate the
project's "no fake results" rule. Memory bounds are instead exercised by the
hard limits in the loaders, parser, JSON reader, slicer and server.
