//! Standalone deterministic fuzz runner. Not a product CLI: it exists for
//! hardening and reports aggregate results only.

fn main() {
    let mut count = 10_000usize;
    let mut seed = 0x1a7e_2026u64;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--count" => {
                count = args.next().and_then(|s| s.parse().ok()).unwrap_or(count);
            }
            "--seed" => {
                seed = args.next().and_then(|s| s.parse().ok()).unwrap_or(seed);
            }
            _ => {
                eprintln!("usage: layer-fuzz [--count N] [--seed N]");
                std::process::exit(2);
            }
        }
    }
    let stats = layer_fuzz::run(seed, count);
    println!(
        "seed={} total={} mesh={} gcode={} clean_errors={} accepted={} panics={}",
        stats.seed,
        stats.total,
        stats.mesh_cases,
        stats.gcode_cases,
        stats.error_cases,
        stats.accepted_cases,
        stats.panics
    );
    if stats.panics > 0 {
        std::process::exit(1);
    }
}
