// Number formatting for every count on screen. Output is short and fixed in
// shape so live counters in tabular digits do not change width while they tick.

const units = [
  { value: 1e12, suffix: "T" },
  { value: 1e9, suffix: "B" },
  { value: 1e6, suffix: "M" },
  { value: 1e3, suffix: "k" },
] as const;

/** 9_760_000 -> "9.76M", 48_213 -> "48.2k", 812 -> "812". Three significant digits. */
export const formatCount = (n: number): string => {
  if (!Number.isFinite(n)) return "-";
  const sign = n < 0 ? "-" : "";
  const abs = Math.abs(n);
  for (const { value, suffix } of units) {
    // Round first, so 999_950 becomes "1.00M" instead of "1000k".
    const scaled = Number((abs / value).toPrecision(3));
    if (scaled >= 1 && scaled < 1000) return `${sign}${trim(scaled)}${suffix}`;
    if (scaled >= 1000 && suffix === "T") return `${sign}${Math.round(scaled)}${suffix}`;
  }
  return `${sign}${Math.round(abs)}`;
};

const trim = (n: number): string =>
  n >= 100 ? n.toFixed(0) : n >= 10 ? n.toFixed(1) : n.toFixed(2);

/** 0.2917 -> "29.2%". */
export const formatShare = (share: number): string =>
  Number.isFinite(share) ? `${(share * 100).toFixed(1)}%` : "-";

/** 728_000 -> "12m 08s"; 41 minutes -> "41m 00s"; 2 hours -> "2h 00m". */
export const formatDuration = (ms: number): string => {
  if (!Number.isFinite(ms) || ms < 0) return "-";
  const seconds = Math.floor(ms / 1000);
  const pad = (n: number) => String(n).padStart(2, "0");
  if (seconds < 60) return `${seconds}s`;
  if (seconds < 3600) return `${Math.floor(seconds / 60)}m ${pad(seconds % 60)}s`;
  return `${Math.floor(seconds / 3600)}h ${pad(Math.floor(seconds / 60) % 60)}m`;
};

/** 2_147_483_648 -> "2.15 GB" (decimal units, as storage is reported). */
export const formatBytes = (bytes: number): string => {
  if (!Number.isFinite(bytes) || bytes < 0) return "-";
  if (bytes < 1000) return `${bytes} B`;
  const count = formatCount(bytes);
  const suffix = count.slice(-1);
  const name = { k: "kB", M: "MB", B: "GB", T: "TB" }[suffix];
  return name === undefined ? count : `${count.slice(0, -1)} ${name}`;
};

/** Exact integers with thousands separators, for offsets and positions: 1840 -> "1,840". */
export const formatExact = (n: number): string =>
  Number.isFinite(n) ? Math.round(n).toLocaleString("en-US") : "-";
