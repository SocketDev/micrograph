# A replacement

Members `app`, `cli` and `lib` all use alpha, which uses beta. beta brings in gamma 1.0.0 for `app` and `cli`, but gamma 2.0.0 for `lib`.

- beta on gamma 1.0.0 (dependency 1) is beta's usual dependency in this workspace (§5 of [the spec](../../docs/facts-sbom.md) says how it is chosen), so alpha (2) points at it.
- `lib`'s group (group 1) lists a replacement (0): from beta on gamma 1.0.0 (dependency 1) to beta on gamma 2.0.0 (4). Reading `lib`'s tree, alpha's edge goes to 4 instead.
- So alpha is recorded once, not copied for `lib` because of a difference two levels down.
- `app` and `cli` have equal groups, so they share one group record (0).
- In the readable form the replacement reads `{ "from": 1, "to": 4 }`, by the workspace's dependency indices.
