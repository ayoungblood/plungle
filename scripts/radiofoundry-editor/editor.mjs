// Opens qdmr YAML files in the live RadioFoundry Codeplug Editor and saves what it writes back.
//
//   node scripts/radiofoundry-editor/editor.mjs <out dir> <file.yaml | NEW>...
//
// For each file: a fresh headless Chrome profile (so no draft carries over) loads the editor with
// error reports turned off (?reporting=0), Open File reads the file, and Save > qdmr YAML (.yaml)
// writes the editor's version to <out dir>/<name>.editor.yaml. NEW saves a new, empty codeplug.
// Prints a JSON report: the editor's message, import notes, tab counts, Problems tab, save notes.
// How the fixtures in fixtures/radiofoundry/ were made, and how to check plungle's output: see
// DEVELOPMENT.md. Set CHROME_BIN if Chrome is not in its usual macOS place. Needs Node 22+.
import { launch } from "./cdp.mjs";
import { copyFile, mkdir, mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { basename, join, resolve } from "node:path";

const [outArg, ...files] = process.argv.slice(2);
if (!outArg || !files.length) {
	console.error("usage: node editor.mjs <out dir> <file.yaml | NEW>...");
	process.exit(2);
}
const out = resolve(outArg);
await mkdir(out, { recursive: true });
const work = await mkdtemp(join(tmpdir(), "rf-editor-"));
const URL = "https://radiofoundry.org/codeplug/?reporting=0";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// Clicks the first element under `sel` whose text starts with `text`
const clickText = (sel, text) => `(() => { const e = [...document.querySelectorAll(${JSON.stringify(sel)})].find((x) => x.textContent.trim().startsWith(${JSON.stringify(text)})); if (!e) return false; e.click(); return true; })()`;
const dialogs = `[...document.querySelectorAll("dialog[open]")].map((d) => d.innerText.trim())`;
const closeDialogs = `document.querySelectorAll("dialog[open]").forEach((d) => d.close()), true`;
const report = [];

for (const file of files) {
	const b = await launch(work);
	const r = { file: basename(file) };
	try {
		await b.page("Page.navigate", { url: URL });
		await b.waitFor(`document.querySelector("#editor input[type=file]")`, 30000);
		r.build = await b.evaluate(`document.querySelector("meta[name=generator]")?.content`);
		if (file === "NEW") r.message = "(new codeplug, nothing opened)";
		else await b.setFile("#editor input[type=file]", resolve(file));
		r.message ??= await b.waitFor(`document.querySelector("#editor .notice")?.innerText.replace(/^×\\s*/, "").trim()`);
		await sleep(300);
		r.importNotes = await b.evaluate(dialogs);
		await b.evaluate(closeDialogs);
		r.tabs = await b.evaluate(`[...document.querySelectorAll("#editor [role=tab], #editor .ed-tabs button")].map((x) => x.textContent.trim())`);
		if (await b.evaluate(clickText("#editor button", "Problems"))) {
			await sleep(300);
			r.problems = await b.evaluate(`document.querySelector("#editor table.data")?.innerText.trim() ?? document.querySelector("#editor .notice.ok")?.innerText.trim() ?? ""`);
		}
		const download = b.nextDownload();
		if (!(await b.evaluate(clickText("#editor summary", "Save")))) throw new Error("No Save menu");
		if (!(await b.evaluate(clickText("#editor .ed-menu-list button", "qdmr YAML")))) throw new Error("No qdmr YAML item");
		const got = await Promise.race([download, sleep(15000).then(() => null)]);
		if (!got) throw new Error("No download");
		await sleep(300);
		r.saveNotes = await b.evaluate(dialogs);
		const dest = join(out, (file === "NEW" ? "new" : basename(file).replace(/(\.editor)?\.ya?ml$/i, "")) + ".editor.yaml");
		await copyFile(got.path, dest);
		r.saved = dest;
		r.console = b.consoleLog.filter((l) => !/editor opened/.test(l));
	} catch (e) {
		r.error = String(e.message ?? e);
		r.console = b.consoleLog;
	} finally {
		await b.close();
	}
	report.push(r);
}
await rm(work, { recursive: true, force: true, maxRetries: 5 }).catch(() => {});
console.log(JSON.stringify(report, null, 1));
