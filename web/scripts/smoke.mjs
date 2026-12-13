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
function importFiles(files, options = {}, bandplan = "") {
  const upload = new wasm.Upload();
  for (const [name, bytes] of files) upload.add_file(name, bytes);
  const response = JSON.parse(upload.import(JSON.stringify(options), bandplan));
  upload.free();
  return response;
}
function exportTo(codeplug, target) {
  const result = wasm.export_codeplug(JSON.stringify(codeplug), target);
  const meta = JSON.parse(result.meta());
  const bytes = result.bytes();
  result.free();
  return { ...meta, bytes };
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
guard("plungle JSON import and export", () => {
  const response = importFiles([["my codeplug.json", enc.encode(JSON.stringify(sample))]]);
  imported = response.value;
  check(imported?.format === "plungle_json", "format detected as plungle_json");
  check(imported?.counts.channels === 2, "2 channels counted");
  check(response.detected[0]?.driver === "plungle_json", "detection lists plungle_json");
  check(imported?.files[0]?.path === "my codeplug.json", "file list returned");
  check(typeof imported?.bandplan.name === "string", "bandplan name returned");
  const out = exportTo(imported.codeplug, "plungle_json");
  check(out.name === "codeplug.json" && !out.is_zip, "single file named codeplug.json");
  const again = JSON.parse(new TextDecoder().decode(out.bytes));
  check(again.channels.length === 2 && again.channels[1].tx_tone.ctcss === 100, "round trip keeps channels and tones");
  check(again.channels[1].tx_frequency === 146340000, "TX frequency unchanged");
});

guard("every driver that can generate: no trap, well-formed result", () => {
  if (!imported) throw new Error("import failed earlier");
  for (const f of JSON.parse(wasm.formats()).filter((f) => f.can_generate)) {
    const out = exportTo(imported.codeplug, f.id);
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
  const out = exportTo(sample, "nope");
  check(out.name === null && out.diagnostics.length > 0 && out.bytes.length === 0, "unknown target: diagnostics, no output");
  const bad = wasm.export_codeplug("{", "plungle_json");
  check(JSON.parse(bad.meta()).name === null, "unreadable codeplug: no output");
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
