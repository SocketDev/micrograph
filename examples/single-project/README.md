# A single project

One project, `.`, uses alpha and beta, which both use gamma.

- A single-package project is a workspace of one member, recorded by one producer.
- gamma's dependency record (4) is written once, and both alpha (5) and beta (6) point at it: equal nodes are one record.
- Records point back at earlier ones, so the document reads from packages up to the producer.
- The `definedAt` overlay says which file defines the member. In the compact form it is a record of its own, addressed by the path `[10, 9]` and a position under it; in the inlined form it sits on the member.
