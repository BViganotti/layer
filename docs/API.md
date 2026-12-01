# Studio HTTP API

The Studio is a local workbench, not a network service. It binds only to
`127.0.0.1`, validates the `Host` header against `127.0.0.1`/`localhost`, and
requires the 128-bit random token printed by the launcher.

## Authentication

The launcher opens:

```
http://127.0.0.1:<port>/?token=<token>
```

A `GET /` carrying a valid `token` query parameter responds `303 See Other` to
`/` and sets:

```
Set-Cookie: layer_token=<token>; HttpOnly; SameSite=Strict; Path=/
```

Subsequent asset and API requests authenticate with that cookie. Non-browser
clients may instead send:

```
X-Layer-Token: <token>
```

or include `?token=<token>` on any request. Wrong or missing credentials get
`401` (`application/json` for `/api/*`, plain text for assets). The token is
generated from 16 bytes of `/dev/urandom` (with a time/pid/RNG fallback) and is
never written to disk.

## Common behavior

- JSON responses use `application/json; charset=utf-8`.
- Every normal response closes the connection (`Connection: close`).
- Errors are `{"error":"message"}` with a non-2xx status.
- `HEAD` is accepted for every `GET` endpoint and returns the headers without a
  body.
- Security headers on all responses: `X-Content-Type-Options: nosniff`,
  `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`, and a strict CSP that
  allows only same-origin scripts/styles/connections.
- Request line ≤ 4 KiB, headers ≤ 80 × 8 KiB, query ≤ 2 KiB/32 parameters,
  body ≤ 64 MiB, 32 concurrent connections, 16 SSE clients.
- `Transfer-Encoding` request bodies are rejected; send `Content-Length`.
- One slice job at a time. Upload/slice/demo return `409` while slicing.

## Endpoints

### `GET /api/status`

Always available. Returns the state machine:

```json
{
  "status": "slicing",
  "progress": 57,
  "message": "generating toolpaths",
  "error": null,
  "meshId": 3,
  "hasJob": false,
  "mesh": { "name": "part.stl", "format": "binary STL", "bytes": 684,
            "triangles": 12, "vertices": 8, "watertight": true,
            "manifold": true, "volume": 8000.0,
            "bounds": {"min":[0,0,0],"max":[20,20,20]} },
  "settings": { "...": "see Settings" },
  "job": null
}
```

`status` is one of `idle`, `loaded`, `slicing`, `ready`, `error`. When ready,
`job` is `{"layers":100,"timeS":2661.1,"filamentG":4.96,"gcodeHash":"7d31..."}`.

### `GET /api/profiles`

```json
{
  "printers": [
    {"id":"ender3","name":"Creality Ender 3","buildX":220,"buildY":220,
     "buildZ":250,"nozzleDiameter":0.4,"filamentDiameter":1.75,
     "maxFeedrate":150,"maxAccel":500,"retractionLength":5,
     "retractionSpeed":45,"nozzleTemp":200,"bedTemp":60,"fanPercent":100}
  ],
  "materials": [
    {"id":"pla","name":"PLA","nozzleTemp":210,"bedTemp":60,
     "fanPercent":100,"density":1.24,"maxVolumetricSpeed":15}
  ]
}
```

### `POST /api/settings`

Body: a JSON object with any subset of settings fields. Unknown fields are
ignored; known fields with the wrong type and out-of-range values are rejected
with `400`. Changing `printerId` resets the base profile defaults before the
remaining provided fields are applied. The response is
`{"settings": <complete settings>}`; the new settings persist in memory and are
returned by `/api/status`.

Settings JSON uses camelCase:

| Field | Type | Notes |
|---|---|---|
| `printerId` | string | `ender3`, `prusa-mk3s`, `voron-0.2`, `bambu-x1c`, `sidewinder-x2` |
| `layerHeight` | number | 0.04–1.2 mm |
| `firstLayerHeight` | number | 0.04–1.2 mm |
| `lineWidth` | number | 0.1–3 mm, clamped to 0.8–1.6 × nozzle in use |
| `rotationXDeg` | number | −360 to 360, applied before placement |
| `rotationYDeg` | number | −360 to 360 |
| `rotationZDeg` | number | −360 to 360 |
| `scalePercent` | number | 10–1000, uniform |
| `wallCount` | int | 0–8 |
| `topLayers` / `bottomLayers` | int | 0–50 |
| `infillDensity` | number | 0–1 |
| `infillPattern` | string | `lines`, `grid`, `gyroid` |
| `infillAngleDeg` | number | degrees |
| `supportEnabled` | bool | |
| `supportAngleDeg` | number | 0–90 |
| `supportDensity` | number | 0–1 |
| `supportMargin` | number | 0–5 mm |
| `supportClearance` | number | 0–2 mm |
| `bridgeMaxSpan` | number | 1–100 mm |
| `skirtLoops` | int | 0–10 |
| `skirtGap` | number | 0–20 mm |
| `brimWidth` | number | 0–20 mm |
| `perimeterSpeed` | number | 1–600 mm/s |
| `infillSpeed` | number | 1–600 mm/s |
| `supportSpeed` | number | 1–600 mm/s |
| `travelSpeed` | number | 1–600 mm/s |
| `firstLayerSpeed` | number | 1–600 mm/s |
| `nozzleTemp` | number | 0–350 °C |
| `bedTemp` | number | 0–150 °C |
| `fanPercent` | number | 0–100 |
| `retractionLength` | number | 0–20 mm |
| `retractionSpeed` | number | 1–200 mm/s |
| `centerOnBed` | bool | |
| `optimizeTravel` | bool | greedy nearest-neighbour order within each role group |
| `maxLayers` | int | 1–50000 |

### `POST /api/mesh?name=<filename>`

Raw body is a binary STL, ASCII STL or OBJ (not multipart). `name` is used for
format hints and display and is bounded to 90 characters; controls are removed.
The body limit is the server limit (64 MiB by default); loader limits are 1.5M
triangles and 4.5M vertices. On success returns the mesh summary (same object as
`status.mesh`) and increments `meshId`. Clears any previous job.

### `POST /api/slice`

No body. Uses the stored mesh and settings, starts the job in a worker thread
and returns the new status (normally `slicing`). `409` if no mesh is loaded or a
job is already running.

### `POST /api/demo?which=bracket|knob|stack`

Loads a generated demo mesh (default `bracket`), applies demo-friendly settings
(supports on for the bracket), and starts a slice immediately. Returns the
status (normally `slicing`). The same one-job-at-a-time rule applies.

### `GET /api/mesh`

Returns mesh geometry for the software renderer:

```json
{
  "vertices": [[95.0,95.0,0.0], ...],
  "triangles": [[0,1,2], ...],
  "sampled": false,
  "stride": 1,
  "bounds": {"min":[95,95,0],"max":[125,125,20]}
}
```

Coordinates are rounded to 0.001 mm. At most 40,000 triangles are sent; a
larger mesh is sampled with `stride`. Vertices are not decimated. If a job
exists, the repaired/translated job mesh is returned; otherwise the loaded raw
mesh.

### `GET /api/stats`

`409` until a job exists. Returns:

```json
{
  "analysis": {
    "layerCount": 100, "heightMm": 20.0,
    "meshVolume": 8000.0, "sliceVolume": 8000.0, "extrusionVolume": 8000.0,
    "volumeErrorPct": 0.0, "extrusionErrorPct": 0.0,
    "surfaceArea": 2400.0, "filamentLength": 3326.4,
    "filamentMassG": 4.96, "estimatedTimeS": 2661.1,
    "extrusionTimeS": 1800.0, "travelTimeS": 500.0, "travelLength": 1200.0,
    "extrusionPathLength": 70000.0, "pathCount": 6100,
    "perimeterLength": 40000.0, "infillLength": 30000.0,
    "supportLength": 0.0, "supportVolume": 0.0, "bridgeCount": 0,
    "gcodeBytes": 419142, "gcodeLines": 17915,
    "gcodeHash": "7d3141dd773047f3", "sliceHash": "…",
    "outOfBounds": 0, "watertight": true, "manifold": true,
    "firstLayerTimeS": 120.0, "longestLayerTimeS": 35.0,
    "bounds": {"min":[...], "max":[...]}
  },
  "mesh": { "watertight": true, "manifold": true, "triangles": 24,
            "vertices": 14, "volume": 8320.0, "surfaceArea": 2100.0,
            "bounds": {...}, "inputTriangles": 24, "inputVertices": 14 },
  "warnings": ["..."],
  "settings": { "...": "..." },
  "printer": { "...": "..." },
  "timing": {"totalMs":123,"sliceMs":50,"fillMs":30,"gcodeMs":15,"simulateMs":8},
  "program": {"moves":17915,"layers":100,"unknownCommands":0,"warnings":[]},
  "simulation": {"timeS":2661.1,"layerTimes":100,"outOfBounds":0,"warnings":[]}
}
```

### `GET /api/layers`

```json
{
  "count": 100,
  "height": 20.0,
  "layers": [
    {"index":0,"z":0.2,"area":400.0,"pathCount":101,
     "perimeterLength":120.0,"infillLength":300.0,
     "supportLength":0.0,"bridgeLength":0.0,"solid":true}
  ]
}
```

### `GET /api/layer?i=N`

Returns the 2D geometry for one layer:

```json
{
  "index": 50, "z": 10.1, "zBottom": 10.0, "zTop": 10.2,
  "area": 416.0, "solid": false,
  "contours": [
    {"points": [[95.0,95.0], ...], "hole": false, "area": 416.0}
  ],
  "paths": [
    {"role":"perimeter","points":[[...]],"closed":true,"width":0.45},
    {"role":"support","points":[[...]],"closed":false,"width":0.45}
  ],
  "truncated": false
}
```

Roles are `skirt`, `brim`, `perimeter`, `solid`, `infill`, `support`, `bridge`.
At most 400,000 path points are returned per layer; `truncated` marks the cap.
Points are rounded to 0.001 mm. Invalid/out-of-range indices return `400`/`404`.

### `GET /api/gcode[?download=1]`

Returns the job's G-code as `text/plain; charset=utf-8`. With `download=1` it
adds `Content-Disposition: attachment; filename=layer-print.gcode`. `409`/`404`
if there is no job. Large responses are delivered completely (covered by a
regression test).

### `GET /api/export/stl` and `GET /api/export/obj`

Return the repaired and placed job mesh (or the raw loaded mesh before a job)
as binary STL (`model/stl`) or Wavefront OBJ (`model/obj; charset=utf-8`), with
`Content-Disposition: attachment; filename=layer-model.stl|.obj`. `404` if no
mesh is loaded. Both formats round-trip through the project loaders; the export
is the same geometry the slicer used, not the coarse viewer sampling.

### `GET /api/events`

Server-Sent Events stream (`text/event-stream`, chunked). Each event is:

```
data: {"type":"status","status":"slicing","progress":57,...}
```

The initial status is sent on connect, a status event follows every job progress
update, and an SSE comment (`: ping`) is sent every 10 seconds as a heartbeat.
The stream is closed on server shutdown or client disconnect. At most 16 clients
are accepted; beyond that the handshake returns `503`.

### Static assets

`GET /` (index), `/index.html`, `/style.css`, `/app.js`, `/viewer.js`,
`/favicon.svg`. Assets are compiled into the binary with `include_bytes!`; the
server never reads user files or a web root. Other paths return `404`; writes
return `405`.

## Example

```sh
TOKEN=...
curl -H "X-Layer-Token: $TOKEN" http://127.0.0.1:PORT/api/status
curl -X POST -H "X-Layer-Token: $TOKEN" \
     --data-binary @part.stl \
     'http://127.0.0.1:PORT/api/mesh?name=part.stl'
curl -X POST -H "X-Layer-Token: $TOKEN" http://127.0.0.1:PORT/api/slice
# poll /api/status until "ready"
curl -H "X-Layer-Token: $TOKEN" http://127.0.0.1:PORT/api/stats
curl -H "X-Layer-Token: $TOKEN" 'http://127.0.0.1:PORT/api/gcode?download=1' \
     -o part.gcode
```
