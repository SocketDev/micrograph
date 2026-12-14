# A dependency cycle

Project `.` uses alpha, and alpha and beta depend on each other.

- The walk numbering dependencies (§6) enters alpha, then beta, and numbers beta first (0), as it is still following alpha (1). So beta points forward at alpha.
- The builder records a cycle through a batch: it reserves each node before defining it.
- The readable form numbers dependencies for this reason: a cycle cannot be written in place, but alpha (1) and beta (0) can name each other by index.
