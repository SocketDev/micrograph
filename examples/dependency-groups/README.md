# Dependency groups and an overlay on a use

Project `.` has two groups: `main` uses alpha, and `test` uses checker, which uses alpha.

- alpha's dependency record (3) is shared by both groups: nothing in it says which group reached it.
- Each place a group reaches a dependency is its own subject, a use. The host overlay `example.optional` is on `test`'s use of alpha only, so `main`'s use of alpha has no value.
- In the micrograph the overlay record's scope `[9, 8, 7, 6]` is the `test` group. Its uses are checker then alpha, in walk order, and `at: [1]` picks the second.
- In the macrograph the value is in `test`'s `uses`, under alpha's index, 0.
- The host registers `example.optional` in its own registry, beside MicroSBOM's own overlays. The document declares it (10), and its record names that declaration.
