// Gathering the user's files from pickers and drag-and-drop (including whole folders).
import type { NamedFile } from "./protocol";

/** Files from an <input type=file>. `webkitRelativePath` is set by folder pickers. */
export function fromInput(input: HTMLInputElement): NamedFile[] {
  return Array.from(input.files ?? [], (file) => ({ name: file.webkitRelativePath || file.name, file }));
}

/**
 * Files from a drop, walking dropped folders recursively. `webkitGetAsEntry` must be called
 * synchronously inside the drop event (before any `await`) or the items become invalid, so all
 * entries are grabbed first and walked afterwards.
 */
export async function fromDrop(data: DataTransfer): Promise<NamedFile[]> {
  const entries: FileSystemEntry[] = [];
  for (const item of Array.from(data.items)) {
    if (item.kind !== "file") continue;
    const entry = item.webkitGetAsEntry?.();
    if (entry) entries.push(entry);
  }
  if (entries.length === 0) {
    // A browser without entry support: plain files only (folders can't be read this way).
    return Array.from(data.files, (file) => ({ name: file.name, file }));
  }
  const out: NamedFile[] = [];
  for (const entry of entries) await walk(entry, "", out);
  return out;
}

async function walk(entry: FileSystemEntry, prefix: string, out: NamedFile[]): Promise<void> {
  if (entry.isFile) {
    const file = await new Promise<File>((ok, fail) => (entry as FileSystemFileEntry).file(ok, fail));
    out.push({ name: prefix + entry.name, file });
  } else if (entry.isDirectory) {
    const reader = (entry as FileSystemDirectoryEntry).createReader();
    // readEntries returns at most ~100 entries per call; loop until it returns an empty batch.
    for (;;) {
      const batch = await new Promise<FileSystemEntry[]>((ok, fail) => reader.readEntries(ok, fail));
      if (batch.length === 0) break;
      for (const child of batch) await walk(child, `${prefix}${entry.name}/`, out);
    }
  }
}

/** True when a drag carries files (as opposed to dragged text or page elements). */
export function dragHasFiles(ev: DragEvent): boolean {
  return Array.from(ev.dataTransfer?.types ?? []).includes("Files");
}
