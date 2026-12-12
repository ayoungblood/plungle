// Run: node node-test.mjs   (after: ./build.sh)
// Exits non-zero on any panic/trap or failed assertion.
import { createRequire } from "node:module";
import { readdirSync, readFileSync, writeFileSync, mkdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const require = createRequire(import.meta.url);
const here = dirname(fileURLToPath(import.meta.url));
const { Session } = require("./pkg-node/plungle_spike.js");
const fixtureDir = join(here, "../fixtures/opengd77_rt3s/basic");
const outDir = join(here, "out");
mkdirSync(outDir, { recursive: true });

let failed = 0;
const check = (ok, msg) => { console.log(`  ${ok ? "ok  " : "FAIL"} ${msg}`); if (!ok) failed++; };

function run(label, files) {
  console.log(`\n== ${label}`);
  const s = new Session();
  for (const [name, bytes] of files) s.add_file(name, bytes);
  const res = s.process();
  const report = JSON.parse(res.report());
  for (const f of report.files) console.log(`  file ${f.name}: ${f.bytes} B, ${f.encoding}${f.replacement_lines.length ? ", U+FFFD on lines " + f.replacement_lines : ""}`);
  console.log(`  channels=${report.channels} ods_roundtrip=${report.ods_roundtrip_channels} zip_roundtrip=${report.zip_roundtrip_files}`);
  for (const d of report.diagnostics) console.log(`  [${d.severity}] ${d.file ?? "-"}:${d.line ?? "-"} ${d.message}`);
  return { res, report };
}

const fixture = readdirSync(fixtureDir).map((n) => [n, readFileSync(join(fixtureDir, n))]);
const guard = (label, fn) => { try { fn(); } catch (e) { console.log(`  FAIL ${label} threw: ${e?.stack ?? e}`); failed++; } };

// (a) fixture files
let a;
guard("a", () => {
  a = run("a) fixture directory files", fixture);
  check(a.report.channels > 10, "parsed channels");
  const hasOds = !a.report.diagnostics.some((d) => /without the `ods` feature/.test(d.message));
  if (hasOds) check(a.report.ods_roundtrip_channels === a.report.channels, "ODS round trip count matches");
  else console.log("  (ods feature disabled: ODS checks skipped)");
  check(a.report.zip_roundtrip_files === fixture.length, "zip round trip file count");
  check(!a.report.diagnostics.some((d) => d.severity === "error"), "no error diagnostics");
  const ods = a.res.ods(), zip = a.res.zip();
  if (hasOds) check(ods.length > 0 && ods[0] === 0x50 && ods[1] === 0x4b, `ODS bytes (${ods.length}) start with PK`);
  writeFileSync(join(outDir, "out.ods"), ods);
  writeFileSync(join(outDir, "out.zip"), zip);
  writeFileSync(join(outDir, "out.json"), a.res.json());
});

// (b) zip of the fixture directory (made by the previous run's zip output)
guard("b", () => {
  const b = run("b) single zip of the fixture directory", [["fixture.zip", a.res.zip()]]);
  check(b.report.channels === a.report.channels, "same channel count via zip");
  // zip with a path traversal entry: hand-built minimal zip is overkill; covered by sanitize() logic review
});

// (c) Windows-1252 non-ASCII: "Café ñ €" (0xE9, 0xF1, 0x80); not valid UTF-8
guard("c", () => {
  const hdr = "Channel Number,Channel Name,Channel Type,Rx Frequency,Tx Frequency\r\n";
  const body = Buffer.concat([Buffer.from(hdr + "1,Caf"), Buffer.from([0xe9]), Buffer.from(" "), Buffer.from([0xf1]), Buffer.from(" "), Buffer.from([0x80]), Buffer.from(",Analogue,\t146.52000,\t146.52000\r\n")]);
  const c = run("c) Windows-1252 file with non-ASCII", [["Channels.csv", body]]);
  check(c.report.files[0].encoding.startsWith("windows-1252"), "detected windows-1252");
  const ch = JSON.parse(c.res.json());
  check(ch[0]?.name === "Café ñ €", `name decoded: ${JSON.stringify(ch[0]?.name)}`);
  // UTF-8 with Omega: must be detected as UTF-8, and re-encoding to 1252 must warn
  const u = run("c2) UTF-8 with Omega (not representable in 1252)", [["Channels.csv", Buffer.from(hdr + "1,Café Ω-less,Analogue,\t146.52000,\t146.52000\n")]]);
  check(u.report.files[0].encoding === "UTF-8", "detected UTF-8");
  check(u.report.diagnostics.some((d) => d.severity === "warning" && /windows-1252/.test(d.message)), "unmappable-char warning on output");
});

// (d) UTF-16LE with BOM
guard("d", () => {
  const text = "Channel Number,Channel Name,Channel Type,Rx Frequency,Tx Frequency\r\n1,Café Ω,Analogue,\t146.52000,\t146.52000\r\n";
  const bytes = Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(text, "utf16le")]);
  const d = run("d) UTF-16LE with BOM", [["Channels.csv", bytes]]);
  check(d.report.files[0].encoding.startsWith("UTF-16LE"), "detected UTF-16LE (BOM)");
  check(d.report.channels === 1 && JSON.parse(d.res.json())[0].name === "Café Ω", "parsed channel name with Omega");
});

// (e) garbage
guard("e", () => {
  const rnd = Buffer.alloc(4096); let x = 12345;
  for (let i = 0; i < rnd.length; i++) { x = (x * 1103515245 + 12345) & 0x7fffffff; rnd[i] = x >> 16; }
  const e = run("e) garbage bytes (+ garbage zip + empty file + truncated zip)", [
    ["Channels.csv", rnd], ["junk.zip", rnd], ["empty.csv", Buffer.alloc(0)], ["trunc.zip", a.res.zip().slice(0, 100)],
  ]);
  check(e.report.diagnostics.length > 0, "diagnostics reported instead of crashing");
});

console.log(failed ? `\n${failed} FAILED` : "\nALL OK");
process.exit(failed ? 1 : 0);
