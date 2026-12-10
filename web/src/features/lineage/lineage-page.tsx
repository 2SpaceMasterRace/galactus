import { Notice } from "../../ui/notice.tsx";

/** Placeholder until this page is built; its mockup is in section 6 of the frontend expectations doc. */
export function LineagePage() {
  return (
    <Notice tone="neutral" title="Lineage is not built yet">
      It will draw a packed sequence as coloured document segments and show, for any segment, its
      source, dedup cluster, filter scores and mixture bucket. It needs the lineage endpoint from
      galactus serve, which does not exist yet.
    </Notice>
  );
}
