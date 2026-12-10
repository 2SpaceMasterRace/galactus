import { Notice } from "../../ui/notice.tsx";

/** Placeholder until this page is built; its mockup is in section 6 of the frontend expectations doc. */
export function ComparePage() {
  return (
    <Notice tone="neutral" title="Compare is not built yet">
      Select two or more runs in the rail to overlay them on every panel, with a config diff that
      shows only the keys that differ. It needs each run's recipe from the REST API, which does not
      exist yet.
    </Notice>
  );
}
