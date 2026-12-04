#!/usr/bin/env python3
"""Playwright end-to-end test for the Layer Studio.

Requirements: Python 3 and Playwright for Python (the `playwright` package with
its Chromium browser). This is a *test* dependency only; the product itself has
no external dependencies.

Run:
    cargo build --release
    python3 e2e/studio_e2e.py

The script starts the real launcher on a loopback port, opens the authenticated
URL in Chromium, loads the demo, slices, scrubs layers, exercises playback,
opens the G-code inspector, downloads the program and checks the rendered UI.
It fails on console errors, page errors, missing stats, or an empty download.
"""

import os
import secrets
import socket
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parent.parent
BIN = ROOT / "target" / "release" / "layer"
# A fresh token per run: no test credential is committed to the repository.
TOKEN = secrets.token_hex(16)


def free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def wait_for_server(port: int, seconds: float = 60.0) -> None:
    deadline = time.time() + seconds
    url = f"http://127.0.0.1:{port}/api/status"
    while time.time() < deadline:
        try:
            req = urllib.request.Request(url, headers={"X-Layer-Token": TOKEN})
            with urllib.request.urlopen(req, timeout=2) as r:
                if r.status == 200:
                    return
        except Exception:
            time.sleep(0.1)
    raise RuntimeError("studio server did not become ready")


def wait_until(fn, timeout: float = 120.0, interval: float = 0.12):
    deadline = time.time() + timeout
    last = None
    while time.time() < deadline:
        try:
            value = fn()
            if value:
                return value
        except Exception as exc:  # noqa: BLE001 - polling locator state
            last = exc
        time.sleep(interval)
    raise RuntimeError(f"condition not met within {timeout}s: {last}")


def main() -> int:
    if not BIN.exists():
        print(f"missing {BIN}; run `cargo build --release` first", file=sys.stderr)
        return 2
    port = free_port()
    server = subprocess.Popen(
        [str(BIN), "--no-open", "--port", str(port), "--token", TOKEN],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    console_errors = []
    page_errors = []
    try:
        wait_for_server(port)
        with sync_playwright() as p:
            browser = p.chromium.launch(headless=True)
            page = browser.new_page(viewport={"width": 1500, "height": 960})
            page.set_default_timeout(20000)
            page.on("console", lambda msg: console_errors.append(msg.text) if msg.type == "error" else None)
            page.on("pageerror", lambda exc: page_errors.append(str(exc)))
            page.goto(f"http://127.0.0.1:{port}/?token={TOKEN}", wait_until="load")
            page.wait_for_selector("#demo", timeout=15000)
            assert "Layer" in page.title()
            assert page.locator("#printer option").count() >= 5
            assert page.locator("#material option").count() == 3
            # Demo: load + slice. The status text and stats must update.
            print("demo: loading", flush=True)
            page.click("#demo")
            def layers_ready():
                text = page.locator("#stLayers").inner_text().strip()
                return text.isdigit() and int(text) > 10
            wait_until(layers_ready, timeout=120)
            layers_text = page.locator("#stLayers").inner_text().strip()
            assert int(layers_text) > 10, layers_text
            time_text = page.locator("#stTime").inner_text().strip()
            assert time_text not in ("", "—"), time_text
            assert page.locator("#gcodeHash").inner_text().startswith("0x")
            assert page.locator("#mWatertight").inner_text().strip() in ("yes", "no")
            # The 3D preview must be visible and the empty overlay gone.
            wait_until(
                lambda: "hidden" in (page.locator("#empty3d").get_attribute("class") or ""),
                timeout=15000,
            )
            page.wait_for_timeout(300)
            assert page.locator("#canvas3d").is_visible()
            info = page.evaluate("() => window.LayerViewer.debugInfo()")
            assert info["hasMesh"] and info["radius"] > 0, info
            assert info["sample"] and info["sample"]["x"] == info["sample"]["x"], info
            page.screenshot(path=str(ROOT / "e2e" / "studio-3d.png"))
            print("3d: ok", flush=True)

            # Scrub layers with the keyboard (range inputs honour PageUp).
            slider = page.locator("#layerSlider")
            max_layer = int(slider.get_attribute("max") or "0")
            assert max_layer > 10
            slider.focus()
            page.keyboard.press("Home")
            for _ in range(5):
                page.keyboard.press("PageUp")
            page.wait_for_timeout(250)
            selected = int(slider.input_value())
            assert selected > 0, selected
            wait_until(
                lambda: f"layer {selected}" in page.locator("#layerNumber").inner_text(),
                timeout=15000,
            )
            # Layer view.
            page.click("#tabLayer")
            page.wait_for_timeout(250)
            assert page.locator("#canvas2d").is_visible()
            assert page.locator("#layerZ").inner_text().startswith("z ")
            page.screenshot(path=str(ROOT / "e2e" / "studio-layer.png"))
            print("layer: ok", flush=True)

            # Playback advances the layer.
            page.click("#tab3d")
            before = page.locator("#layerNumber").inner_text()
            page.click("#play")
            page.wait_for_timeout(500)
            page.click("#play")
            after = page.locator("#layerNumber").inner_text()
            assert before != after, f"playback did not advance ({before!r})"
            print("playback: ok", flush=True)

            # G-code inspector.
            print("gcode: clicking tab", flush=True)
            page.click("#tabGcode")
            print("gcode: tab clicked", flush=True)
            wait_until(
                lambda: "G28" in page.locator("#gcode").inner_text(),
                timeout=30000,
            )
            gcode = page.locator("#gcode").inner_text()
            assert "G21" in gcode and "M84" in gcode
            assert ";TYPE:PERIMETER" in gcode
            page.fill("#gcodeSearch", "G28")
            page.wait_for_timeout(150)
            assert "matching line" in page.locator("#gcodeInfo").inner_text()
            page.fill("#gcodeSearch", "")
            page.screenshot(path=str(ROOT / "e2e" / "studio-gcode.png"))
            print("gcode: ok", flush=True)

            # Export the repaired mesh.
            with page.expect_download(timeout=30000) as mesh_dl:
                page.click("#exportStl")
            mesh_file = ROOT / "e2e" / "exported.stl"
            mesh_dl.value.save_as(str(mesh_file))
            assert mesh_file.stat().st_size > 100
            # STL header plus triangle count is at offset 80.
            raw = mesh_file.read_bytes()
            assert raw[80:84] != b"\x00\x00\x00\x00"
            mesh_file.unlink()
            print("export: ok", flush=True)

            # Download the generated program.
            print("download: starting", flush=True)
            with page.expect_download(timeout=30000) as dl_info:
                page.click("#download")
            download = dl_info.value
            target = ROOT / "e2e" / "downloaded.gcode"
            download.save_as(str(target))
            size = target.stat().st_size
            assert size > 5000, size
            head = target.read_text(errors="ignore")[:4000]
            assert "G28" in head
            target.unlink()
            print("download: ok", flush=True)
            browser.close()
            print("browser: closed", flush=True)
    finally:
        server.terminate()
        try:
            server.wait(timeout=5)
        except subprocess.TimeoutExpired:
            server.kill()
    if console_errors or page_errors:
        print("console errors:", console_errors, file=sys.stderr)
        print("page errors:", page_errors, file=sys.stderr)
        return 1
    print("Playwright Studio E2E: OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
