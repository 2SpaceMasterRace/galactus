# TypeScript development checks

The [TypeScript workflow](../../../.github/workflows/typescript.yml) runs alongside Rust and Python. The fast checks use Node without starting the Python server, building Rust, or opening a browser.

Use the Node version in [`web/.node-version`](../../../web/.node-version) and the pnpm version in [`web/package.json`](../../../web/package.json). From the repository root:

```sh
cd web
pnpm install --frozen-lockfile
pnpm check
```

`pnpm check` runs `pnpm format:check`, `pnpm lint`, `pnpm typecheck`, and `pnpm test`. CI runs the same commands in separate steps so setup, static checks, and test times are visible. Use `pnpm exec vp fmt <file>` to format a file or `pnpm test <file>` to run a single test file. Once dependencies are installed, the shared `pre-commit` hook checks formatting and lints staged TypeScript and JavaScript files.

## Lint and type policy

- **Keep evidence in the type.** Decode `unknown` at the input boundary into a named type. Oxlint rejects `Record<string, unknown>`, `any`, non-null assertions, and type assertions other than `as const`. For a necessary assertion, use a narrow suppression with a `SAFETY:` explanation. `@ts-expect-error` needs a reason.
- **Keep import directions clear.** Modules in `web/src/tracking/` only import other tracking modules. Pages in `web/src/pages/` read through state instead of importing services directly, and do not import other pages.
- **Model failures and states.** Use a discriminated union and an exhaustive match when variants carry different data. Use Effect tagged errors for failures callers can handle. The selected [anti-slop rules](https://github.com/dmmulroy/anti-slop/tree/63dbb09f73438e550a6991dc6d778f979ffbf183) reject manual `_tag` branches and module mocking. Tests can supply a test service or clock instead.
- **Keep the compiler separate.** Oxlint uses syntax-only rules; `pnpm typecheck` runs the native TypeScript 7 compiler. Use Vitest and fast-check for logic that can run without a browser.

## Browser verification

The separate Bombadil job builds the replay app when `web/index.html` exists and runs browser properties once `web/tests/bombadil/specification.ts` is present. Replay mode uses committed fixtures instead of the live API. To reproduce locally after those entry points exist, run these commands from `web/`:

```sh
pnpm run build --mode replay
pnpm exec vp preview --host 127.0.0.1 --port 4173 --strictPort
```

In another terminal in `web/`, with Chromium installed:

```sh
pnpm dlx @antithesishq/bombadil@0.8.1 browser test --headless \
    --time-limit=45s --width=1280 --height=900 --exit-on-violation \
    http://127.0.0.1:4173 tests/bombadil/specification.ts
```

For a PR that changes a page, ask an agent to use computer use on the replay app and walk through the changed flow. Record what it tried and what happened; include reproduction steps and a screenshot when something looks wrong.

`TypeScript checks` is required on PRs. Bombadil is separate, and no reviewer approval is required.
