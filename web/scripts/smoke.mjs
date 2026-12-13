// Smoke test of the built wasm module in Node (the real browser path is the Web Worker in
// src/worker.ts; this exercises the same exported functions).
//
//   ./scripts/build-wasm.sh && npm run smoke
//
// Exits non-zero on a failed check or a wasm trap. A trap would surface as a thrown
// RuntimeError, which no user input should ever cause.
import { readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const pkg = join(here, "../src/pkg");
const wasm = await import(join(pkg, "plungle_wasm.js"));
// The `--target web` build normally fetches its wasm; in Node, hand it the bytes.
await wasm.default({ module_or_path: readFileSync(join(pkg, "plungle_wasm_bg.wasm")) });

let failed = 0;
function check(ok, message) {
  console.log(`  ${ok ? "ok  " : "FAIL"} ${message}`);
  if (!ok) failed++;
}
function guard(label, fn) {
  console.log(`\n== ${label}`);
  try {
    fn();
  } catch (e) {
    console.log(`  FAIL threw (a trap or bug): ${e?.stack ?? e}`);
    failed++;
  }
}

const enc = new TextEncoder();
// Returns the ImportResponse; with `keep`, also `session` (the EditorSession, else it is freed).
function importFiles(files, options = {}, bandplan = "", keep = false) {
  const upload = new wasm.Upload();
  for (const [name, bytes] of files) upload.add_file(name, bytes);
  const result = upload.import(JSON.stringify(options), bandplan);
  const response = JSON.parse(result.meta());
  const session = result.take_session();
  result.free();
  upload.free();
  if (keep) response.session = session;
  else session?.free();
  return response;
}
function exportTo(session, target) {
  const result = session.export(target);
  const meta = JSON.parse(result.meta());
  const bytes = result.bytes();
  result.free();
  return { ...meta, bytes };
}
const json = (text) => JSON.parse(text);
function openJson(text, bandplan = "") {
  const result = wasm.EditorSession.open_json(text, bandplan);
  const { diagnostics } = JSON.parse(result.meta());
  const session = result.take_session();
  result.free();
  return { diagnostics, session };
}

const sample = {
  plungle_format: 1,
  channels: [
    { id: "simplex", name: "Simplex", rx_frequency: 146520000, tx_frequency: 146520000, mode: "fm", bandwidth: 25000 },
    {
      id: "repeater", name: "Repeater", rx_frequency: 146940000, tx_frequency: 146340000, mode: "fm",
      bandwidth: 12500, tx_tone: { ctcss: 100.0 },
    },
  ],
  zones: [{ id: "local", name: "Local", channels: ["simplex", "repeater"] }],
};

guard("version and formats", () => {
  check(/^\d+\.\d+\.\d+/.test(wasm.version()), `version ${wasm.version()}`);
  const formats = JSON.parse(wasm.formats());
  check(formats[0]?.id === "plungle_json", "plungle_json is listed first");
  for (const f of formats) {
    const complete = typeof f.id === "string" && typeof f.name === "string" && typeof f.export_instructions === "string";
    check(complete, `format ${f.id}: has id, name, instructions`);
  }
  console.log(`  formats: ${formats.map((f) => f.id).join(", ")}`);
});

let imported;
let session;
guard("plungle JSON import and export", () => {
  const response = importFiles([["my codeplug.json", enc.encode(JSON.stringify(sample))]], {}, "", true);
  imported = response.value;
  session = response.session;
  check(imported?.codeplug === undefined, "the response carries no codeplug body");
  check(imported?.format === "plungle_json", "format detected as plungle_json");
  check(imported?.counts.channels === 2, "2 channels counted");
  check(response.detected[0]?.driver === "plungle_json", "detection lists plungle_json");
  check(imported?.files[0]?.path === "my codeplug.json", "file list returned");
  check(typeof imported?.bandplan.name === "string", "bandplan name returned");
  const out = exportTo(session, "plungle_json");
  check(out.name === "codeplug.json" && !out.is_zip, "single file named codeplug.json");
  const again = JSON.parse(new TextDecoder().decode(out.bytes));
  check(again.channels.length === 2 && again.channels[1].tx_tone.ctcss === 100, "round trip keeps channels and tones");
  check(again.channels[1].tx_frequency === 146340000, "TX frequency unchanged");
});

guard("every driver that can generate: no trap, well-formed result", () => {
  if (!session) throw new Error("import failed earlier");
  for (const f of JSON.parse(wasm.formats()).filter((f) => f.can_generate)) {
    const out = exportTo(session, f.id);
    const errors = out.diagnostics.filter((d) => d.severity === "error").length;
    const zipOk = !out.is_zip || (out.bytes[0] === 0x50 && out.bytes[1] === 0x4b);
    check(Array.isArray(out.diagnostics) && zipOk, `${f.id}: ${out.name ?? "(no output)"}, ${out.bytes.length} bytes, ${errors} error diagnostics`);
  }
});

guard("zip upload of a plungle JSON file", () => {
  const response = importFiles([["folder/export.json", enc.encode(JSON.stringify(sample))]]);
  check(response.value?.counts.channels === 2, "file inside a folder path is read");
});

guard("every parseable driver on every fixture and on garbage: no trap", () => {
  const formats = JSON.parse(wasm.formats()).filter((f) => f.can_parse);
  const fixtureRoot = join(here, "../../fixtures");
  const dirs = [];
  try {
    for (const d of readdirSync(fixtureRoot)) {
      for (const sub of readdirSync(join(fixtureRoot, d))) {
        const p = join(fixtureRoot, d, sub);
        if (statSync(p).isDirectory()) dirs.push(p);
      }
    }
  } catch {
    // no fixtures directory: only garbage is tested
  }
  const packages = dirs.map((p) => readdirSync(p)
      .filter((n) => statSync(join(p, n)).isFile())
      .map((n) => [n, readFileSync(join(p, n))]));
  let junk = Buffer.alloc(4096);
  for (let i = 0, x = 12345; i < junk.length; i++) {
    x = (x * 1103515245 + 12345) & 0x7fffffff;
    junk[i] = x >> 16;
  }
  packages.push([["Channels.csv", junk], ["junk.zip", junk], ["empty.csv", Buffer.alloc(0)]]);
  let runs = 0;
  for (const files of packages) {
    for (const f of [{ id: undefined }, ...formats]) {
      for (const encoding of [undefined, "windows-1252", "utf-16le"]) {
        const r = importFiles(files, { format: f.id, encoding });
        if (!Array.isArray(r.diagnostics)) throw new Error("malformed response");
        runs++;
      }
    }
  }
  check(true, `${runs} imports completed (${packages.length} packages x ${formats.length + 1} formats x 3 encodings)`);
});

guard("each focus-driver fixture is auto-detected and imports without errors", () => {
  const fixtureRoot = join(here, "../../fixtures");
  const cases = [
    ["opengd77_rt3s/basic", "opengd77_rt3s"],
    ["anytone_d878uv/basic", "anytone_x78"],
    ["anytone_d878uv/rmham_anytone_2024-11-27/Export", "anytone_x78"],
    ["chirp_generic", "chirp_generic"],
  ];
  for (const [dir, driver] of cases) {
    const p = join(fixtureRoot, dir);
    const files = readdirSync(p)
      .filter((n) => statSync(join(p, n)).isFile())
      .map((n) => [`${dir}/${n}`, readFileSync(join(p, n))]);
    const r = importFiles(files);
    const errors = r.diagnostics.filter((d) => d.severity === "error").length;
    check(r.value?.format === driver && errors === 0, `${dir}: detected ${r.value?.format}, ${r.value?.counts.channels} channels, ${errors} errors`);
  }
});

// ---- Editor session ----------------------------------------------------------------------

const KINDS = ["channel", "zone", "scan_list", "talkgroup", "talkgroup_list", "radio_id"];
const isUpdate = (u) =>
  u && typeof u.delta === "object" && typeof u.delta.counts === "object" && Array.isArray(u.validation) &&
  typeof u.can_undo === "boolean" && typeof u.can_redo === "boolean";

/** Every fixture package with a plungle-readable CPS format (same list as the import test above). */
const FIXTURES = [
  ["opengd77_rt3s/basic", "opengd77_rt3s"],
  ["anytone_d878uv/basic", "anytone_x78"],
  ["anytone_d878uv/rmham_anytone_2024-11-27/Export", "anytone_x78"],
  ["chirp_generic", "chirp_generic"],
];
function fixtureFiles(dir) {
  const p = join(here, "../../fixtures", dir);
  return readdirSync(p)
    .filter((n) => statSync(join(p, n)).isFile())
    .map((n) => [`${dir}/${n}`, readFileSync(join(p, n))]);
}

guard("editor: field schema", () => {
  const fields = json(session.fields());
  check(KINDS.every((k) => Array.isArray(fields[k]) && fields[k].length > 0), "fields for every kind");
  const ch = fields.channel;
  check(ch.every((f) => typeof f.key === "string" && typeof f.label === "string" && typeof f.type === "string" && typeof f.editable === "boolean" && typeof f.help === "string" && typeof f.width === "number"), "channel fields have key, label, type, editable, help, width");
  check(ch.find((f) => f.key === "mode")?.options?.length === 3, "enum fields carry options");
  check(ch.find((f) => f.key === "talkgroup")?.reference === "talkgroup", "reference fields name their kind");
  check(ch.find((f) => f.key === "zones")?.editable === false, "derived fields are read-only");
});

for (const [dir, driver] of FIXTURES) {
  guard(`editor: ${dir}`, () => {
    const response = importFiles(fixtureFiles(dir), {}, "", true);
    const s = response.session;
    check(response.value?.format === driver && !!s, "imports into a session");
    const first = json(s.update());
    check(isUpdate(first) && first.applied === undefined && !first.can_undo, "first update: full view, no applied, nothing to undo");
    const rows = first.delta.kinds.channel?.rows ?? [];
    check(rows.length === first.delta.counts.channels && first.delta.kinds.channel?.order?.length === rows.length, `first update has all ${rows.length} channels and their order`);
    if (rows.length < 2) return;
    check(rows.every((r) => r.id && typeof r.cells === "object" && typeof r.values === "object" && Array.isArray(r.na)), "rows have id, cells, values, na");
    const before = first.delta.counts.channels;
    const [a, b] = [rows[0].id, rows[1].id];

    let u = json(s.apply(JSON.stringify({ op: "set", kind: "channel", ids: [a], field: "name", value: "Smoke 1" })));
    check(isUpdate(u) && u.applied.ok && u.can_undo && !u.can_redo, "set: applied ok, undo available");
    check(u.delta.kinds.channel?.rows.length === 1 && u.delta.kinds.channel.rows[0].cells.name === "Smoke 1", "set: only the changed row is in the delta");
    check(u.delta.kinds.channel.order === undefined, "set: no order change");

    u = json(s.apply(JSON.stringify({ op: "duplicate", kind: "channel", ids: [a], with_membership: true })));
    check(u.applied.ok && u.applied.created.length === 1 && u.delta.counts.channels === before + 1, "duplicate: one new id, count +1");
    const copy = u.applied.created[0];
    check(u.delta.kinds.channel.order.indexOf(copy) === u.delta.kinds.channel.order.indexOf(a) + 1, "duplicate: copy follows the original in the new order");

    u = json(s.apply(JSON.stringify({ op: "move", kind: "channel", ids: [copy], to: 0 })));
    check(u.applied.ok && u.delta.kinds.channel.order[0] === copy, "move: block starts at index 0");

    u = json(s.apply(JSON.stringify({ op: "delete", kind: "channel", ids: [copy, b] })));
    check(u.applied.ok && u.delta.counts.channels === before - 1 && u.delta.kinds.channel.removed.length === 2, "delete: two removed");

    for (let i = 0; i < 4; i++) {
      u = json(s.undo());
      check(isUpdate(u) && u.applied === undefined, `undo ${i + 1}: update without applied`);
    }
    check(!u.can_undo && u.can_redo && u.delta.counts.channels === before, "all edits undone: back to the original count");
    u = json(s.redo());
    check(u.can_undo && u.can_redo && u.delta.kinds.channel.rows[0].cells.name === "Smoke 1", "redo restores the first edit (the rename)");
    const out = exportTo(s, driver);
    check(out.name !== null && out.bytes.length > 0, `export from the session: ${out.name}, ${out.bytes.length} bytes`);
    const saved = s.save_json();
    const reopened = openJson(saved);
    check(!!reopened.session, "save_json text opens again");
    check(json(reopened.session.update()).delta.counts.channels === before, "reopened copy has the same channel count");
    reopened.session?.free();
    check(isUpdate(json(s.set_check_target(driver))), "set_check_target: update");
    check(json(s.set_check_target("nope")).applied.ok === false, "set_check_target(unknown): refused");
    check(json(s.set_bandplan("garbage")).applied.ok === false, "set_bandplan(garbage): refused, previous kept");
    check(isUpdate(json(s.set_bandplan(wasm.default_bandplan()))), "set_bandplan(valid): update");
    for (const kind of KINDS) {
      const ids = json(s.sorted_ids(kind, "name", false));
      if (!Array.isArray(ids)) throw new Error("sorted_ids not an array");
    }
    s.free();
  });
}

guard("editor: garbage edits never trap", () => {
  const s = importFiles(fixtureFiles("anytone_d878uv/basic"), {}, "", true).session;
  s.update();
  const bad = [
    "", "{", "null", "[]", "42", '"op"', "{}", '{"op":"nope"}', '{"op":"set"}',
    '{"op":"set","kind":"channel","ids":[],"field":"name","value":"x"}',
    '{"op":"set","kind":"channel","ids":["nope"],"field":"nope","value":"x"}',
    '{"op":"set","kind":"band","ids":["x"],"field":"name","value":"x"}',
    '{"op":"add","kind":"channel","at":999999,"values":{}}',
    '{"op":"add","kind":"channel","at":-1,"values":{}}',
    '{"op":"add","kind":"channel","values":{"name":"x","rx_frequency":"banana"}}',
    '{"op":"move","kind":"channel","ids":["x"],"to":-5}',
    '{"op":"move","kind":"channel","ids":[],"to":18446744073709551615}',
    '{"op":"reorder","kind":"zone","order":["a","a"]}',
    '{"op":"set_members","kind":"channel","id":"x","members":[]}',
    '{"op":"delete","kind":"radio_id","ids":["\\u0000"]}',
    "\u0000\u0001\u0002", "\ud800", "{".repeat(10000),
  ];
  let refused = 0;
  for (const text of bad) {
    const u = json(s.apply(text));
    if (!isUpdate(u)) throw new Error(`malformed update for ${text.slice(0, 40)}`);
    if (u.applied && u.applied.ok === false) refused++;
  }
  check(refused >= bad.length - 3, `${refused} of ${bad.length} garbage edits were refused with diagnostics`);
  check(json(s.sorted_ids("nope", "x", false)).length === 0 && Array.isArray(json(s.sorted_ids("channel", "nope", true))), "sorted_ids with bad kind or field");
  check(openJson('{"plungle_format": 99}').session === undefined, "open_json of a too-new file: no session");
  check(openJson("x", "garbage").session === undefined, "open_json with a bad bandplan: no session");
  const e = wasm.EditorSession.new_empty("");
  const es = e.take_session();
  const first = json(es.update());
  check(first.delta.counts.channels === 0 && first.validation !== undefined, "empty session: zero channels");
  const added = json(es.apply(JSON.stringify({ op: "add", kind: "channel", values: { name: "First", rx_frequency: "146.52" } })));
  check(added.applied.ok && added.delta.counts.channels === 1, "add to an empty codeplug");
  s.free();
});

guard("editor: timing on ~4000 channels (Node, wasm release build)", () => {
  const s = importFiles(fixtureFiles("anytone_d878uv/rmham_anytone_2024-11-27/Export"), {}, "", true).session;
  let t = performance.now();
  let u = json(s.update());
  const firstMs = performance.now() - t;
  let ids = u.delta.kinds.channel.order;
  console.log(`  start: ${ids.length} channels; first update ${firstMs.toFixed(0)} ms`);
  // Double the codeplug (duplicating every channel) until it passes 4000 channels.
  while (ids.length < 4000) {
    u = json(s.apply(JSON.stringify({ op: "duplicate", kind: "channel", ids, with_membership: true })));
    ids = u.delta.kinds.channel.order;
  }
  console.log(`  grown to ${ids.length} channels`);
  const time = (label, makeEdit, n = 10) => {
    const samples = [];
    for (let i = 0; i < n; i++) {
      const text = makeEdit(i);
      const start = performance.now();
      const update = s.apply(text); // JSON string, as the worker receives it
      const parsed = JSON.parse(update); // and parses it
      samples.push(performance.now() - start);
      if (!parsed.applied.ok) throw new Error(`${label} refused`);
    }
    samples.sort((a, b) => a - b);
    console.log(`  ${label}: median ${samples[n >> 1].toFixed(1)} ms, max ${samples[n - 1].toFixed(1)} ms`);
    return samples[n >> 1];
  };
  const mid = ids[ids.length >> 1];
  const set = time("set one cell", (i) => JSON.stringify({ op: "set", kind: "channel", ids: [mid], field: "name", value: `T ${i}` }));
  time("set 100 cells (bulk)", (i) => JSON.stringify({ op: "set", kind: "channel", ids: ids.slice(0, 100), field: "power", value: i % 2 ? "5" : "1" }));
  time("duplicate one", () => JSON.stringify({ op: "duplicate", kind: "channel", ids: [mid], with_membership: true }), 5);
  time("move one", (i) => JSON.stringify({ op: "move", kind: "channel", ids: [mid], to: i * 50 }));
  t = performance.now(); u = json(s.undo()); const undoMs = performance.now() - t;
  t = performance.now(); s.redo(); const redoMs = performance.now() - t;
  console.log(`  undo ${undoMs.toFixed(1)} ms, redo ${redoMs.toFixed(1)} ms`);
  t = performance.now(); const sorted = json(s.sorted_ids("channel", "rx_frequency", false)); const sortMs = performance.now() - t;
  console.log(`  sorted_ids (rx_frequency): ${sortMs.toFixed(1)} ms for ${sorted.length} ids`);
  t = performance.now(); const text = s.save_json(); const saveMs = performance.now() - t;
  console.log(`  save_json: ${saveMs.toFixed(1)} ms, ${(text.length / 1e6).toFixed(1)} MB`);
  t = performance.now(); const out = exportTo(s, "anytone_x78"); const exportMs = performance.now() - t;
  console.log(`  export anytone_x78: ${exportMs.toFixed(0)} ms, ${out.bytes.length} bytes`);
  check(set < 250, `a single-cell edit takes ${set.toFixed(0)} ms (budget 250 ms)`);
  s.free();
});

guard("garbage, empty, and bad options give diagnostics", () => {
  const rnd = Buffer.alloc(2048);
  for (let i = 0, x = 7; i < rnd.length; i++) {
    x = (x * 1103515245 + 12345) & 0x7fffffff;
    rnd[i] = x >> 16;
  }
  let r = importFiles([["data.bin", rnd]]);
  check(r.value === null && r.diagnostics.length > 0, "garbage: no value, diagnostics present");
  r = importFiles([["bad.json", enc.encode("{ not json")]]);
  check(r.diagnostics.some((d) => d.severity === "error"), "invalid JSON: error diagnostic");
  r = importFiles([]);
  check(r.diagnostics[0]?.severity === "error", "no files: error diagnostic");
  r = importFiles([["a.json", enc.encode(JSON.stringify(sample))]], { encoding: "klingon" });
  check(r.diagnostics.some((d) => d.code === "T0005"), "unknown encoding: T0005");
  r = importFiles([["a.json", enc.encode(JSON.stringify(sample))]], { format: "nope" });
  check(r.diagnostics.some((d) => d.severity === "error"), "unknown format: error");
  const out = exportTo(session, "nope");
  check(out.name === null && out.diagnostics.length > 0 && out.bytes.length === 0, "unknown target: diagnostics, no output");
  const bad = openJson("{");
  check(bad.session === undefined && bad.diagnostics.some((d) => d.severity === "error"), "unreadable JSON: no session, error diagnostic");
});

guard("bandplan", () => {
  const text = wasm.default_bandplan();
  check(JSON.parse(text).name !== undefined, "default bandplan is JSON with a name");
  const ok = JSON.parse(wasm.check_bandplan(enc.encode(text)));
  check(ok.ok === true, "default bandplan passes its own check");
  const bad = JSON.parse(wasm.check_bandplan(enc.encode("garbage")));
  check(bad.ok === false && bad.diagnostics.length > 0, "garbage bandplan rejected with diagnostics");
  const r = importFiles([["a.json", enc.encode(JSON.stringify(sample))]], {}, text);
  check(r.value?.counts.channels === 2, "import with a bandplan override works");
});

console.log(failed ? `\n${failed} FAILED` : "\nALL OK");
process.exit(failed ? 1 : 0);
