# Socket Rich SBOM

The Socket Rich SBOM format and its helpers.

- Hosts check this repository out as a git submodule and use it as a pnpm workspace package, `@socketsecurity/rich-sbom`.
- Modules import nothing from their host. A host that needs to keep its event loop turning during long walks calls `setYieldHook` once at startup.

## Development

- `pnpm install`, then `pnpm run typecheck` and `pnpm test`.
- Requires Node 22.12 or later, so CommonJS hosts can `require()` the ES modules.
