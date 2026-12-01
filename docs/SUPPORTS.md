# Supports and bridges

Layer uses a conservative, inspectable support model. It is a vertical column
model, not a tree-support or boolean-CSG support system.

## Overhang detection

For every triangle Layer computes the outward normal `n` and area. A triangle is
an overhang when:

```
n.z <= -cos(max_angle_deg)      and area >= min_area
and lowest_z > bed_epsilon
```

`max_angle_deg` is the maximum angle between the downward face normal and
straight down for which support is required. With the default 50°, faces whose
normals are within 50° of straight down are overhangs; vertical walls
(`n.z = 0`) and upward faces never are. Faces on the build plate are excluded.

Facets are sorted by triangle index. The projected triangle is made
counter-clockwise so footprint unions have a well-defined positive winding.

## Bridge classification

A downward facet is treated as a bridge when the layer immediately below it has
support material on both sides of a short gap:

- take the facet's XY bounding box;
- at the facet's centroid height, compute the part's horizontal spans on the
  layer below;
- find two spans inside the box with a gap between `min_bridge_span` (1 mm) and
  `bridge_max_span` (default 40 mm);
- repeat vertically at the centroid X.

If either axis qualifies, the facet is a bridge. This deliberately recognises
the common "two towers + shelf" and "two plates + span" cases and does not
pretend to classify arbitrary curved bridges. The test fixture is two 4 mm
towers, a 12 mm gap and a 20 × 12 × 3 mm shelf; the classifier marks the shelf's
bottom facets as bridges and the bridge paths span 12 mm at the first layer that
is printed above the towers.

## Support columns

Non-bridge facets are grouped by the **last layer whose top is at least
`z_clearance` below the facet's lowest Z**. Each group is:

1. projected to 2D;
2. unioned with positive winding (`resolve_region`);
3. expanded by `support_margin` (round offset);
4. reused for every layer at or below its start layer.

For each layer and active group, horizontal support scanlines are generated at
`spacing = support_line_width / support_density` (minimum 0.2 mm). For each
scanline, the part's spans at that height are expanded by `x_clearance` and
subtracted from the support spans. Paths shorter than 0.1 mm are dropped.
Duplicates between groups are removed by quantised endpoint key, and the final
list is sorted by Y then X. The per-layer cap is 20,000 paths; exceeding it is
reported.

This means:

- support never intersects the part at its own layer;
- support is always under a projected overhang footprint (plus margin);
- support can continue below an already-supported shelf, because columns are
  not boolean-subtracted from the part. This over-supports rather than
  under-supports.
- there is no support interface/roof or soluble support.

## Bridge paths

For each bridge facet, the bridge is printed on the first layer whose bottom is
at or above the facet's lowest Z. At that layer:

- take the layer below (the supporting layer);
- scan Y across the bridge bbox at one `line_width` spacing;
- for each pair of adjacent spans on the supporting layer, emit a straight
  bridge line from the end of the left span to the start of the right span when
  the gap is between 1 mm and `bridge_max_span` and lies inside the bridge bbox;
- each path records both anchors.

The engine writes these paths with role `Bridge`, slower than infill
(`min(infill_speed, 30)`) and with a full-width extrusion. They are printed
after the normal infill at that layer.

## Settings

| Setting | Default | Range |
|---|---:|---:|
| supports enabled | false | bool |
| overhang angle | 50° | 0–90 |
| support density | 0.15 | 0–1 |
| support margin | 0.4 mm | 0–5 |
| Z clearance | 0.2 mm | 0–2 |
| X clearance | max(0.4, line width) | fixed |
| max bridge span | 40 mm | 1–100 |
| min bridge span | 1 mm | fixed |

The Studio demo enables supports so the bracket shows the support role. The
support plan is included in the job (`job.supports`) with facets, per-layer
paths and bridge anchors, and the analysis reports support length/volume and
bridge count.

## Validation

The pipeline acceptance test requires:

- every support path midpoint lies inside the XY bounding box of a non-bridge
  overhang facet expanded by margin + line width;
- support layers are strictly below the overhang's lowest Z;
- no support midpoint is inside the part at that layer;
- bridge lengths are within the configured span range;
- the supporting layer is empty at the bridge midpoint and solid near an anchor.

These are invariants, not a claim of optimal support placement.
