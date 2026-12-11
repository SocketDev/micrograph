# A single project

One project, `.`, uses alpha and beta, which both use gamma.

- A single-package project is a workspace of one member, recorded by one producer.
- gamma's dependency record (dependency 0) is written once, and both alpha (1) and beta (2) point at it: equal nodes are one record.
- Each record names records of earlier blocks, or earlier ones of its own, so the document reads from packages up to the producer.
- The `definedAt` overlay says which file defines the member. In the micrograph it is a record of its own, addressed by the path `[0, 0]`, producer 0's workspace 0, and a position under it, holding item 0 of its space, whose `file` has a record of its own; in the macrograph it sits on the member.
