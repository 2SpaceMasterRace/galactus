// @vitest-environment happy-dom
import { render, screen } from "@solidjs/testing-library";
import { describe, expect, it } from "vite-plus/test";
import { Meter } from "./meter.tsx";

describe("Meter", () => {
  it("clamps the value into [0, 1] for assistive technology", () => {
    render(() => <Meter value={1.7} label="kept" />);
    expect(screen.getByRole("meter", { name: "kept" }).getAttribute("aria-valuenow")).toBe("1");
  });
});
