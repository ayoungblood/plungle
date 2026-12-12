// Formatting of values for display and for downloads.
import type { Power, Tone } from "./types";

/** 146520000 -> "146.52000" (MHz, at least 5 decimals, 6 only when needed). Exact: integer math. */
export function formatMhz(hz: number): string {
  const whole = Math.floor(hz / 1_000_000);
  let fraction = String(hz % 1_000_000).padStart(6, "0");
  if (fraction.endsWith("0")) fraction = fraction.slice(0, 5);
  return `${whole}.${fraction}`;
}

export function formatKhz(hz: number): string {
  return `${hz / 1000} kHz`;
}

export function formatPower(power: Power | undefined): string {
  if (power === undefined || power === "default") return "default";
  return `${power.milliwatts / 1000} W`;
}

export function formatTone(tone: Tone | undefined): string {
  if (!tone) return "";
  return "ctcss" in tone ? `${tone.ctcss.toFixed(1)} Hz` : tone.dcs;
}

/** 18432 -> "18.0 KB". */
export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** "1 channel", "2 channels". */
export function plural(n: number, singular: string, pluralForm = `${singular}s`): string {
  return `${n} ${n === 1 ? singular : pluralForm}`;
}

/** Name for downloads derived from the loaded files: the zip or file name, or the folder name. */
export function sourceName(paths: string[]): string {
  const strip = (name: string) => name.replace(/\.[^./]+$/, "");
  const first = paths[0];
  if (first === undefined) return "codeplug";
  if (paths.length === 1) return strip(first.split("/").pop() ?? "codeplug") || "codeplug";
  const folders = new Set(paths.map((p) => (p.includes("/") ? p.split("/")[0] : "")));
  const [folder] = [...folders];
  if (folders.size === 1 && folder) return folder;
  return "codeplug";
}

/** Makes a string safe as a download file name (no path separators or control characters). */
export function safeFileName(name: string): string {
  // eslint-disable-next-line no-control-regex
  const cleaned = name.replace(/[\\/:*?"<>|\u0000-\u001f]+/g, "_").trim();
  return cleaned || "codeplug";
}
