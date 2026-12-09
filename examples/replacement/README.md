# A replacement

Members `app`, `cli` and `lib` all use alpha, which uses beta. beta brings in gamma 1.0.0 for `app` and `cli`, but gamma 2.0.0 for `lib`.

- beta on gamma 1.0.0 (6) is beta's usual dependency in this workspace (§5 of [the spec](../../docs/rich-sbom.md) says how it is chosen), so alpha (7) points at it.
- `lib`'s group (12) lists a replacement (10): from beta on gamma 1.0.0 (6) to beta on gamma 2.0.0 (9). Reading `lib`'s tree, alpha's edge goes to 9 instead.
- So alpha is recorded once, not copied for `lib` because of a difference two levels down.
- `app` and `cli` have equal groups, so they share one group record (11).
- In the inlined form the replacement reads `{ "from": 1, "to": 4 }`, by the workspace's dependency indices.
