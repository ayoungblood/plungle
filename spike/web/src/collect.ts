// Gathering files from pickers and drag-and-drop (including folders).
import type { NamedFile } from "./protocol";

/** Files from <input type=file> (webkitRelativePath is set for folder pickers). */
export function fromInput(input: HTMLInputElement): NamedFile[] {
  return Array.from(input.files ?? [], (file) => ({ name: file.webkitRelativePath || file.name, file }));
}

/**
 * Files from a drop. webkitGetAsEntry must be called synchronously during the event, before
 * any await, or the items become invalid; so grab all entries first, then walk them.
 */
export async function fromDrop(dt: DataTransfer): Promise<NamedFile[]> {
  const entries: FileSystemEntry[] = [];
  for (const item of Array.from(dt.items)) {
    if (item.kind !== "file") continue;
    const entry = item.webkitGetAsEntry?.();
    if (entry) entries.push(entry);
  }
  if (entries.length === 0) {
    // Browser without entry support: plain files only (folders can't be read this way).
    return Array.from(dt.files, (file) => ({ name: file.name, file }));
  }
  const out: NamedFile[] = [];
  for (const e of entries) await walk(e, "", out);
  return out;
}

async function walk(entry: FileSystemEntry, prefix: string, out: NamedFile[]): Promise<void> {
  if (entry.isFile) {
    const file = await new Promise<File>((ok, err) => (entry as FileSystemFileEntry).file(ok, err));
    out.push({ name: prefix + entry.name, file });
  } else if (entry.isDirectory) {
    const reader = (entry as FileSystemDirectoryEntry).createReader();
    // readEntries returns at most ~100 entries per call; loop until it returns an empty batch.
    for (;;) {
      const batch = await new Promise<FileSystemEntry[]>((ok, err) => reader.readEntries(ok, err));
      if (batch.length === 0) break;
      for (const child of batch) await walk(child, `${prefix}${entry.name}/`, out);
    }
  }
}
