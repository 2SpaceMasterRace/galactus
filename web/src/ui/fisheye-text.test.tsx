// @vitest-environment happy-dom
import { cleanup, render, within } from "@solidjs/testing-library";
import { userEvent } from "@testing-library/user-event";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it } from "vite-plus/test";
import { FisheyeText } from "./fisheye-text.tsx";

const text = "First sentence here. Second one follows. Third is next. Fourth ends it.";

const passages = (group: HTMLElement) => [...group.querySelectorAll<HTMLElement>("[data-passage]")];
const focused = (group: HTMLElement) =>
  passages(group).findIndex((span) => span.dataset["focus"] !== undefined);
const size = (span: HTMLElement | undefined) => Number.parseFloat(span?.style.fontSize ?? "NaN");

describe("FisheyeText", () => {
  afterEach(cleanup);
  it("keeps every word of the text and focuses the first passage", () => {
    const view = render(() => <FisheyeText text={text} label="Document d-1" />);
    const group = within(view.container).getByRole("group", { name: /Document d-1/ });
    expect(group.textContent).toBe(text);
    expect(focused(group)).toBe(0);
    const [first, second, , fourth] = passages(group);
    expect(size(first)).toBe(1);
    // Size falls off with distance from the focus, and never below the texture.
    expect(size(second)).toBeLessThan(1);
    expect(size(fourth)).toBeLessThan(size(second));
    expect(size(fourth)).toBeGreaterThanOrEqual(0.35);
  });

  it("arrow keys, Home and End move the focus and stop at the ends", async () => {
    const user = userEvent.setup();
    const view = render(() => <FisheyeText text={text} label="doc" />);
    const group = within(view.container).getByRole("group");
    group.focus();
    await user.keyboard("{ArrowDown}{ArrowDown}");
    expect(focused(group)).toBe(2);
    await user.keyboard("{ArrowDown}{ArrowDown}{ArrowDown}");
    expect(focused(group)).toBe(3);
    await user.keyboard("{Home}");
    expect(focused(group)).toBe(0);
    await user.keyboard("{ArrowUp}");
    expect(focused(group)).toBe(0);
    await user.keyboard("{End}");
    expect(focused(group)).toBe(3);
    expect(size(passages(group)[3])).toBe(1);
  });

  it("the pointer moves the focus to the passage under it", async () => {
    const user = userEvent.setup();
    const view = render(() => <FisheyeText text={text} label="doc" />);
    const group = within(view.container).getByRole("group");
    const third = passages(group)[2];
    if (third === undefined) throw new Error("expected four passages");
    await user.pointer({ target: third });
    expect(focused(group)).toBe(2);
  });

  it("a new document starts at its first passage again", async () => {
    const user = userEvent.setup();
    const [current, setCurrent] = createSignal(text);
    const view = render(() => <FisheyeText text={current()} label="doc" />);
    const group = within(view.container).getByRole("group");
    group.focus();
    await user.keyboard("{End}");
    expect(focused(group)).toBe(3);
    setCurrent("Another document. With two passages.");
    await Promise.resolve();
    expect(passages(within(view.container).getByRole("group"))).toHaveLength(2);
    expect(focused(within(view.container).getByRole("group"))).toBe(0);
  });
});
