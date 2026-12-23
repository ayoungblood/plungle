// Minimal Chrome DevTools Protocol driver for editor.mjs: headless Chrome in a throwaway profile, one page, downloads
// saved to <work>/downloads. Uses Node's built-in WebSocket (Node 22+), so it needs no packages.
import { spawn } from "node:child_process";
import { mkdtemp, rm, mkdir } from "node:fs/promises";
import { join } from "node:path";

const CHROME = process.env.CHROME_BIN ?? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";

export async function launch(work) {
	const profile = await mkdtemp(join(work, "profile-"));
	const downloads = join(work, "downloads");
	await mkdir(downloads, { recursive: true });
	const chrome = spawn(CHROME, ["--headless=new", "--disable-gpu", "--no-first-run", "--no-default-browser-check",
		"--remote-debugging-port=0", `--user-data-dir=${profile}`, "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
	const endpoint = await new Promise((resolve, reject) => {
		let log = "";
		const timer = setTimeout(() => reject(new Error("Chrome startup timed out")), 15000);
		chrome.stderr.on("data", (d) => {
			log += d;
			const m = /DevTools listening on (ws:\/\/\S+)/.exec(log);
			if (m) { clearTimeout(timer); resolve(m[1]); }
		});
	});
	const ws = new WebSocket(endpoint);
	await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
	let id = 0;
	const pending = new Map(), listeners = [];
	ws.onmessage = (ev) => {
		const msg = JSON.parse(ev.data);
		if (msg.id && pending.has(msg.id)) {
			const { resolve, reject } = pending.get(msg.id);
			pending.delete(msg.id);
			msg.error ? reject(new Error(JSON.stringify(msg.error))) : resolve(msg.result);
		} else for (const l of listeners) l(msg);
	};
	const send = (method, params = {}, sessionId) => new Promise((resolve, reject) => {
		const n = ++id;
		pending.set(n, { resolve, reject });
		ws.send(JSON.stringify({ id: n, method, params, sessionId }));
	});
	const { targetId } = await send("Target.createTarget", { url: "about:blank" });
	const { sessionId } = await send("Target.attachToTarget", { targetId, flatten: true });
	const page = (method, params) => send(method, params, sessionId);
	await send("Browser.setDownloadBehavior", { behavior: "allow", downloadPath: downloads, eventsEnabled: true });
	await page("Page.enable");
	await page("Runtime.enable");
	const consoleLog = [];
	listeners.push((m) => {
		if (m.method === "Runtime.consoleAPICalled") consoleLog.push(m.params.args.map((a) => a.value ?? a.description).join(" "));
		if (m.method === "Runtime.exceptionThrown") consoleLog.push("EXCEPTION " + JSON.stringify(m.params.exceptionDetails.exception?.description ?? m.params.exceptionDetails.text));
		if (m.method === "Page.javascriptDialogOpening") page("Page.handleJavaScriptDialog", { accept: true });
	});
	const evaluate = async (expression) => {
		const r = await page("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
		if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text);
		return r.result.value;
	};
	const waitFor = async (expression, ms = 20000) => {
		const end = Date.now() + ms;
		for (;;) {
			const v = await evaluate(expression).catch(() => null);
			if (v) return v;
			if (Date.now() > end) throw new Error("Timed out waiting for " + expression);
			await new Promise((r) => setTimeout(r, 100));
		}
	};
	const nextDownload = () => new Promise((resolve) => {
		let name = null;
		const l = (m) => {
			if (m.method === "Browser.downloadWillBegin") name = m.params.suggestedFilename;
			if (m.method === "Browser.downloadProgress" && m.params.state === "completed") {
				listeners.splice(listeners.indexOf(l), 1);
				resolve({ name, path: join(downloads, name) });
			}
		};
		listeners.push(l);
	});
	const setFile = async (selector, path) => {
		const { root } = await page("DOM.getDocument", { depth: 0 });
		const { nodeId } = await page("DOM.querySelector", { nodeId: root.nodeId, selector });
		if (!nodeId) throw new Error("No element " + selector);
		await page("DOM.setFileInputFiles", { nodeId, files: [path] });
	};
	const close = async () => {
		const exited = new Promise((r) => (chrome.exitCode === null ? chrome.once("exit", r) : r()));
		try { await send("Browser.close"); } catch {}
		chrome.kill();
		// Chrome may still be writing its profile for a moment after it is told to quit
		await Promise.race([exited, new Promise((r) => setTimeout(r, 5000))]);
		await rm(profile, { recursive: true, force: true, maxRetries: 5 }).catch(() => {});
	};
	return { page, evaluate, waitFor, nextDownload, setFile, close, consoleLog, downloads };
}
