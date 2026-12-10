// @vitest-environment happy-dom
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import { Tooltip } from "./tooltip.tsx";

describe("Tooltip", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("waits before the first tooltip opens", async () => {
    render(() => (
      <Tooltip content="synthetic-live-run-with-a-long-name">synthetic-live-run…</Tooltip>
    ));
    const trigger = screen.getByText("synthetic-live-run…");
    fireEvent.pointerEnter(trigger, { pointerType: "mouse" });
    await vi.advanceTimersByTimeAsync(300);
    expect(screen.queryByRole("tooltip")).toBeNull();
    await vi.advanceTimersByTimeAsync(150);
    expect(screen.getByRole("tooltip").textContent).toBe("synthetic-live-run-with-a-long-name");
  });

  it("opens on keyboard focus too", async () => {
    render(() => <Tooltip content="full value">trunc…</Tooltip>);
    const trigger = screen.getByText("trunc…");
    expect(trigger.getAttribute("tabindex")).toBe("0");
    // Keyboard focus is deliberate, so it opens without the hover delay.
    fireEvent.focus(trigger);
    await vi.advanceTimersByTimeAsync(0);
    expect(screen.getByRole("tooltip").textContent).toBe("full value");
  });

  it("opens a neighbour at once right after another closed", async () => {
    render(() => (
      <>
        <Tooltip content="first full">first…</Tooltip>
        <Tooltip content="second full">second…</Tooltip>
      </>
    ));
    await vi.advanceTimersByTimeAsync(1000);
    const first = screen.getByText("first…");
    fireEvent.pointerEnter(first, { pointerType: "mouse" });
    await vi.advanceTimersByTimeAsync(450);
    fireEvent.pointerLeave(first, { pointerType: "mouse" });
    await vi.advanceTimersByTimeAsync(50);
    expect(screen.queryByRole("tooltip")).toBeNull();
    fireEvent.pointerEnter(screen.getByText("second…"), { pointerType: "mouse" });
    // Far inside the 400 ms first-open delay: only the skip rule can open it now.
    await vi.advanceTimersByTimeAsync(50);
    expect(screen.getByRole("tooltip").textContent).toBe("second full");
  });
});
