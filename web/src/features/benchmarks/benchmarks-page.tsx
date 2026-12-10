import { Notice } from "../../ui/notice.tsx";

/** Placeholder until this page is built; its mockup is in section 6 of the frontend expectations doc. */
export function BenchmarksPage() {
  return (
    <Notice tone="neutral" title="No benchmark results yet">
      This page will show throughput, scaling and peak memory against other libraries, each number
      next to the check that makes it honest: same input, same output, verified. Nothing is shown
      until real measurements exist.
    </Notice>
  );
}
