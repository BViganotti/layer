# Studio UI

The Studio is a single-page local web app compiled into the binary. It is
original HTML, CSS and ES2020 JavaScript with no framework, no CDN, no web
fonts and no images beyond an inline SVG favicon.

## Layout

```
+---------------------------------------------------------------+
| brand | printer select | demo | open | slice | status          |
+-----------+-----------------------------------+---------------+
| Process   |  3D preview / Layer / G-code      | Print report  |
| settings  |  canvas                           | cards, health |
|           |  layer slider + play + progress   | warnings      |
+-----------+-----------------------------------+---------------+
| footer: local-only, token protected, std-only                  |
+---------------------------------------------------------------+
```

The three columns collapse to one on narrow screens. The header remains
visible; the report column hides below 1180px.

## Workflow

1. Open an STL/OBJ or click **Demo part**. The browser sends the raw bytes to
   `POST /api/mesh`; no server-side file path is involved.
2. Adjust process settings. The material preset (PLA/PETG/ABS) fills nozzle,
   bed and fan defaults; printer selection fills line width, temperatures and
   travel. Settings are sent to `POST /api/settings` when Slice is pressed, then
   the UI calls `POST /api/slice`.
3. A worker thread slices, fills, writes G-code and simulates. Progress arrives
   through `EventSource` (`GET /api/events`) plus a 500 ms polling fallback.
4. On ready the UI loads stats, layer metadata, the job mesh and the first
   layer; the 3D preview shows the repaired/placed mesh with the current layer's
   toolpaths in role colours.
5. Scrub the layer slider (or arrow keys), play/pause the animation, inspect the
   G-code with search, download it, or export the repaired mesh as STL/OBJ.

## 3D preview

`assets/viewer.js` is a small painter's-algorithm software renderer on a 2D
canvas:

- perspective orbit camera (drag to yaw/pitch, wheel to zoom, double-click to
  reset);
- bed grid and axes from the selected printer profile;
- up to 40,000 shaded mesh triangles, then the current layer's paths drawn with
  one pixel of lift over the mesh (z is the layer top);
- role colours: wall amber, solid infill pale amber, infill cyan, support
  violet, bridge green, skirt/brim grey.
- printer profile normalization (`buildX` → `build_x`) and a camera fitted to
  the model, not the whole bed, so small parts remain legible.
- `debugInfo()` exposes camera/state for the Playwright test: it checks that the
  radius is finite and the target projects.

The mesh is for display only; it is sampled to a triangle budget. The layer and
toolpath geometry sent to the renderer is exact within the API point rounding
and caps.

## Layer view

The layer canvas fills the oriented part contours (holes subtract through
Canvas non-zero winding), then draws every toolpath in the layer. It fits the
layer bounding box, draws a 10/50/100 mm grid and a scale bar, and reports
`layer n / m`, Z, area and path count in the timeline.

## G-code view

The inspector shows the first 7,100 and last 900 lines when the file exceeds
8,000 lines, with a search box. Search filters the full text and shows up to
2,200 matching lines with their original line numbers. Download and clipboard
are not required; the button fetches `/api/gcode?download=1`.

## Print report

Cards: layers, height, estimated time, filament mass, extrusion volume, G-code
size, support volume and bridge count. Model health: watertight, manifold,
triangles, volume, slice-volume error and bounds. Warnings from repair, slicing,
supports, parsing and simulation are shown verbatim. The G-code hash is shown in
the report header.

## Keyboard

- `Space` — play/pause layer animation (when focus is not in a form control).
- `←` / `→` — previous/next layer.

## State

Everything is in memory on the server; the browser is a view. Reloading the
page re-fetches `/api/status`; if a job is ready, the UI restores the report and
the first layer. Restarting the server loses the mesh and job. The UI never
writes settings to disk and never sends the token to a third party.

## Errors

HTTP/API errors appear as a toast and in the status line. The busy overlay is
only used for file upload; slicing runs in the background so the UI remains
responsive. Missing/invalid settings are rejected by the server, not silently
clamped by the browser (line width is clamped only in the engine at print time).
