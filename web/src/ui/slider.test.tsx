// @vitest-environment happy-dom
import { render, screen } from "@solidjs/testing-library";
import { userEvent } from "@testing-library/user-event";
import { createSignal } from "solid-js";
import { describe, expect, it } from "vite-plus/test";
import { Slider } from "./slider.tsx";

describe("Slider", () => {
  it("moves one step per arrow key and reads out the described value", async () => {
    const user = userEvent.setup();
    const [value, setValue] = createSignal(1);
    render(() => (
      <Slider
        label="Version"
        min={0}
        max={2}
        value={value()}
        onChange={setValue}
        describe={(v) => `version ${v + 1} of 3`}
      />
    ));
    // Kobalte pairs the focusable thumb with a hidden range input for forms.
    const thumb = screen.getAllByRole("slider").find((element) => element.tagName === "SPAN");
    if (thumb === undefined) throw new Error("no slider thumb");
    expect(thumb.getAttribute("aria-valuetext")).toBe("version 2 of 3");
    thumb.focus();
    await user.keyboard("{ArrowRight}");
    expect(value()).toBe(2);
    expect(thumb.getAttribute("aria-valuetext")).toBe("version 3 of 3");
    // The end of the range holds.
    await user.keyboard("{ArrowRight}");
    expect(value()).toBe(2);
    await user.keyboard("{Home}");
    expect(value()).toBe(0);
  });
});
