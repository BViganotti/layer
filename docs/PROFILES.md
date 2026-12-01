# Printer and material profiles

Profiles are machine envelopes plus default process values. They are compiled
into `layer-gcode` and validated at settings time. Layer never downloads a
profile, and it does not emit vendor start/end macros.

## Printers

| Id | Name | Build (mm) | Nozzle | Max feed | Accel | Retract | Nozzle / bed | Fan |
|---|---|---:|---:|---:|---:|---:|---:|---:|
| `ender3` | Creality Ender 3 | 220 × 220 × 250 | 0.4 | 150 mm/s | 500 mm/s² | 5.0 mm @ 45 mm/s | 200 / 60 °C | 100% |
| `prusa-mk3s` | Original Prusa i3 MK3S+ | 250 × 210 × 210 | 0.4 | 200 mm/s | 1250 mm/s² | 0.8 mm @ 35 mm/s | 215 / 60 °C | 100% |
| `voron-0.2` | Voron 0.2 | 120 × 120 × 120 | 0.4 | 300 mm/s | 3000 mm/s² | 0.4 mm @ 30 mm/s | 240 / 100 °C | 80% |
| `bambu-x1c` | Bambu Lab X1 Carbon | 256 × 256 × 256 | 0.4 | 500 mm/s | 10000 mm/s² | 0.8 mm @ 35 mm/s | 220 / 65 °C | 100% |
| `sidewinder-x2` | Artillery Sidewinder X2 | 300 × 300 × 400 | 0.4 | 150 mm/s | 1000 mm/s² | 5.0 mm @ 45 mm/s | 210 / 70 °C | 100% |

All profiles use 1.75 mm filament. The values are conservative, plausible
envelopes, not a promise that every machine of that model performs identically.
Validation rejects build volumes outside 20–2000 mm, nozzle diameters outside
0.1–1.5 mm, feedrates outside 10–2000 mm/s, acceleration outside 50–100000
mm/s² and temperatures outside 0–350 °C (nozzle) / 0–150 °C (bed).

## What a profile changes

- The build volume limits model placement and simulation bounds; a model that
  does not fit is rejected before G-code generation.
- Filament diameter determines extruder E conversion and volume/mass.
- Maximum feedrate caps every toolpath speed in the simulator and the writer's
  travel defaults.
- Maximum acceleration determines simulated move durations.
- Maximum Z feedrate caps layer-change speed and the final lift.
- Retraction length/speed defaults feed the writer and start/end block.
- Nozzle/bed/fan defaults seed `SliceSettings`; the Studio exposes overrides.

## Default process values

`SliceSettings::for_printer` starts with:

- layer height and first layer 0.2 mm;
- line width 1.125 × nozzle (0.45 mm for a 0.4 nozzle), clamped in use to
  0.8–1.6 × nozzle;
- 2 walls, 3 top layers, 3 bottom layers;
- 20% lines infill at 45° with 90° alternation;
- supports off, 50° overhang threshold, 15% support density, 0.4 mm margin,
  0.2 mm Z clearance, 40 mm maximum bridge span;
- one skirt loop, 3 mm gap, no brim, centred on bed;
- perimeter 45 mm/s, infill 60 mm/s, travel 0.9 × max feedrate capped at
  200 mm/s, first layer 20 mm/s;
- retraction and temperatures from the profile;
- layer limit 20,000.

Changing the profile through the API starts from `for_printer(new)` and then
applies the remaining fields in the request, so changing a printer does not
silently keep a nozzle size or temperature from another machine unless the
request explicitly sends it.

## Material presets

The Studio also exposes three material presets for UI defaults:

| Id | Name | Nozzle | Bed | Fan | Density | Max volumetric |
|---|---|---:|---:|---:|---:|---:|
| `pla` | PLA | 210 °C | 60 °C | 100% | 1.24 g/cm³ | 15 mm³/s |
| `petg` | PETG | 240 °C | 80 °C | 50% | 1.27 g/cm³ | 10 mm³/s |
| `abs` | ABS | 250 °C | 100 °C | 20% | 1.04 g/cm³ | 11 mm³/s |

The slicing pipeline does not currently apply a material profile's
max-volumetric-speed limit; it reports filament mass using 1.24 g/cm³. The
presets are intentionally advisory until the engine has a material selection
step. This is documented rather than hidden.

## Estimation

Given the profile, a finished job reports:

- **Print time** from the simulator: each straight move is accelerated from rest
  to its feedrate (capped by the profile) and decelerated to rest; dwell and
  retraction time are added. There is no junction-speed planning, so times are
  conservative.
- **Filament length** from the parsed G-code's positive extrusion deltas.
- **Filament mass** = volume × 1.24 g/cm³ / 1000.
- **Build-volume fits** from the parsed moves, including the final lift, which
  is clamped to the remaining Z height.

The five-profile plausibility test runs a 15 mm cube on every profile and
requires a time between 30 s and 20,000 s, mass between 0.1 g and 200 g, no
out-of-bounds moves and a slice volume error below 0.1%. The acceptance suite
also runs a small cube on every profile end to end.
