# Travel ordering

Layer generates toolpaths in a deterministic order, then optionally reorders
paths *within each role group* to reduce non-printing travel. The setting is
`optimize_travel` (default true), exposed as `optimizeTravel` in the API and
"Optimize travel" in the Studio.

## Why group by role

A layer is printed in this order:

1. skirt,
2. brim,
3. perimeters,
4. solid infill,
5. sparse infill,
6. supports,
7. bridges.

Mixing a support path between walls and infill could drag the nozzle across the
part, and reordering a skirt before walls would break adhesion conventions.
The optimiser therefore never crosses role boundaries. Within a group it may
reorder paths and reverse them.

## Algorithm

For each non-empty role group:

1. Measure the travel cost of the generated order from the current nozzle
   position: distance to each path's entry plus the distance from its exit to
   the next entry.
2. Build a greedy nearest-neighbour candidate:
   - for an open path, both endpoints are candidates; choose the nearer and
     reverse the point list if needed;
   - for a closed path, the entry and exit are the same point, and reversing
     moves the seam/start point to the old last vertex;
   - ties keep the earlier path;
3. Measure the candidate's cost.
4. Keep the candidate only if its cost is lower than the generated order.
   Otherwise keep the generated order.

The "never worse" check is important: a greedy walk can be worse than the
serpentine order that infill already produces. Layer's guarantee is
`candidate_cost < original_cost`, not "nearest neighbour is always best".

The optimiser is skipped above 1,500 paths in a layer (the O(n²) walk would
dominate slicing). Such layers keep generation order. No randomness, wall-clock
or hash-map iteration is involved; output remains deterministic.

## Closed path exit

A closed toolpath is emitted with an explicit final segment back to its first
point. The machine is therefore at the first point, not the last explicit
vertex, when the path ends. The writer and optimiser both use the first point as
the closed path's exit. A writer regression test constructs a closed square and
a nearby open path and asserts no extra retraction is introduced.

## Effect and measurement

The engine acceptance test runs the same cube with `optimize_travel` off and on.
It requires:

- identical path count and extrusion volume;
- identical slice hash;
- a different G-code hash;
- travel length no greater with optimisation.

Actual savings depend on the model. Serpentine infill is already efficient;
multiple islands, support groups and alternating solid layers benefit most.
Use `/api/stats` (`analysis.travelLength`, `analysis.travelTimeS`) or the
benchmark harness to measure a specific part.

## Retraction interaction

The writer emits a travel move and, if the travel distance exceeds
`retract_threshold`, a retract/prime pair. Shortest-path ordering reduces how
often that threshold is crossed. There is no z-hop, wipe or seam placement
control; seams follow each contour's canonical start (or the reversed end when
the optimiser flips a closed path).
