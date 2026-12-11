# A dependency cycle

Project `.` uses alpha, and alpha and beta depend on each other.

- alpha (dependency 0) points forward at beta (1): edges between the dependencies of one cycle are the exception to references within a block pointing back. A cycle's dependencies are numbered together.
- The builder records a cycle through a batch: it reserves each node before defining it.
- The macrograph numbers dependencies for this reason: a cycle cannot be written in place, but alpha (0) and beta (1) can name each other by index.
