```text
 PR / push to main
       |
       +-- Kernel checks            required
       +-- Python checks            required
       +-- TypeScript checks        required
       |     |
       |     +-- Pinned Node + pnpm, frozen install
       |     +-- Oxfmt + syntax-only Oxlint
       |     +-- Native TypeScript 7
       |     +-- Vitest + fast-check
       |
       +-- Bombadil browser checks  separate
             |
             +-- Build and serve the replay app once it exists
             +-- Explore it when a Bombadil spec exists
             +-- Save the trace if a property fails

 Local             pnpm check; staged web files go through Oxfmt and Oxlint.
 UI change review  Agent walks through the changed flow with computer use.
```
