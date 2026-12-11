# Composing two producers

Two tools each record a project on their own: `tool-one`'s project uses alpha and `tool-two`'s uses beta, and both alpha and beta use gamma. Each writes its own document; `build.ts` loads both and composes them.

- The composed document has both producers (13, 14), each with its own workspace.
- gamma's package (3) and its dependency record (4) are written once: nodes equal across inputs merge.
- The two members are both keyed `.`, but they are two records (9, 10), as their groups differ.
- Each input's `producer` overlay is carried onto the composed document, in one record, its values items of one space.
- Composing in either order, or composing a document with itself, gives the same bytes.
