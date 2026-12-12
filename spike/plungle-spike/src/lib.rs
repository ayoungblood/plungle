//! Throwaway spike: decode text files, parse OpenGD77 Channels.csv, emit JSON / ODS / zip.
//! All input-derived failures become diagnostics; nothing here should panic.

use std::io::{Cursor, Read, Write};

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};
use serde::Serialize;
use wasm_bindgen::prelude::*;

const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024; // zip-bomb guard per entry

pub struct InFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

#[derive(Serialize, Debug, Clone)]
pub struct Diagnostic {
    pub severity: &'static str, // "error" | "warning" | "info"
    pub message: String,
    pub file: Option<String>,
    pub line: Option<u64>,
}

#[derive(Serialize, Debug)]
pub struct FileInfo {
    pub name: String,
    pub bytes: usize,
    pub encoding: String,
    pub replacement_lines: Vec<u64>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Channel {
    pub name: String,
    pub kind: String,
    pub rx_mhz: f64,
    pub tx_mhz: f64,
}

#[derive(Serialize, Debug, Default)]
pub struct Report {
    pub files: Vec<FileInfo>,
    pub channels: usize,
    pub ods_roundtrip_channels: Option<usize>,
    pub zip_roundtrip_files: Option<usize>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Default)]
pub struct Output {
    pub report: Report,
    pub json: String,
    pub ods: Vec<u8>,
    pub zip: Vec<u8>,
}

fn diag(r: &mut Report, severity: &'static str, message: impl Into<String>, file: Option<&str>, line: Option<u64>) {
    r.diagnostics.push(Diagnostic { severity, message: message.into(), file: file.map(String::from), line });
}

/// Returns a safe relative path, or None for absolute / parent-escaping names.
fn sanitize(name: &str) -> Option<String> {
    let name = name.replace('\\', "/");
    if name.starts_with('/') || name.chars().nth(1) == Some(':') {
        return None;
    }
    let mut parts = Vec::new();
    for p in name.split('/') {
        match p {
            "" | "." => {}
            ".." => return None,
            p => parts.push(p),
        }
    }
    if parts.is_empty() { None } else { Some(parts.join("/")) }
}

/// Unpack zips in place; other files pass through.
fn expand(files: Vec<InFile>, r: &mut Report) -> Vec<InFile> {
    let mut out = Vec::new();
    for f in files {
        if !f.name.to_lowercase().ends_with(".zip") {
            out.push(f);
            continue;
        }
        let mut z = match zip::ZipArchive::new(Cursor::new(&f.bytes)) {
            Ok(z) => z,
            Err(e) => {
                diag(r, "error", format!("cannot open zip: {e}"), Some(&f.name), None);
                continue;
            }
        };
        for i in 0..z.len() {
            let mut entry = match z.by_index(i) {
                Ok(e) => e,
                Err(e) => {
                    diag(r, "error", format!("bad zip entry {i}: {e}"), Some(&f.name), None);
                    continue;
                }
            };
            if entry.is_dir() {
                continue;
            }
            let Some(name) = sanitize(entry.name()) else {
                diag(r, "warning", format!("skipped unsafe zip path {:?}", entry.name()), Some(&f.name), None);
                continue;
            };
            let mut bytes = Vec::new();
            match entry.by_ref().take(MAX_ENTRY_BYTES + 1).read_to_end(&mut bytes) {
                Ok(_) if bytes.len() as u64 > MAX_ENTRY_BYTES => {
                    diag(r, "error", format!("{name} exceeds size limit"), Some(&f.name), None)
                }
                Ok(_) => out.push(InFile { name, bytes }),
                Err(e) => diag(r, "error", format!("cannot read {name}: {e}"), Some(&f.name), None),
            }
        }
    }
    out
}

/// BOM -> strict UTF-8 -> Windows-1252. Returns text, encoding label, lines with U+FFFD.
fn decode(bytes: &[u8]) -> (String, String, Vec<u64>) {
    let (enc, label, body): (&'static Encoding, String, &[u8]) = match Encoding::for_bom(bytes) {
        Some((e, n)) => (e, format!("{} (BOM)", e.name()), bytes.get(n..).unwrap_or_default()),
        None => match UTF_8.decode_without_bom_handling_and_without_replacement(bytes) {
            Some(_) => (UTF_8, "UTF-8".into(), bytes),
            None => (WINDOWS_1252, "windows-1252 (fallback)".into(), bytes),
        },
    };
    let (text, _had_errors) = enc.decode_without_bom_handling(body);
    let text = text.into_owned();
    let bad = text
        .lines()
        .enumerate()
        .filter(|(_, l)| l.contains('\u{FFFD}'))
        .map(|(i, _)| i as u64 + 1)
        .collect();
    (text, label, bad)
}

fn parse_channels(file: &str, text: &str, r: &mut Report) -> Vec<Channel> {
    let mut rdr = csv::ReaderBuilder::new().flexible(true).from_reader(text.as_bytes());
    let headers = match rdr.headers() {
        Ok(h) => h.clone(),
        Err(e) => {
            diag(r, "error", format!("bad header: {e}"), Some(file), None);
            return vec![];
        }
    };
    let col = |n: &str| headers.iter().position(|h| h.trim() == n);
    let (Some(c_name), Some(c_type), Some(c_rx), Some(c_tx)) =
        (col("Channel Name"), col("Channel Type"), col("Rx Frequency"), col("Tx Frequency"))
    else {
        diag(r, "error", "Channels.csv is missing expected columns", Some(file), Some(1));
        return vec![];
    };
    let mut out = Vec::new();
    for rec in rdr.records() {
        let rec = match rec {
            Ok(rec) => rec,
            Err(e) => {
                let line = e.position().map(|p| p.line());
                diag(r, "error", format!("bad record: {e}"), Some(file), line);
                continue;
            }
        };
        let line = rec.position().map(|p| p.line());
        let get = |i: usize| rec.get(i).unwrap_or("").trim();
        // Frequencies are exported with a leading tab; trim() handles it.
        match (get(c_rx).parse::<f64>(), get(c_tx).parse::<f64>()) {
            (Ok(rx_mhz), Ok(tx_mhz)) => out.push(Channel {
                name: get(c_name).into(),
                kind: get(c_type).into(),
                rx_mhz,
                tx_mhz,
            }),
            _ => diag(r, "error", "unparseable frequency; channel skipped", Some(file), line),
        }
    }
    out
}

#[cfg(feature = "ods")]
fn make_ods(channels: &[Channel], r: &mut Report) -> Vec<u8> {
    use spreadsheet_ods::{Sheet, WorkBook, read_ods_buf, write_ods_buf};
    let mut sheet = Sheet::new("Channels");
    for (c, h) in ["Name", "Type", "RX MHz", "TX MHz"].iter().enumerate() {
        sheet.set_value(0, c as u32, *h);
    }
    for (i, ch) in channels.iter().enumerate() {
        let row = i as u32 + 1;
        sheet.set_value(row, 0, ch.name.as_str());
        sheet.set_value(row, 1, ch.kind.as_str());
        sheet.set_value(row, 2, ch.rx_mhz);
        sheet.set_value(row, 3, ch.tx_mhz);
    }
    let mut wb = WorkBook::new_empty();
    wb.push_sheet(sheet);
    let buf = match write_ods_buf(&mut wb, Vec::new()) {
        Ok(b) => b,
        Err(e) => {
            diag(r, "error", format!("ODS write failed: {e}"), None, None);
            return vec![];
        }
    };
    match read_ods_buf(&buf) {
        Ok(back) => {
            let rows = back.sheet(0).used_grid_size().0 as usize;
            r.ods_roundtrip_channels = Some(rows.saturating_sub(1));
            if rows.saturating_sub(1) != channels.len() {
                diag(r, "error", format!("ODS round trip: {} rows back, {} expected", rows.saturating_sub(1), channels.len()), None, None);
            }
        }
        Err(e) => diag(r, "error", format!("ODS read-back failed: {e}"), None, None),
    }
    buf
}

#[cfg(not(feature = "ods"))]
fn make_ods(_: &[Channel], r: &mut Report) -> Vec<u8> {
    diag(r, "info", "built without the `ods` feature", None, None);
    vec![]
}

/// Zip of all text files re-encoded to Windows-1252 with CRLF, then read back.
fn make_zip(texts: &[(String, String)], r: &mut Report) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    // Fixed timestamp: reproducible output. (Does NOT avoid the clock if zip's `time` feature is on:
    // FileOptions::default() reads the clock eagerly. See FINDINGS.md.)
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    for (name, text) in texts {
        let crlf = text.replace("\r\n", "\n").replace('\n', "\r\n");
        let (bytes, _, unmappable) = WINDOWS_1252.encode(&crlf);
        if unmappable {
            diag(r, "warning", "characters not representable in windows-1252 were replaced", Some(name), None);
        }
        if let Err(e) = w.start_file(name.as_str(), opts).map_err(|e| e.to_string()).and_then(|_| w.write_all(&bytes).map_err(|e| e.to_string())) {
            diag(r, "error", format!("zip write failed: {e}"), Some(name), None);
        }
    }
    let buf = match w.finish() {
        Ok(c) => c.into_inner(),
        Err(e) => {
            diag(r, "error", format!("zip finish failed: {e}"), None, None);
            return vec![];
        }
    };
    match zip::ZipArchive::new(Cursor::new(&buf)) {
        Ok(z) => r.zip_roundtrip_files = Some(z.len()),
        Err(e) => diag(r, "error", format!("zip read-back failed: {e}"), None, None),
    }
    buf
}

pub fn process(files: Vec<InFile>) -> Output {
    let mut r = Report::default();
    let files = expand(files, &mut r);
    let mut texts = Vec::new();
    let mut channels = Vec::new();
    for f in &files {
        let (text, encoding, bad) = decode(&f.bytes);
        for l in &bad {
            diag(&mut r, "warning", "undecodable bytes replaced with U+FFFD", Some(&f.name), Some(*l));
        }
        if f.bytes.contains(&0) && encoding.starts_with("windows-1252") {
            diag(&mut r, "warning", "file contains NUL bytes; probably not a text file", Some(&f.name), None);
        }
        r.files.push(FileInfo { name: f.name.clone(), bytes: f.bytes.len(), encoding, replacement_lines: bad });
        if f.name.rsplit('/').next().is_some_and(|b| b.eq_ignore_ascii_case("Channels.csv")) {
            channels.extend(parse_channels(&f.name, &text, &mut r));
        }
        texts.push((f.name.clone(), text));
    }
    if channels.is_empty() {
        diag(&mut r, "warning", "no channels found (is Channels.csv included?)", None, None);
    }
    r.channels = channels.len();
    let json = serde_json::to_string_pretty(&channels).unwrap_or_else(|e| {
        diag(&mut r, "error", format!("json: {e}"), None, None);
        String::new()
    });
    let ods = make_ods(&channels, &mut r);
    let zip = make_zip(&texts, &mut r);
    Output { report: r, json, ods, zip }
}

// ---- wasm boundary -------------------------------------------------------------------------

#[wasm_bindgen]
pub struct Session {
    files: Vec<InFile>,
}

#[wasm_bindgen]
pub struct Result_ {
    out: Output,
}

#[wasm_bindgen]
impl Session {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Session {
        console_error_panic_hook::set_once();
        Session { files: Vec::new() }
    }
    pub fn add_file(&mut self, name: String, bytes: &[u8]) {
        self.files.push(InFile { name, bytes: bytes.to_vec() });
    }
    pub fn process(&mut self) -> Result_ {
        Result_ { out: process(std::mem::take(&mut self.files)) }
    }
}

impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
impl Result_ {
    /// Report (encodings, counts, diagnostics) as JSON.
    pub fn report(&self) -> String {
        serde_json::to_string(&self.out.report).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
    }
    pub fn json(&self) -> String {
        self.out.json.clone()
    }
    pub fn ods(&self) -> Vec<u8> {
        self.out.ods.clone()
    }
    pub fn zip(&self) -> Vec<u8> {
        self.out.zip.clone()
    }
}
