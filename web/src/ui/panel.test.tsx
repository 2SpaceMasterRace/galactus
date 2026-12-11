// @vitest-environment happy-dom
import { render, screen } from "@solidjs/testing-library";
import { describe, expect, it } from "vite-plus/test";
import { Panel } from "./panel.tsx";

describe("Panel", () => {
  it("titles its region with a heading", () => {
    render(() => (
      <Panel title="Throughput (docs/s)">
        <p>chart</p>
      </Panel>
    ));
    expect(screen.getByRole("heading", { name: "Throughput (docs/s)" })).toBeTruthy();
  });
});
