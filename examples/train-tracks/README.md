# Train tracks

A local page where coloured trains run on a model railway, each reading the track through its own replacements. Edit the micrograph and the engine re-routes them.

```sh
pnpm run build:native && pnpm run build && node examples/train-tracks/server.ts
```

Then open http://127.0.0.1:4950/; `--port` picks another. Node runs `server.ts` by stripping its types (Node 22.18 or later). No dependencies: Node's `http`, one HTML page, SVG.

## The spec

`spec.json`, a spec of its own; `layout.json` is the default micrograph.

| Kind | Identity | Slots |
|---|---|---|
| `piece` | `name` | `next` → piece (optional), `branch` → piece (optional) |
| `replacement` | — | `from` → piece, `to` → piece |
| `train` | `colour` | `start` → piece (ordered), `replacements` → replacement (set) |
| `layout` | `name` | `track` → piece (set), `trains` → train (ordered) |

- **Walk `ride`:** from `train`, roots `start`, step `next`, rewritten through the train's `replacements`. A train reads each `next` naming a replacement's `from` as its `to`; its start is not rewritten.
- **Switches:** `branch` is a switch's diverging exit. No walk steps it: it is the track a replacement turns onto, and what the page's switch helper reads.
- **A replacement replaces a piece wherever the layout names it**, so a switch's straight exit is entered from that switch alone.
- **Rules:** T10 a layout has track, T11 a train starts somewhere, T12 no two of a train's replacements share a `from` and no `to` is a `from` (as in MicroSBOM's W12), T13 every cycle passes through `next` or `branch`, T14 forward references only within a cycle.
- **Subjects:** `ride` is `[layout, train, piece]`, in walk order: depth first from the start, each piece the first time it is reached.

## What it asks

| Query | Shows |
|---|---|
| `subjects(ride)` | each train's pieces, in walk order: the route list |
| `graph(paths(ride, nodes(train), nodes(piece)))` | the edges each train reads, the one closing its loop included; the trains move along these |
| `count(paths(ride, nodes(train), nodes(piece)))` | which trains read each piece: shared track |
| `nodes(piece) − ends(subjects(ride))` | track no train reads |
| `ends(at(subjects(ride), T)) − ends(at(subjects(ride), nodes(train) − T))` | pieces only colour `T` reads, `T` being `nodes(train, colour = $colour)` |

- **Loops:** walk order lists each piece once, so a route list stops where the train comes round again; the reading's graph holds the edge back, marked ↻.
- **Sidings:** a train whose reading has no edge on stops at the buffer, then starts again.
- **Jumps:** a replacement may name any piece. An edge between pieces that do not meet on the page is drawn dashed.

## Editing

- Pick a train, then click a switch (◆): the page adds or drops that train's replacement from the switch's `next` to its `branch`, and rewrites the JSON.
- Shift-click a piece to start the picked train there. **Add train** and **Remove train** edit the trains and the layout.
- Or edit the JSON. Each edit is validated, the engine rebuilt and every query run again. Problems are listed with their rule ids and lines.
- `track.js` places each piece of the default layout by its name; a piece it lacks is not drawn.

## The readout

- **Engine query time:** the engine's `stats.ms`, summed over the runs, subject listings included.
- **Validate:** the spec's rules (`validateGraph`); **engine rebuild:** the engine built over the new document, and its queries compiled.
- **Round trip:** the browser's fetch. **Edit → reroute:** from sending the edit to the frame that draws the new routes.
- **Document size:** as written and minified. **Server memory:** RSS and JS heap.
- **Engine memory per run:** the largest `held` of the runs against the engine's default limit, and the cache they `built` (query language §8, B5 and B6).
