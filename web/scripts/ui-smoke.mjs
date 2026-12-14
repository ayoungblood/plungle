// Exercises the production page in an isolated Chrome profile, without a browser-test dependency.
// npm run build && npm run smoke:ui (CHROME_BIN can point to a Chromium executable).
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createServer } from "node:http";
import { mkdtemp, readFile, rm, mkdir, writeFile } from "node:fs/promises";
import { dirname, extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const web = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const dist = join(web, "dist");
const profile = await mkdtemp(join(web, ".ui-smoke-"));
const chromeBin = process.env.CHROME_BIN ?? (process.platform === "darwin"
  ? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
  : "google-chrome");
const contentTypes = { ".html": "text/html", ".js": "text/javascript", ".css": "text/css", ".wasm": "application/wasm", ".woff2": "font/woff2" };
const server = createServer(async (request, response) => {
  try {
    const path = decodeURIComponent(new URL(request.url, "http://localhost").pathname);
    const file = resolve(dist, `.${path.replace(/^\/plungle/, "") === "/" ? "/index.html" : path.replace(/^\/plungle/, "")}`);
    if (!file.startsWith(`${dist}/`)) throw new Error("Outside build");
    const body = await readFile(file);
    response.writeHead(200, { "Content-Type": contentTypes[extname(file)] ?? "application/octet-stream" }).end(body);
  } catch {
    response.writeHead(404).end();
  }
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const url = `${origin}/plungle/`;
const chrome = spawn(chromeBin, ["--headless=new", "--disable-gpu", "--no-first-run", "--remote-debugging-port=0", `--user-data-dir=${profile}`, "about:blank"], { stdio: ["ignore", "ignore", "pipe"] });
let socket;

try {
  const endpoint = await new Promise((resolve, reject) => {
    let log = "";
    const timeout = setTimeout(() => reject(new Error("Chrome startup timed out")), 15000);
    chrome.once("error", (error) => { clearTimeout(timeout); reject(error); });
    chrome.stderr.on("data", (chunk) => {
      log += chunk;
      const match = log.match(/DevTools listening on (ws:\/\/\S+)/);
      if (match) { clearTimeout(timeout); resolve(match[1]); }
    });
  });
  socket = new WebSocket(endpoint);
  await new Promise((resolve) => socket.addEventListener("open", resolve, { once: true }));
  let nextId = 0;
  let sessionId;
  let pageLoaded;
  const pending = new Map();
  const errors = [];
  const requests = [];
  socket.addEventListener("message", (event) => {
    const message = JSON.parse(event.data);
    if (message.method === "Page.loadEventFired") pageLoaded?.();
    if (message.method === "Runtime.exceptionThrown") errors.push(message.params.exceptionDetails);
    if (message.method === "Network.requestWillBeSent") requests.push(message.params.request.url);
    if (message.method === "Page.javascriptDialogOpening") {
      if (message.params.type !== "beforeunload") errors.push(message.params);
      void command("Page.handleJavaScriptDialog", { accept: message.params.type === "beforeunload" });
    }
    if (!message.id) return;
    const waiter = pending.get(message.id);
    pending.delete(message.id);
    clearTimeout(waiter.timeout);
    if (message.error) waiter.reject(new Error(JSON.stringify(message.error)));
    else waiter.resolve(message.result);
  });
  const command = (method, params = {}) => new Promise((resolve, reject) => {
    const id = ++nextId;
    const timeout = setTimeout(() => { pending.delete(id); reject(new Error(`${method} timed out: ${params.expression ?? ""}`)); }, 30000);
    pending.set(id, { resolve, reject, timeout });
    socket.send(JSON.stringify({ id, method, params, ...(sessionId ? { sessionId } : {}) }));
  });
  const { targetId } = await command("Target.createTarget", { url: "about:blank" });
  ({ sessionId } = await command("Target.attachToTarget", { targetId, flatten: true }));
  await command("Page.enable");
  await command("Runtime.enable");
  await command("Network.enable");
  const evaluate = async (expression) => {
    const result = await command("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) throw new Error(JSON.stringify(result.exceptionDetails));
    return result.result.value;
  };
  const wait = async (expression) => {
    for (let attempt = 0; attempt < 200; attempt++) {
      if (await evaluate(expression)) return;
      await new Promise((resolve) => setTimeout(resolve, 50));
    }
    throw new Error(`Timed out: ${expression}`);
  };
  const ready = () => wait('document.querySelector("#status")?.textContent.startsWith("Ready.")');
  const navigate = async (method, params = {}) => {
    const loaded = new Promise((resolve, reject) => {
      const timeout = setTimeout(() => reject(new Error("Page load timed out")), 30000);
      pageLoaded = () => { clearTimeout(timeout); pageLoaded = undefined; resolve(); };
    });
    await command(method, params);
    await loaded;
    await ready();
  };
  const viewport = (width, height = 720) => command("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: false });
  const select = (setting, value) => evaluate(`document.querySelector("#settings").open = true; document.querySelector('input[data-appearance="${setting}"][value="${value}"]').click()`);
  const screenshot = async (name) => {
    if (!process.env.UI_SCREENSHOT_DIR) return;
    const directory = resolve(web, process.env.UI_SCREENSHOT_DIR);
    assert(directory.startsWith(`${web}/`), "Screenshots must stay inside web/");
    await mkdir(directory, { recursive: true });
    const { data } = await command("Page.captureScreenshot", { format: "png" });
    await writeFile(join(directory, `${name}.png`), Buffer.from(data, "base64"));
  };

  await viewport(1440);
  await navigate("Page.navigate", { url });
  assert.deepEqual(await evaluate('[document.documentElement.dataset.theme, document.documentElement.dataset.density]'), ["dark", "compact"]);
  const fonts = await evaluate('Promise.all([document.fonts.load(\'13px "IBM Plex Sans"\'), document.fonts.load(\'600 12px "IBM Plex Sans Condensed"\'), document.fonts.load(\'12px "IBM Plex Mono"\')]).then(lists => lists.map(list => list.length))');
  assert(fonts.every((count) => count > 0), "All Plex faces load locally");
  assert.equal(await evaluate('getComputedStyle(document.body).backgroundColor'), "rgb(17, 17, 17)");
  await select("theme", "light");
  await select("density", "comfortable");
  assert.equal(await evaluate('getComputedStyle(document.body).backgroundColor'), "rgb(240, 239, 240)");
  await navigate("Page.reload");
  assert.deepEqual(await evaluate('[document.documentElement.dataset.theme, document.documentElement.dataset.density, document.querySelector("input[value=light]").checked, document.querySelector("input[value=comfortable]").checked]'), ["light", "comfortable", true, true]);
  await evaluate('document.querySelector("#settings").open = true; document.querySelector("input[value=light]").focus()');
  await command("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
  assert(await evaluate('!document.querySelector("#settings").open && document.activeElement === document.querySelector("#settings > summary")'));
  await evaluate('document.querySelector("#settings").open = true; document.querySelector("h1").click()');
  assert(await evaluate('!document.querySelector("#settings").open'));
  await select("theme", "dark");
  await select("density", "compact");
  await evaluate('document.querySelector("#settings").open = false');
  await screenshot("load-dark");

  const { root } = await command("DOM.getDocument");
  const { nodeId } = await command("DOM.querySelector", { nodeId: root.nodeId, selector: "#pick-files" });
  await command("DOM.setFileInputFiles", { nodeId, files: [resolve(web, "../fixtures/chirp_generic/basic.csv")] });
  await wait('document.querySelector(".grid-body .grid-row") && !document.querySelector("#editor-area").hidden');
  await wait('document.querySelector("#controls").disabled === false');
  const selectedId = await evaluate('document.querySelector("#settings").open = false; document.querySelector(".grid-row .grid-sel input").click(); document.querySelector(".grid-row-selected").dataset.id');
  await evaluate('document.querySelector(".grid-scroll").scrollTop = 78');
  const geometry = () => evaluate(`(() => {
    const grid = document.querySelector(".grid"), header = grid.querySelector(".grid-header"), body = grid.querySelector(".grid-body");
    const height = header.getBoundingClientRect().height;
    return { height, body: parseFloat(body.style.height), count: Number(grid.querySelector(".grid-scroll").getAttribute("aria-rowcount")) - 1,
      aligned: [...body.querySelectorAll(".grid-row")].every(row => parseFloat(row.style.top) === Number(row.dataset.index) * height && row.getBoundingClientRect().height === height) };
  })()`);
  for (const [density, height] of [["compact", 26], ["comfortable", 32], ["compact", 26]]) {
    await select("density", density);
    await wait(`document.querySelector(".grid-header").getBoundingClientRect().height === ${height} && parseFloat(document.querySelector(".grid-body").style.height) === (Number(document.querySelector(".grid-scroll").getAttribute("aria-rowcount")) - 1) * ${height}`);
    const result = await geometry();
    assert.equal(result.height, height);
    assert.equal(result.body, result.count * height);
    assert(result.aligned, "Virtual rows use current CSS density");
    assert.equal(await evaluate('document.querySelector(".grid-row-selected").dataset.id'), selectedId);
    assert(Math.abs(await evaluate('document.querySelector(".grid-scroll").scrollTop / document.querySelector(".grid-header").getBoundingClientRect().height') - 3) < 0.05, "Density preserves the viewport row");
  }
  await evaluate('document.querySelector("#settings").open = false; document.querySelector(".grid-scroll").scrollTop = 0');
  await wait(`document.querySelector('.grid-row[data-index="5"]')`);
  const drag = await evaluate(`(() => {
    const row = document.querySelector('.grid-row[data-index="2"]'), from = row.querySelector(".grid-pos").getBoundingClientRect();
    const to = document.querySelector('.grid-row[data-index="5"] .grid-pos').getBoundingClientRect();
    return { id: row.dataset.id, x: from.left + 8, start: from.top + from.height / 2, end: to.bottom - 3 };
  })()`);
  await command("Input.dispatchMouseEvent", { type: "mousePressed", x: drag.x, y: drag.start, button: "left", buttons: 1, clickCount: 1 });
  await command("Input.dispatchMouseEvent", { type: "mouseMoved", x: drag.x, y: drag.end, button: "left", buttons: 1 });
  assert.deepEqual(await evaluate('({ hidden: document.querySelector(".grid-drop-line").hidden, top: document.querySelector(".grid-drop-line").style.top })'), { hidden: false, top: "156px" }, `Drag target uses compact geometry: ${JSON.stringify(drag)}`);
  await command("Input.dispatchMouseEvent", { type: "mouseReleased", x: drag.x, y: drag.end, button: "left", buttons: 0, clickCount: 1 });
  await wait(`document.querySelector('.grid-row[data-index="5"]')?.dataset.id === ${JSON.stringify(drag.id)}`);
  await evaluate('document.querySelector(".editor-toolbar button").click()');
  await wait(`document.querySelector('.grid-row[data-index="2"]')?.dataset.id === ${JSON.stringify(drag.id)}`);
  await evaluate('document.querySelector("#settings").open = false; document.querySelector(".grid-row .grid-name").click()');
  await command("Input.dispatchKeyEvent", { type: "keyDown", key: "F2", code: "F2", windowsVirtualKeyCode: 113 });
  await wait('document.querySelector(".grid-editor")');
  await evaluate('const input = document.querySelector(".grid-editor"); input.value = "Design test"; input.dispatchEvent(new Event("input", { bubbles: true }))');
  await command("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
  await wait('document.querySelector(".grid-row .grid-name")?.textContent.includes("Design test")');
  await evaluate('document.querySelector(".editor-toolbar button").click()');
  await wait('!document.querySelector(".grid-row .grid-name")?.textContent.includes("Design test")');
  await screenshot("editor-dark");
  await select("theme", "light");
  await select("density", "comfortable");
  await evaluate('document.querySelector("#settings").open = false');
  await screenshot("editor-light");
  for (const width of [390, 1440]) {
    await viewport(width);
    await evaluate('document.querySelector(".grid-open").click()');
    await wait('document.querySelector(".item-panel[open]")');
    assert(await evaluate('document.querySelector(".item-panel").matches(":modal")') === (width === 390));
    await screenshot(`item-${width}`);
    await evaluate('document.querySelector(".item-panel[open] .item-head button:last-child").click()');
    await wait('!document.querySelector(".item-panel[open]")');
    await evaluate('document.querySelector("#settings").open = true');
    assert(await evaluate('document.documentElement.scrollWidth <= innerWidth'), `No horizontal page scroll at ${width}px`);
    await screenshot(`settings-${width}`);
    await evaluate('document.querySelector("#settings").open = false');
    await evaluate('document.querySelector(".more-tools > summary").click()');
    assert(await evaluate('(() => { const r = document.querySelector(".more-actions").getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth; })()'), `More actions fit at ${width}px`);
    await screenshot(`more-${width}`);
    await evaluate('[...document.querySelectorAll(".more-actions button")].find(b => b.textContent === "Select matching...").click()');
    await wait('document.querySelector(".sel-dialog[open]")');
    await screenshot(`select-${width}`);
    await command("Input.dispatchKeyEvent", { type: "keyDown", key: "Escape", code: "Escape", windowsVirtualKeyCode: 27 });
    await wait('!document.querySelector(".sel-dialog[open]")');
    assert(await evaluate('document.activeElement === document.querySelector(".more-tools > summary")'), "Dialog returns focus to a visible More control");
  }
  await command("Emulation.setTouchEmulationEnabled", { enabled: true, maxTouchPoints: 1 });
  await command("Emulation.setDeviceMetricsOverride", { width: 390, height: 720, deviceScaleFactor: 1, mobile: true });
  await wait('document.querySelector(".grid-header").getBoundingClientRect().height === 40');
  assert((await geometry()).aligned, "Touch density updates virtual rows");
  await command("Emulation.setTouchEmulationEnabled", { enabled: false });
  await viewport(1440);
  await evaluate('document.querySelector("#top-tab-export").click(); document.querySelector("#target").value = "plungle_json"; document.querySelector("#target").dispatchEvent(new Event("change")); document.querySelector("#export").click()');
  await wait('!document.querySelector("#result").hidden && !document.querySelector("#download").disabled');
  await evaluate('localStorage.setItem("plungle.appearance", "{bad json")');
  await navigate("Page.reload");
  assert.deepEqual(await evaluate('[document.documentElement.dataset.theme, document.documentElement.dataset.density]'), ["dark", "compact"]);
  await command("Page.addScriptToEvaluateOnNewDocument", { source: 'Storage.prototype.getItem = Storage.prototype.setItem = () => { throw new Error("Storage blocked"); }' });
  await navigate("Page.reload");
  assert.deepEqual(await evaluate('[document.documentElement.dataset.theme, document.documentElement.dataset.density]'), ["dark", "compact"]);
  await select("theme", "light");
  await select("density", "comfortable");
  assert.deepEqual(await evaluate('[document.documentElement.dataset.theme, document.documentElement.dataset.density]'), ["light", "comfortable"]);
  assert.deepEqual(errors, [], "No browser exceptions");
  assert(requests.every((request) => request.startsWith(origin) || /^(data|blob):/.test(request)), "No third-party requests");
  console.log("UI smoke passed: appearance, local fonts, grid density, cell edit/undo, desktop/mobile item forms, and storage fallback.");
} finally {
  socket?.close();
  if (chrome.pid && chrome.exitCode === null) {
    const exited = new Promise((resolve) => chrome.once("exit", resolve));
    chrome.kill("SIGTERM");
    await exited;
  }
  await new Promise((resolve) => server.close(resolve));
  await rm(profile, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
}
