# AGENTS.md

- Public repository
  - Everything here is public, git history included: code, comments,
    tests, fixtures, docs, commit messages and PR text.
  - Never add customer names or data, scan or org identifiers, internal
    hostnames, URLs or links, names of internal services, repositories,
    tasks or endpoints, internal metrics or measurements, incident details,
    or credentials.
  - Never add host-specific product logic or descriptions of how a host
    stores or serves data. The format, its algorithms and generic overlays
    belong here. Overlays several hosts exchange may live in a module of
    their own, apart from the format's own overlays; anything only one
    host needs stays in that host.
  - Test data is synthetic.
  - Fix a slip by rewriting the commit that introduced it before it is
    pushed. Once pushed, tell the maintainers instead of committing a
    removal.

- Code style
  - Prohibit implicit `any`, type casts, and
    `@ts-expect-error`/`@ts-ignore`/`@ts-nocheck`, including tests;
    declare types instead.
  - No inline dynamic imports.
  - Never create barrel-only `index.ts` files; add one `exports` subpath
    per module in `package.json`.
  - ES modules with `.js` import suffixes; modules import nothing from a
    host.
  - Zero comments by default; any comment is a terse non-obvious why,
    never restated code or PR/commit context.

- Format
  - `docs/rich-sbom.md` is the spec. A change to the format changes the
    spec in the same commit.
  - Model from the spec; never widen a type, fall back to a default or
    drop structure to make something fit.

- Testing
  - Tests are `*.vitest.ts` next to the module they test.
  - `pnpm run typecheck` and `pnpm test` pass before every commit.

- Git
  - Commits are signed.
  - Commit subjects ≤50 chars; bodies wrap at 72 columns; describe the
    effect, not jargon.
  - Agent commits: `Assisted-by: AGENT_NAME:MODEL_VERSION` per model,
    never `Co-Authored-By`.
  - Non-draft agent PR bodies begin with
    `LLM Description written by HARNESS:MODEL`, then `-----`.
  - On edits, keep human text above the marker verbatim; rewrite only the
    marker and below.
  - Agent GitHub comments and review replies begin with `[agent]`, unless
    the message was pre-reviewed in-thread or the user requested no
    prefix.
  - Pure automation triggers are attribution-exempt.
  - Changes reach `main` through pull requests.
