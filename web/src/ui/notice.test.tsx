// @vitest-environment happy-dom
import { render, screen } from "@solidjs/testing-library";
import { describe, expect, it } from "vite-plus/test";
import { Notice } from "./notice.tsx";

describe("Notice", () => {
  it("announces errors as alerts and other states politely", () => {
    render(() => (
      <>
        <Notice tone="danger" title="Lost connection">
          Retrying in 2 s.
        </Notice>
        <Notice tone="neutral" title="No events yet">
          The funnel appears with the first event.
        </Notice>
      </>
    ));
    expect(screen.getByRole("alert").textContent).toContain("Retrying in 2 s.");
    expect(screen.getByRole("status").textContent).toContain("No events yet");
  });
});
