# A shared overlay body

alpha 1.0.0 and alpha 1.1.0 are both affected by advisory EX-1, and beta by EX-2.

- The host registers `example.advisory` as a body name and `example.affects`, an overlay on packages, as one that references it.
- Each advisory is written once, as a body record (11, 12) with a `name` and a `value` and no scope.
- `example.affects` holds positions of bodies instead of values: both alphas point at 11, beta at 12.
- The inlined form writes each body's value in full in every value that references it, so EX-1 appears twice.
- Package values are listed after the producers, under `packages`, as a package occurs in many places.
