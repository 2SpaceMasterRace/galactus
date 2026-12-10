// @vitest-environment happy-dom
import { render, screen } from "@solidjs/testing-library";
import { describe, expect, it } from "vite-plus/test";
import { ColorChip } from "./color-chip.tsx";

describe("ColorChip", () => {
  it("is labelled, so colour is never the only signal", () => {
    render(() => <ColorChip slot={3} label="run r-004 colour" />);
    const chip = screen.getByRole("img", { name: "run r-004 colour" });
    expect(chip.getAttribute("style")).toContain("var(--run-3)");
  });
});
