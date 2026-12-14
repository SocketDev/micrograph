# A shared overlay type

alpha 1.0.0 and alpha 1.1.0 are both affected by advisory EX-1, and beta by EX-2.

- The host registers `example.advisory` as a shared type and `example.affects`, an overlay on packages, as one whose values are of it.
- The document declares both (declarations 0, 1); `example.affects`'s declaration uses `example.advisory`'s.
- Each advisory is an item of the type's space, written once: one record per member (overlays 0, 1), item *i* being subject *i*.
- `example.affects` holds item numbers instead of values: both alphas hold item 0, beta item 1.
- The readable form writes each advisory in full in every value that holds it, so EX-1 appears twice.
- Package values are listed after the producers, under `packages`, as a package occurs in many places.
