//! Layer launcher: starts the loopback Studio and opens the browser.

use layer_studio::{start, StudioConfig};
use std::time::Duration;

fn usage() {
    println!("Layer — local 3D-printing slicer and print simulator");
    println!();
    println!("Usage: layer [--port N] [--no-open] [--token TOKEN]");
    println!();
    println!("The Studio binds only to 127.0.0.1 and requires the printed token.");
}

fn main() {
    let mut port = 0u16;
    let mut no_open = std::env::var("LAYER_NO_OPEN").is_ok();
    let mut token: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--port" => match args.next().and_then(|s| s.parse::<u16>().ok()) {
                Some(p) => port = p,
                None => {
                    eprintln!("invalid --port value");
                    std::process::exit(2);
                }
            },
            "--no-open" => no_open = true,
            "--token" => token = args.next(),
            "-h" | "--help" => {
                usage();
                return;
            }
            other => {
                eprintln!("unknown argument: {other}");
                usage();
                std::process::exit(2);
            }
        }
    }
    let handle = match start(StudioConfig {
        port,
        token,
        ..Default::default()
    }) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("Layer could not start the Studio: {e}");
            std::process::exit(1);
        }
    };
    let url = handle.url();
    println!("Layer Studio is running at");
    println!("  {url}");
    println!();
    println!("Open that URL if the browser did not open. Press Ctrl+C to stop.");
    if !no_open {
        if let Err(e) = open_browser(&url) {
            eprintln!("could not open a browser automatically: {e}");
        }
    }
    // Keep the server handle (and therefore the accept loop) alive.
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

fn open_browser(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", url]);
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    let mut child = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
