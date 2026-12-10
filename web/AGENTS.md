# Galactus web: notes for agents

Read the frontend expectations doc before changing code; it is the source of truth for stack, layering and design.

- Install: `pnpm install --frozen-lockfile`. Run all checks: `pnpm check`.
- Develop without a backend: `pnpm dev:replay` plays `tests/fixtures/synthetic/events.jsonl`. That log is **synthetic**; never quote its numbers as results.
- The event contract lives in `../schemas/events.schema.json` (a DRAFT until the backend publishes its own). After changing it run `pnpm gen:schemas`; never edit `src/schema/generated/`.
- Layering is enforced by `tools/oxlint/import-boundaries.ts`; a wrong import fails lint. Features read `state/` atoms, never `services/`.
- Branch on tagged unions with Effect `Match` or `Predicate.isTagged`; the anti-slop rules reject manual `_tag` comparisons in `src/`.
- Browser properties: `tests/bombadil/specification.ts`, run against `pnpm run build --mode replay`.
- Browser checks: `pnpm test:e2e` (axe, keyboard, stress, performance) and `pnpm budget:bundle`, both after a replay build. Worst-case data: `?fixture=stress`; instant replay: `?pace=0`.
- Design corrections from review go into `DESIGN.md` as rules.
