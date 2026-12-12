# Interactive explorer

A local page that composes MicroSBOM files at runtime and asks the engine relational questions about the result.

```sh
pnpm run build:native && pnpm run build && node examples/interactive/server.ts [files…]
```

Then open http://127.0.0.1:4949/. Node runs `server.ts` by stripping its types (Node 22.18 or later).

- **Load files…** uploads one or more MicroSBOM files (micrograph or macrograph text) to the local server, which composes each into what is loaded (spec §6). Dropping files on the page does the same.
- **Demo** composes a synthetic monorepo of a few thousand packages; **Clear** empties the model.
- Files named on the command line are composed at start; with none, the demo is.
- Uploads are bounded (`MAX_UPLOAD`) and refused unless they read as a MicroSBOM.
- `examples/interactive/data/` is ignored by git, for local files.
- No dependencies: Node's `http`, one HTML page, a canvas and SVG.

## What it shows

- **Per add:** read, compose, write and view times, server RSS, and the composed micrograph's raw and brotli size and SHA-256. Files composed in any order, or a file added twice, give the same digest.
- **Hover a dot:** `dependents`, `dependencies` and `dropped` of the package.
- **Click or search:** where the package is used (groups by project and member, production or development), which direct dependencies bring it in (`introducedBy`), where members declare it (`declarations`), why it is here (`why`), what drops out without it, path counts per member, direct dependents.
- A project is a producer, named by its `source`.

Development groups are marked by a host overlay, `example.development` on `group`, never by a group's name (spec §7). A file without it gets no production or development split.
