# Lightning

A local page that fires a burst of path queries at the engine on every strike and draws each answer as a bolt.

```sh
pnpm run build:native && pnpm run build && node examples/lightning/server.ts
```

Then open http://127.0.0.1:4951/. Node runs `server.ts` by stripping its types (Node 22.18 or later). `--seed` changes the sky, `--port` the port.

## The sky

[`spec.json`](spec.json) declares four kinds; the server generates a micrograph of them from a seed, validates it and builds the engine once.

| Kind | Slots | Holds |
|---|---|---|
| `cell` | `down` (set of cells) | a layered graph from the top row to the ground, named `layer.column` |
| `replacement` | `from`, `to` (cells) | a sideways hop to a cell of the same layer |
| `bolt` | `start` (a top cell), `replacements` | one per shade and top cell; every bolt of a shade lists the same replacements |
| `sky` | `cells`, `bolts`, `ground` | the root; `ground` lists the cells a bolt can strike |

The walk `strike` starts at a bolt's `start`, steps `down` and rewrites through its `replacements`, so bolts of different shades fork where their replacements differ.

## A strike

The strike point sweeps along the top; the page strikes from the top cell nearest to it. One plan, compiled once, runs per shade with two params:

```
shortest(k: 1, paths(strike,
  sources: nodes(bolt, shade = $shade) ∩ listers(nodes(cell, name = $top), bolt, start),
  targets: follow(nodes(sky), ground)))
```

- Each run gives one shortest path per ground cell the bolt reaches.
- The main channel is the first of them in path order: fewest cells, so the highest ground in reach. Towers draw strikes.
- Branches are where up to three other paths leave the main channel, drawn for a few cells.
- Runs go one after another: the engine answers one query at a time, and a queued run's `ms` would include its wait.

## The readout

- **Strike, engine time:** the engine's own `stats.ms`, summed over the strike's queries.
- **Strike, server:** wall time for the whole burst; **round trip** adds HTTP and JSON.
- **Per query** and **queries per second**, from the same burst.
- **Along the paths:** distinct cells and edges on every path the strike's queries found; the table splits them per bolt.
- **Engine held, built:** the most one query held (query language §8 B5) against its memory limit, and the cache the strike built (B6).
- **Server RSS** and heap.
- **Whole graph:** every record of the document and its `down` edges; **Document:** its size.
- **Startup:** validating the document and building the engine.
