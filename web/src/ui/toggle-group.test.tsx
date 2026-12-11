// @vitest-environment happy-dom
import { render, screen } from "@solidjs/testing-library";
import { userEvent } from "@testing-library/user-event";
import { createSignal } from "solid-js";
import { describe, expect, it } from "vite-plus/test";
import { ToggleGroup } from "./toggle-group.tsx";

const options = [
  { value: "text", label: "text" },
  { value: "decisions", label: "decisions" },
] as const;

describe("ToggleGroup", () => {
  it("selects the pressed option and never ends up with none", async () => {
    const user = userEvent.setup();
    const [view, setView] = createSignal<"text" | "decisions">("text");
    render(() => <ToggleGroup label="View" options={options} value={view()} onChange={setView} />);
    await user.click(screen.getByRole("button", { name: "decisions", pressed: false }));
    expect(view()).toBe("decisions");
    expect(screen.getByRole("button", { name: "decisions" }).getAttribute("aria-pressed")).toBe(
      "true",
    );
    // Pressing the selected option again must not clear the selection.
    await user.click(screen.getByRole("button", { name: "decisions" }));
    expect(view()).toBe("decisions");
  });
});
