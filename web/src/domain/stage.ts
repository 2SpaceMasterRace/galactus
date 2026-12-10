/** Pipeline stages, in execution order. */
export const stages = [
  "extract",
  "dedup",
  "filters",
  "decontam",
  "mix",
  "tokenize",
  "pack",
] as const;

export type Stage = (typeof stages)[number];

export const isStage = (u: unknown): u is Stage => stages.some((stage) => stage === u);

/** Position of a stage in the pipeline; used to sort funnel rows. */
export const stageIndex = (stage: Stage): number => stages.indexOf(stage);
