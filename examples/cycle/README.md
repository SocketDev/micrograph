# A dependency cycle

Project `.` uses alpha, and alpha and beta depend on each other.

- alpha (3) points forward at beta (4): edges between the dependencies of one cycle are another exception to references pointing back. A cycle's dependencies are numbered together.
- The builder records a cycle through a batch: it reserves each node before defining it.
- The inlined form numbers dependencies for this reason: a cycle cannot be written in place, but alpha (0) and beta (1) can name each other by index.
