# G-code dialect

Layer writes a deliberately small, documented subset of Marlin-style G-code.
The parser accepts the same subset plus a few harmless extras, and rejects
anything that would change motion semantics silently.

## Modes written by Layer

- `G21` — millimetres.
- `G90` — absolute X/Y/Z.
- `M83` — relative extrusion.
- `G92 E0` — reset the extrusion counter once after homing.

No inches, no relative XYZ, no arcs, no firmware macros, no checksums and no
line numbers are written. The parser accepts `G20`, `G91`, `M82`, checksums and
line-leading numbers if present.

## Move semantics

```
G0 X10.000 Y20.000 F9000      ; travel, no extrusion
G1 X11.000 Y20.000 E0.0374 F2700 ; extrusion
G1 E-5.0000 F2700             ; retract (relative E)
G1 E5.0000 F2700              ; prime (relative E)
```

- X/Y/Z are millimetres.
- `F` is feedrate in mm/min. It persists until changed.
- In `M83` relative mode, `E` is the filament delta for that move in
  millimetres. Negative E without XYZ motion is a retraction; positive E without
  XYZ motion is a prime and does not deposit material. Positive E with XYZ
  motion is an extrusion.
- In `M82` absolute mode, E is an absolute filament coordinate; the parser
  uses the delta.
- A move with no XYZ change and no E change is dropped.
- Z only changes at layer transitions in Layer output, but the parser accepts
  Z on any move.

## Temperature and fan

| Command | Meaning |
|---|---|
| `M140 S60` | set bed target |
| `M190 S60` | wait for bed target |
| `M104 S200` | set hotend target |
| `M109 S200` | wait for hotend target |
| `M106 S255` | fan on; S is 0..255 |
| `M107` | fan off |
| `M84` | disable steppers |

The parser records the last nozzle/bed/fan state and the maximum temperatures
seen. The writer emits the configured targets, then `M104 S0`, `M140 S0` and
`M107` in the footer.

## Other accepted commands

- `G28 [X Y Z]` — home all axes, or the listed axes, setting position to zero.
- `G92 [X Y Z E]` — set current coordinates/extrusion without moving.
- `G4 Pmilliseconds` or `G4 Sseconds` — dwell; contributes to simulated time.
- `G20` / `G21` — inches / millimetres.
- `G90` / `G91` — absolute / relative XYZ.
- `M82` / `M83` — absolute / relative extrusion.
- `T0` — accepted; any other tool is warned about and ignored.
- `M18`, `M400`, `M105`, `M114`, `M115`, `M220`, `M221` — accepted and ignored.
- `M117`, `M118`, `M23`, `M28`, `M32` — message/file commands; the rest of the
  line is ignored so arbitrary text cannot break parsing.

Unknown other commands increment `unknown_commands` and add a bounded warning;
they do not change simulated state. `G2`, `G3` and `G5` are rejected because
linearising an arc without an explicit policy would silently change the path.

## Comments and checksums

- `;` starts a line comment.
- Parenthesised comments `( ... )` are removed; unbalanced parentheses are an
  error.
- `*NN` is treated as a checksum. The XOR of the bytes before `*` is compared
  with NN; a mismatch produces a warning (not a fatal error).
- Layer/role comments are documentation only: `;LAYER:n`, `;Z:...`,
  `;HEIGHT:...`, `;TYPE:PERIMETER`, `;TYPE:SOLID`, `;TYPE:INFILL`,
  `;TYPE:SUPPORT`, `;TYPE:BRIDGE`, `;TYPE:SKIRT`, `;TYPE:BRIM`.

## Parser limits

Default limits are 64 MiB, 4,000,000 lines, 4,096 bytes per line, 4,000,000
moves and 64 warnings. Numbers are rejected if they are non-finite, longer than
32 characters or have absolute value above 1e7. Lowercase exponent notation is
rejected explicitly because compact G-code uses `E` for extrusion.

## Writer statistics

The writer appends one final comment:

```
;STATS:volume=<mm3>;filament=<mm>;time=<seconds>
```

The volume is the sum of the toolpaths' material volumes. For solid infill the
engine assigns each path a share of the layer's interior area × height, so the
sum is the sliced material volume. Perimeter/support/bridge paths use
`length × width × height` unless an explicit volume is supplied.

## Round-trip guarantee

The project parses its own output after writing, simulates it, and checks that:

- parsed filament length agrees with the writer's filament length within 2%;
- every extrusion move stays inside the model bounds plus one line width;
- extrusion Z stays within the printed height (allowing writer rounding);
- all moves stay inside the build volume;
- layer heights appear in the same order and count.

These checks are in `crates/layer-engine/src/job.rs` and are repeated by the
acceptance tests.
