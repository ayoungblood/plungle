// Diagnostics as downloadable text and CSV (for bug reports), and shared formatting helpers.
import type { Diagnostic, ItemKind, Severity } from "./types";

export const DOCS_URL = "https://github.com/ayoungblood/plungle/blob/main/docs/diagnostics.md";

/** Link to a code's section in docs/diagnostics.md (GitHub anchors are the lowercase heading). */
export function docsLink(code: string): string {
  return `${DOCS_URL}#${code.toLowerCase()}`;
}

export const SEVERITIES: Severity[] = ["error", "warning", "info"];

const SEVERITY_LABEL: Record<Severity, [string, string]> = {
  error: ["Error", "Errors"],
  warning: ["Warning", "Warnings"],
  info: ["Info", "Info"],
};
export function severityLabel(severity: Severity, count = 1): string {
  return SEVERITY_LABEL[severity][count === 1 ? 0 : 1];
}

const KIND_NOUN: Record<ItemKind, string> = {
  channel: "channel",
  zone: "zone",
  scan_list: "scan list",
  talkgroup: "talkgroup",
  talkgroup_list: "talkgroup list",
  radio_id: "radio ID",
  band: "band",
};

/** "channel \"Simplex\"", "file Channels.csv", or "General": the heading an entry is grouped under. */
export function itemLabel(d: Diagnostic): string {
  const loc = d.location;
  if (loc?.item) return `${KIND_NOUN[loc.item.kind] ?? loc.item.kind} "${loc.item.name}"`;
  if (loc?.file) return `File ${loc.file}`;
  return "General";
}

/** "Channels.csv:12 [Rx Frequency] (field)": where in the CPS files, if known. */
export function sourceLocation(d: Diagnostic): string {
  const loc = d.location;
  if (!loc) return "";
  const parts: string[] = [];
  if (loc.file) parts.push(loc.line !== undefined ? `${loc.file}:${loc.line}` : loc.file);
  else if (loc.line !== undefined) parts.push(`line ${loc.line}`);
  if (loc.column) parts.push(`[${loc.column}]`);
  if (loc.field) parts.push(`(${loc.field})`);
  return parts.join(" ");
}

export function severityCounts(diags: Diagnostic[]): Record<Severity, number> {
  const counts: Record<Severity, number> = { error: 0, warning: 0, info: 0 };
  for (const d of diags) counts[d.severity]++;
  return counts;
}

export function countsSummary(diags: Diagnostic[]): string {
  const c = severityCounts(diags);
  return SEVERITIES.map((s) => `${c[s]} ${severityLabel(s, c[s]).toLowerCase()}`).join(", ");
}

/** Plain-text report, one entry per diagnostic. */
export function toText(title: string, diags: Diagnostic[]): string {
  const lines = [title, `${countsSummary(diags)}`, ""];
  for (const d of diags) {
    const where = [sourceLocation(d), d.location?.item ? itemLabel(d) : ""].filter(Boolean).join(" ");
    lines.push(`${d.severity}[${d.code}]${where ? ` ${where}` : ""}: ${d.message}`);
    if (d.change) lines.push(`  change: ${d.change.before} -> ${d.change.after}`);
    if (d.help) lines.push(`  help: ${d.help}`);
  }
  return lines.join("\r\n") + "\r\n";
}

const CSV_COLUMNS = [
  "severity",
  "code",
  "message",
  "file",
  "line",
  "column",
  "item_kind",
  "item_id",
  "item_name",
  "field",
  "before",
  "after",
  "help",
];

/** One CSV cell. Quotes when needed, and defuses spreadsheet formulas ("=...", "+...", etc.). */
export function csvCell(value: string | number | undefined): string {
  let text = value === undefined ? "" : String(value);
  if (/^[=+\-@\t\r]/.test(text) && typeof value === "string") text = `'${text}`;
  return /[",\r\n]/.test(text) ? `"${text.replace(/"/g, '""')}"` : text;
}

export function toCsv(diags: Diagnostic[]): string {
  const rows = diags.map((d) =>
    [
      d.severity,
      d.code,
      d.message,
      d.location?.file,
      d.location?.line,
      d.location?.column,
      d.location?.item?.kind,
      d.location?.item?.id,
      d.location?.item?.name,
      d.location?.field,
      d.change?.before,
      d.change?.after,
      d.help,
    ]
      .map(csvCell)
      .join(","),
  );
  return [CSV_COLUMNS.join(","), ...rows].join("\r\n") + "\r\n";
}
