# Studio browser end-to-end test

`studio_e2e.py` drives the real launcher and Studio in headless Chromium with
Playwright. It is the project's browser acceptance test and is intentionally
outside the Rust build: the product itself has no external dependencies. Only
the test runner needs Playwright.

## Prerequisites

- `cargo build --release`
- Python 3.9+
- `pip install playwright` and `playwright install chromium`

## Run

```sh
cargo build --release
python3 e2e/studio_e2e.py
```

The script picks a free loopback port and a fresh random token, starts
`target/release/layer` with `--no-open --token <generated>`, opens the
authenticated URL and:

1. checks that the page and all five printer profiles load;
2. clicks **Demo part** and waits for a completed slice;
3. verifies layer count, time, filament, G-code hash and model health;
4. checks the 3D renderer has a finite camera radius and a projected target;
5. scrubs layers with the keyboard and switches to the layer rasterizer;
6. runs and pauses toolpath playback;
7. opens the G-code inspector, filters it and checks the header/footer;
8. downloads the generated G-code and checks it is non-trivial;
9. fails on any browser console error or page error.

It writes three screenshots next to the script (`studio-3d.png`,
`studio-layer.png`, `studio-gcode.png`). The screenshots in this directory are
from an actual pass of the test.

## Notes

- The server binds only to 127.0.0.1 and the test generates a fresh random token
  for each run.
- Playwright's `wait_for_function` is not used because the Studio's CSP forbids
  `unsafe-eval`; the test polls locators from Python instead.
- This is not CI and no workflow is committed, by project policy.
