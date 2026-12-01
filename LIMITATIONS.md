# Limitations

Layer is honest about what it does not do. The list below is part of the
product: if a result is approximate, the approximation is described here and in
the code that produces it.

## Product scope

- Single-material FDM only. No multi-extruder, material mixing, resin/SLA,
  powder, or STEP/3MF input. Inputs are STL and OBJ.
- Layer is not a printer controller. It never opens a serial port, talks to a
  printer, starts a print, or controls hardware. It writes a G-code file.
- No accounts, databases, cloud sync, telemetry, or network features. The
  Studio binds to `127.0.0.1` and is token protected.
- No tree supports, no variable-density/organic supports, no sequential
  printing, and no multi-part plate arrangement. A model can be uniformly
  scaled and rotated (X/Y/Z) before it is translated to the bed; there is no
  non-uniform scale or per-part transform.
- No arcs in output. G-code input arcs (`G2`/`G3`) are rejected rather than
  approximated, because silent arc-linearisation changes the toolpath.

## Mesh repair

- Welding is positional with a 1e-5 mm tolerance. Vertices that should be
  distinct but are closer than that are merged.
- Hole filling projects a boundary loop onto its dominant plane, ear-clips it,
  and falls back to a centroid fan for non-simple projections. Highly non-planar
  holes can be filled with a slightly different surface than the original.
- At most 64 boundary loops are filled per repair, and a loop is skipped above
  10,000 edges. Remaining holes are reported, not silently ignored.
- Non-manifold edges keep the pair of faces with the most opposed normals and
  delete the rest. This is deterministic and safe but may remove intended thin
  fins.
- Repair cannot reconstruct lost geometry that leaves no boundary loop.

## Slicing and volume

- Layers are sampled at their mid-height, while G-code prints at the layer top.
  This makes the slice-area integral a midpoint quadrature. It is exact for
  prisms and very accurate for smooth primitives, but it is not a boundary
  sample.
- The 100-mesh acceptance run measured a mean volume error of about 0.035% with
  a maximum of about 0.34% at 0.25 mm layers. Very coarse layers on small
  curved features can exceed 1%.
- Contours are welded at 1e-6 mm. Sub-micron features are not meaningful.
- The arrangement cleanup is bounded by edge and event limits (20,000 edges,
  200,000 events by default). If a pathological layer exceeds them, the result
  is marked truncated and may retain a self-intersection. Normal models do not
  approach these limits.
- Slice cleanup uses positive winding fill. A contour set with inverted outer
  orientation can disappear; the pipeline orients contours by nesting first.

## Polygon offsetting

- Corner arcs use 24 segments for a full circle by default, so offsets are
  polygonal approximations of true round joins; areas are typically within
  0.1% for normal wall widths.
- Miter joins are limited to four times the offset distance; sharper corners
  fall back to a bevel.
- Erosion is validated by checking that candidate boundary points are at least
  the requested distance from the original boundary, with a 2% slack. Tiny
  artifacts near a fully collapsed feature can remain below that slack, though
  sub-0.1 mm features are culled by the minimum area.
- Offsetting many very short edges can be slower than one might expect; the
  arrangement is the expensive part. See the benchmark table.

## Infill and solid layers

- Top and bottom solid layers are chosen by layer index
  (`bottom_layers`/`top_layers`), not by a full surface-coverage analysis.
  Models with large horizontal top surfaces that occur mid-stack are printed
  with sparse infill at that height. Use more top layers or a higher density
  when surface finish matters.
- Solid fill uses area-balanced flow: total extrusion volume for the layer is
  matched to the interior area, distributed by path length. This conserves
  volume but means local extrusion width varies slightly at corners.
- Sparse infill coverage is `length × width`, with spacing `width / density`.
  Boundary clipping makes actual covered area approximate; density is not a
  guarantee of exact material fraction.
- The gyroid is a true *slice* of the gyroid implicit surface, not a filled
  gyroid solid. It is a line pattern, like other slicer gyroid infill.
- Infill paths per layer are capped at 100,000 and marching-squares cells at
  90,000. Truncation is reported in job warnings.

## Supports and bridges

- Overhangs are detected from triangle normals only. Support columns are the
  union of projected overhang footprints, expanded by a margin, and are filled
  with sparse lines.
- Support columns are clipped out of the part at each layer, but they are not
  boolean-subtracted from the part as a solid. Below a supported shelf the
  column may continue to the bed even though the shelf is already supported.
  This over-supports rather than under-supports; it is conservative and never
  prints support through the part.
- No support interfaces, soluble supports, or support roofs are generated.
- Bridge classification uses the supporting layer's spans: an overhang with
  material on both sides of a gap shorter than `bridge_max_span` is treated as a
  bridge. Bridges are straight lines anchored on the detected spans. Bridges
  with curved/angled support geometry are approximated.
- Supports are disabled by default. The Studio demo enables them.

## G-code and simulation

- The writer emits a documented Marlin-like subset: `G0/G1/G90/G91/G20/G21/
  G28/G92/G4`, `M82/M83/M104/M109/M140/M190/M106/M107/M84`, and comments.
  No arcs, no `M204` acceleration changes, no pressure advance, no input
  shaping, no `M73`, no firmware-specific macros.
- Retraction is per-travel over a simple distance threshold. There is no z-hop,
  wipe, or seam placement control. Seams follow contour start points.
- The parser warns about and ignores unknown `G`/`M` commands (except arcs,
  which are rejected). It does not emulate firmware-specific state.
- The simulator accelerates every segment from rest and decelerates to rest. It
  has no junction-speed planning, so print times are conservative (usually a
  few percent high, more on very short segments). It does not model heater
  warm-up, cooling, or machine resonance.
- Filament volume assumes a round filament of the profile diameter and a bulk
  density of 1.24 g/cm³ in the pipeline (PLA). Material presets have their own
  densities but the pipeline reports PLA mass.
- Build-volume checking counts every parsed move, including the final lift; the
  final lift is clamped to the remaining Z height.

## Studio

- One slice job at a time. Uploads and new slices are rejected while a job is
  running.
- State is in memory only. Restarting the process loses the loaded mesh and
  job. G-code must be downloaded to persist it.
- The 3D renderer samples at most 40,000 mesh triangles for display. Toolpaths
  are exact; the shaded mesh may be sparser on very dense models.
- The layer inspector caps returned path points at 400,000 per layer and the
  G-code panel shows 8,000 lines at once (head + footer). Search and download
  expose the full program.
- The UI targets modern browsers with Canvas 2D, `fetch`, `EventSource` and
  ES2020 syntax. There is no legacy-browser fallback.
- No TLS. The server is loopback-only and token-protected; do not expose it to
  a network.
- The launcher auto-opens `open` on macOS, `xdg-open` on Linux and `cmd /c
  start` on Windows. Windows auto-open is untested in this environment.

## Verification and performance

- There is no external test oracle, external slicer, or external geometry
  library. Verification is by internal invariants, reference geometry,
  self-consistency, round-trip parsing and deterministic corpora.
- Coverage is measured with `cargo-llvm-cov`; it is line coverage, not proof of
  correctness.
- The 1,000-malformed-input requirement is satisfied by a 2,000-case corpus in
  which 1,000+ cases are rejected cleanly. Mutated cases that remain valid are
  counted as accepted, not as failures.
- Large meshes are limited by the loaders (1.5M triangles by default, 64 MB
  uploads). Slicing is single-threaded and exact-ish rather than GPU-accelerated.
- Benchmark numbers are machine-specific and are recorded with the command and
  platform in `FINAL_REPORT.md`.
