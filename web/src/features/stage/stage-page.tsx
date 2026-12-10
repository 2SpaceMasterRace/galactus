import { Notice } from "../../ui/notice.tsx";

/** Placeholder until this page is built; its mockup is in section 6 of the frontend expectations doc. */
export function StagePage() {
  return (
    <Notice tone="neutral" title="Stage notebooks are not built yet">
      Each stage will open with a short explanation, its inputs above the charts they control, and
      linked histograms over DuckDB. They need the table WebSocket and per-stage queries from
      galactus serve, which do not exist yet.
    </Notice>
  );
}
