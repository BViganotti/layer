# Reproducibility

Layer is designed to be rebuilt and re-verified offline from this repository.

## Toolchain and dependencies

- Rust stable (recorded run: `rustc 1.99.1`, 2026-10-13).
- Cargo workspace, edition 2021.
- No registry dependencies. Verify:

```sh
cargo tree --workspace     # only layer-* workspace members
grep -c 'source = "registry' Cargo.lock   # 0
```

The optional browser test needs Python 3 + Playwright (test-only). The product
binary has no runtime downloads, CDNs, fonts, images or network calls.

## Build

```sh
cargo build --release
```

The recorded release build is completed with:

```sh
RUSTFLAGS="-D warnings" cargo build --release
cargo fmt --all -- --check
```

## Full test suite

```sh
cargo test --workspace            # recorded: 260 tests passed
cargo test --workspace --release  # recorded: 260 tests passed
```

The root integration tests include the 100-mesh invariant run, 2,000-case
malformed mesh/G-code corpus, 2,000-case JSON corpus, solid-volume checks,
support/bridge rules, profiles and G-code round-tripping. Exact pass counts can
grow; they must not regress in failure count.

## Determinism

```sh
cargo test --test pipeline_acceptance deterministic_slice_and_gcode_hashes
cargo test --test examples example_gcode_round_trips_and_hash_is_stable
```

The checked-in example G-code hash is `acd7631862cb10a9` (FNV-1a 64). Running
`cargo run --release -p layer-examples` must leave `examples/` byte-identical.
Same-platform repeated jobs must produce the same slice and G-code hashes.

## Fuzz corpora

```sh
cargo run --release -p layer-fuzz -- --count 10000 --seed 1
cargo test -p layer-fuzz
```

Recorded run: 10,000 cases, 7,000 mesh / 3,000 G-code, 8,800 clean errors,
1,200 accepted, **0 panics**. The Rust acceptance test runs 2,000 malformed
cases and requires at least 1,000 clean errors; the JSON corpus runs 2,000
malformed bodies (1,999 rejected, 0 panics).

## Coverage

```sh
cargo llvm-cov --workspace --summary-only
```

Recorded: **87.66% line**, **89.03% region**, **86.46% function**. Full table and
interpretation: `docs/COVERAGE.md`.

## Benchmarks

```sh
cargo run --release -p layer-bench -- --full
```

Recorded on Apple M1 Max (macOS 26.6, arm64) on 2026-12-01. The complete table
and machine/caveat notes are in `docs/BENCHMARKS.md`. Re-running is expected to
produce different absolute times but the same work; no benchmark values are
compiled into the product.

## Browser acceptance

```sh
cargo build --release
python3 e2e/studio_e2e.py
```

The script starts the real binary on a free loopback port with a fixed token,
opens Chromium, loads the demo, slices, scrubs, plays, inspects and downloads
G-code and exports STL. It fails on console/page errors. Prerequisites and
details are in `e2e/README.md`. Screenshots from the recorded pass are checked
in.

## Manual launch

```sh
cargo run --release
```

The launcher prints a tokenized `http://127.0.0.1:<port>/` URL and opens a
browser. `--no-open` is for headless operation; `--port` and `--token` exist for
automation. The server binds loopback only.

## Environment caveats

- Deterministic output is promised for a fixed binary/platform, not across
  compilers/CPUs (IEEE rounding and libm can differ).
- The E2E test requires a Playwright Chromium build; if Playwright is absent,
  the Rust/HTTP tests still run.
- Windows auto-open is implemented but was not exercised in the recorded
  environment.
- No CI is committed by policy; these commands are the record.
