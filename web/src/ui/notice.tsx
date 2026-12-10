import type { JSX } from "@solidjs/web";

const tones = {
  neutral: "border-rule bg-paper-raised",
  warning: "border-warning/50 bg-paper-raised",
  danger: "border-danger/50 bg-paper-raised",
} as const;

/** A designed empty, loading or error state: says what happened and what to do. */
export function Notice(props: {
  readonly tone: keyof typeof tones;
  readonly title: string;
  readonly children?: JSX.Element;
}) {
  return (
    <section
      role={props.tone === "neutral" ? "status" : "alert"}
      class={`max-w-prose border-l-4 px-4 py-3 ${tones[props.tone]}`}
    >
      <h2 class="font-sans text-sm font-semibold">{props.title}</h2>
      <div class="mt-1 font-serif text-[15px] leading-relaxed text-ink-muted">{props.children}</div>
    </section>
  );
}
