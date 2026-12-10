// @vitest-environment happy-dom
import { fireEvent, render, screen } from "@solidjs/testing-library";
import { describe, expect, it } from "vite-plus/test";
import { Button } from "./button.tsx";

describe("Button", () => {
  it("runs its command on click and names symbol-only buttons", () => {
    let clicks = 0;
    render(() => (
      <Button onClick={() => (clicks += 1)} label="Next sequence" shortcut="J">
        {">"}
      </Button>
    ));
    const button = screen.getByRole("button", { name: "Next sequence" });
    fireEvent.click(button);
    expect(clicks).toBe(1);
    expect(button.getAttribute("aria-keyshortcuts")).toBe("J");
  });

  it("does nothing while disabled", () => {
    let clicks = 0;
    render(() => (
      <Button onClick={() => (clicks += 1)} disabled>
        Save
      </Button>
    ));
    fireEvent.click(screen.getByRole("button", { name: "Save" }));
    expect(clicks).toBe(0);
  });
});
