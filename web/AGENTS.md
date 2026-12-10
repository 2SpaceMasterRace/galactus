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

## Agent skills (section 7 of the frontend doc)

Pinned to commits in `.agents/skills.json`; `pnpm skills:check` (part of `pnpm check`) fails if a committed skill drifts from its pin. Only MIT-licensed skills are committed (licences in `.agents/licenses/`); the others come from repositories without a licence, so run `pnpm skills:fetch` to download them locally (gitignored). Never edit a skill in place: re-pin it, or write our own rule here or in `DESIGN.md`.

| Skill                                                                            | From                   | Use it for                                                                                                                     | Committed  |
| -------------------------------------------------------------------------------- | ---------------------- | ------------------------------------------------------------------------------------------------------------------------------ | ---------- |
| install-anti-slop                                                                | dmmulroy/anti-slop     | updating the vendored lint rules in `tools/oxlint/anti-slop/`                                                                  | yes        |
| adopt-better-result                                                              | dmmulroy/better-result | reading only: moving from try/catch to typed results; we use Effect, not better-result                                         | yes        |
| emil-design-eng                                                                  | emilkowalski/skills    | start here for motion and polish decisions                                                                                     | yes        |
| animate, choreograph, animation-performance                                      | emilkowalski/skills    | building one animation, coordinating several, keeping them in the frame budget                                                 | yes        |
| review-animations, remove-animations, find-animation-opportunities               | emilkowalski/skills    | review against the motion rules; keyboard-driven actions never animate                                                         | yes        |
| break-ui                                                                         | emilkowalski/skills    | worst-case data; extend `?fixture=stress` rather than one-off mocks                                                            | yes        |
| prototype                                                                        | emilkowalski/skills    | several switchable versions of one piece of UI                                                                                 | yes        |
| learn-taste                                                                      | emilkowalski/skills    | turning review corrections into rules in `DESIGN.md`                                                                           | yes        |
| frontend-design                                                                  | dmmulroy/.dotfiles     | design guidance only; it targets React                                                                                         | no (fetch) |
| feedback-loop, spec-planner, librarian, index-knowledge, vcs-detect, build-skill | dmmulroy/.dotfiles     | fast self-checks, specs, cross-library research, AGENTS.md generation                                                          | no (fetch) |
| ci                                                                               | davesnx/dotfiles       | read failing CI logs and fix the cause instead of retrying; stands in for `gh-fix-ci`, which is not in his public repositories | no (fetch) |

Skipped as the doc says: animate-expo, mobile-native, ask-sonner, pick-ui-library.

Translating React examples: several skills show `motion/react`, `useState` or `useEffect`. Here, motion is CSS transitions or the Web Animations API on the element a Solid component owns; per-frame values are written to `element.style` from a `ref`, never through signals or atoms; and every animation respects `prefers-reduced-motion`.
