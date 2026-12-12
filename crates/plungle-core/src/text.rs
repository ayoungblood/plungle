//! Text encoding: detecting and decoding input files, encoding output files.
//!
//! CPS software writes files in various encodings (UTF-8 with or without BOM, UTF-16, legacy
//! Windows code pages). Every input file's encoding is determined explicitly and reported to the
//! user; every output file is written in the encoding its CPS expects (PLAN.md, Text Encoding).

use std::fmt;

use serde::{Serialize, Serializer};

use crate::diagnostics::{Code, Diagnostic, Diagnostics, Fatal};

/// A text encoding (wraps an `encoding_rs` encoding).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextEncoding(&'static encoding_rs::Encoding);

impl TextEncoding {
    pub const UTF_8: TextEncoding = TextEncoding(encoding_rs::UTF_8);
    pub const UTF_16LE: TextEncoding = TextEncoding(encoding_rs::UTF_16LE);
    pub const UTF_16BE: TextEncoding = TextEncoding(encoding_rs::UTF_16BE);
    pub const WINDOWS_1252: TextEncoding = TextEncoding(encoding_rs::WINDOWS_1252);

    /// Looks up an encoding by a WHATWG label ("utf-8", "windows-1252", "latin1", "gbk", ...).
    pub fn from_label(label: &str) -> Option<TextEncoding> {
        encoding_rs::Encoding::for_label(label.trim().as_bytes()).map(TextEncoding)
    }

    /// Canonical name, e.g. "UTF-8", "windows-1252".
    pub fn name(self) -> &'static str {
        self.0.name()
    }

    pub fn inner(self) -> &'static encoding_rs::Encoding {
        self.0
    }
}

impl fmt::Display for TextEncoding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl Serialize for TextEncoding {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.name())
    }
}

/// How the encoding of an input file was determined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Detection {
    /// A byte-order mark at the start of the file.
    Bom,
    /// The bytes are valid UTF-8 (no BOM).
    ValidUtf8,
    /// Not UTF-8, so the driver's declared legacy encoding was used.
    DriverDefault,
    /// The user chose the encoding.
    UserOverride,
}

impl Detection {
    /// A short phrase for messages, e.g. "byte-order mark found".
    pub fn describe(self) -> &'static str {
        match self {
            Detection::Bom => "byte-order mark found",
            Detection::ValidUtf8 => "the file is valid UTF-8",
            Detection::DriverDefault => {
                "not valid UTF-8, so the usual encoding for this format was used"
            }
            Detection::UserOverride => "chosen by you",
        }
    }
}

/// A decoded input file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedText {
    /// The text, without BOM.
    pub text: String,
    pub encoding: TextEncoding,
    pub detection: Detection,
    pub had_bom: bool,
}

/// Line terminator for output files.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum LineEnding {
    Lf,
    CrLf,
}

impl LineEnding {
    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::Lf => "\n",
            LineEnding::CrLf => "\r\n",
        }
    }
}

/// How an output file must be encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputEncoding {
    pub encoding: TextEncoding,
    /// Write a byte-order mark.
    pub bom: bool,
}

/// Works out which encoding to read `bytes` with, how that was decided, and how many bytes at the
/// start are a byte-order mark to skip (0 if none). Order: user override, BOM, valid UTF-8,
/// `driver_default`. Does not decode anything beyond checking UTF-8 validity.
pub fn detect(
    bytes: &[u8],
    driver_default: TextEncoding,
    user_override: Option<TextEncoding>,
) -> (TextEncoding, Detection, usize) {
    let bom = encoding_rs::Encoding::for_bom(bytes);
    if let Some(chosen) = user_override {
        // The user's choice wins, but a BOM that agrees with it is still not part of the text.
        let bom_len = match bom {
            Some((found, len)) if found == chosen.inner() => len,
            _ => 0,
        };
        return (chosen, Detection::UserOverride, bom_len);
    }
    if let Some((found, len)) = bom {
        return (TextEncoding(found), Detection::Bom, len);
    }
    if std::str::from_utf8(bytes).is_ok() {
        return (TextEncoding::UTF_8, Detection::ValidUtf8, 0);
    }
    (driver_default, Detection::DriverDefault, 0)
}

/// Decodes one input file (PLAN.md, Text Encoding):
/// 1. `user_override` if given; else
/// 2. a BOM (UTF-8, UTF-16LE, UTF-16BE); else
/// 3. UTF-8 if the bytes are valid UTF-8; else
/// 4. `driver_default`.
///
/// Records a [`crate::Code::EncodingDetected`] info diagnostic for the file, a
/// [`crate::Code::DecodeReplaced`] warning (with line numbers) if any bytes were invalid, and
/// returns [`crate::Code::NotText`] as fatal if the file looks binary (NUL bytes or many control
/// characters).
pub fn decode(
    file: &str,
    bytes: &[u8],
    driver_default: TextEncoding,
    user_override: Option<TextEncoding>,
    diags: &mut Diagnostics,
) -> Result<DecodedText, Fatal> {
    let (encoding, detection, bom_len) = detect(bytes, driver_default, user_override);
    let body = bytes.get(bom_len..).unwrap_or_default();

    // The BOM is already skipped, so tell encoding_rs not to look for one again. Malformed bytes
    // become U+FFFD; we report those below instead of failing.
    let (text, _) = encoding.inner().decode_without_bom_handling(body);

    // Checking the decoded text (not the raw bytes) lets real UTF-16 through: its NUL bytes are
    // part of the encoding, while a decoded U+0000 is always a sign of binary data.
    if let Some(reason) = binary_reason(&text) {
        return Err(not_text_error(file, reason, detection).into());
    }

    diags.push(encoding_detected(file, encoding, detection));
    if let Some(replaced) = replacement_warning(file, &text, encoding) {
        diags.push(replaced);
    }

    Ok(DecodedText {
        text: text.into_owned(),
        encoding,
        detection,
        had_bom: bom_len > 0,
    })
}

/// A file is treated as binary if it contains a NUL character, or if more than 5% of its
/// characters are control characters other than tab, carriage return, and line feed. (Real CPS
/// exports are plain text; a handful of stray control characters is not enough to trip this.)
const MAX_CONTROL_PERCENT: usize = 5;

/// Why a file looks like binary data, or `None` if it looks like text.
fn binary_reason(text: &str) -> Option<BinaryReason> {
    let mut total = 0usize;
    let mut control = 0usize;
    for c in text.chars() {
        if c == '\0' {
            return Some(BinaryReason::NulBytes);
        }
        total += 1;
        if c.is_control() && !matches!(c, '\t' | '\r' | '\n') {
            control += 1;
        }
    }
    if control * 100 > total * MAX_CONTROL_PERCENT {
        Some(BinaryReason::ControlCharacters)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinaryReason {
    NulBytes,
    ControlCharacters,
}

fn not_text_error(file: &str, reason: BinaryReason, detection: Detection) -> Diagnostic {
    let what = match reason {
        BinaryReason::NulBytes => "it contains NUL bytes",
        BinaryReason::ControlCharacters => "it contains many control characters",
    };
    let mut help = String::from(
        "Check that you chose the right file: CPS export files are plain text (.csv). \
         Binary codeplug files (.rdt, .g77, ...) cannot be read; export from the CPS instead.",
    );
    // NUL bytes in a file we decoded as UTF-8 or a legacy encoding are what UTF-16 text looks like
    // when its byte-order mark is missing.
    if reason == BinaryReason::NulBytes && detection != Detection::UserOverride {
        help.push_str(" If the file is text saved as UTF-16, choose the UTF-16 encoding for it.");
    }
    Diagnostic::new(
        Code::NotText,
        format!("\"{file}\" does not look like a text file ({what})"),
    )
    .file(file)
    .help(help)
}

/// The info diagnostic that tells the user which encoding a file was read with and why.
fn encoding_detected(file: &str, encoding: TextEncoding, detection: Detection) -> Diagnostic {
    let mut diag = Diagnostic::new(
        Code::EncodingDetected,
        format!("Read as {encoding} ({})", detection.describe()),
    )
    .file(file);
    if detection == Detection::DriverDefault {
        diag = diag.help(
            "If accented or special characters look wrong, choose the encoding your CPS \
             used when it exported this file.",
        );
    }
    diag
}

/// How many line numbers a [`Code::DecodeReplaced`] message lists before saying "and N more".
const MAX_LISTED_LINES: usize = 10;

/// A warning listing the lines of `text` that contain U+FFFD, or `None` if there are none.
fn replacement_warning(file: &str, text: &str, encoding: TextEncoding) -> Option<Diagnostic> {
    // Lines are counted by '\n', the same way the CSV reader counts them.
    let lines: Vec<usize> = text
        .split('\n')
        .enumerate()
        .filter(|(_, line)| line.contains('\u{FFFD}'))
        .map(|(index, _)| index + 1)
        .collect();
    let first = *lines.first()?;

    let listed: Vec<String> = lines
        .iter()
        .take(MAX_LISTED_LINES)
        .map(|n| n.to_string())
        .collect();
    let more = lines.len().saturating_sub(MAX_LISTED_LINES);
    let mut where_ = format!(
        "{} {}",
        if lines.len() == 1 { "line" } else { "lines" },
        listed.join(", ")
    );
    if more > 0 {
        where_.push_str(&format!(" and {more} more"));
    }

    Some(
        Diagnostic::new(
            Code::DecodeReplaced,
            format!(
                "Some characters could not be read as {encoding} and were replaced with \
                 \u{FFFD} on {where_}"
            ),
        )
        .file(file)
        .line(first as u64)
        .help(
            "The file may use a different encoding than the one plungle chose. Choose the \
             encoding your CPS used when it exported this file.",
        ),
    )
}

/// Whether `encoding` is one of the Unicode encodings, which can represent every character.
fn is_unicode(encoding: TextEncoding) -> bool {
    let e = encoding.inner();
    e == encoding_rs::UTF_8 || e == encoding_rs::UTF_16LE || e == encoding_rs::UTF_16BE
}

/// Whether `encoding` can store `c` as is.
fn can_represent(c: char, encoding: TextEncoding) -> bool {
    if c.is_ascii() || is_unicode(encoding) {
        return true;
    }
    let mut buf = [0u8; 4];
    let (_, _, had_unmappable) = encoding
        .inner()
        .output_encoding()
        .encode(c.encode_utf8(&mut buf));
    !had_unmappable
}

/// An ASCII stand-in for a character that older encodings often lack, or `None` if there is no
/// obvious one (the caller then uses '?'). An empty string means "drop it" (invisible characters
/// and combining accents).
fn transliterate(c: char) -> Option<&'static str> {
    Some(match c {
        // Accented letters: the plain letter. (Only used when the encoding lacks the accented
        // form; Windows-1252 keeps most of the ones in this table's first rows.)
        'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'Ā' | 'Ă' | 'Ą' => "A",
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => "a",
        'Æ' => "AE",
        'æ' => "ae",
        'Ç' | 'Ć' | 'Ĉ' | 'Ċ' | 'Č' => "C",
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => "c",
        'Ð' | 'Ď' | 'Đ' => "D",
        'ð' | 'ď' | 'đ' => "d",
        'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ĕ' | 'Ė' | 'Ę' | 'Ě' => "E",
        'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => "e",
        'Ĝ' | 'Ğ' | 'Ġ' | 'Ģ' => "G",
        'ĝ' | 'ğ' | 'ġ' | 'ģ' => "g",
        'Ĥ' | 'Ħ' => "H",
        'ĥ' | 'ħ' => "h",
        'Ì' | 'Í' | 'Î' | 'Ï' | 'Ĩ' | 'Ī' | 'Ĭ' | 'Į' | 'İ' => "I",
        'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => "i",
        'Ĵ' => "J",
        'ĵ' => "j",
        'Ķ' => "K",
        'ķ' => "k",
        'Ĺ' | 'Ļ' | 'Ľ' | 'Ŀ' | 'Ł' => "L",
        'ĺ' | 'ļ' | 'ľ' | 'ŀ' | 'ł' => "l",
        'Ñ' | 'Ń' | 'Ņ' | 'Ň' => "N",
        'ñ' | 'ń' | 'ņ' | 'ň' => "n",
        'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' | 'Ō' | 'Ŏ' | 'Ő' => "O",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => "o",
        'Œ' => "OE",
        'œ' => "oe",
        'Ŕ' | 'Ŗ' | 'Ř' => "R",
        'ŕ' | 'ŗ' | 'ř' => "r",
        'Ś' | 'Ŝ' | 'Ş' | 'Š' => "S",
        'ś' | 'ŝ' | 'ş' | 'š' => "s",
        'ß' => "ss",
        'Ţ' | 'Ť' | 'Ŧ' => "T",
        'ţ' | 'ť' | 'ŧ' => "t",
        'Þ' => "TH",
        'þ' => "th",
        'Ù' | 'Ú' | 'Û' | 'Ü' | 'Ũ' | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų' => "U",
        'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų' => "u",
        'Ŵ' => "W",
        'ŵ' => "w",
        'Ý' | 'Ŷ' | 'Ÿ' => "Y",
        'ý' | 'ÿ' | 'ŷ' => "y",
        'Ź' | 'Ż' | 'Ž' => "Z",
        'ź' | 'ż' | 'ž' => "z",
        // Quotes, dashes, ellipsis.
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{2032}' | '\u{00B4}' => "'",
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{2033}' => "\"",
        '\u{2010}'..='\u{2015}' | '\u{2212}' => "-",
        '\u{2026}' => "...",
        '\u{00AB}' | '\u{2039}' => "<",
        '\u{00BB}' | '\u{203A}' => ">",
        // Spaces: no-break, en, em, thin, ideographic, ...
        '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => " ",
        // Invisible characters and combining accents (e.g. "e" + U+0301) are dropped.
        '\u{200B}'..='\u{200D}'
        | '\u{2060}'
        | '\u{FEFF}'
        | '\u{00AD}'
        | '\u{0300}'..='\u{036F}' => "",
        // Symbols with a conventional spelled-out form.
        '\u{2022}' | '\u{25CF}' => "*",
        '\u{00D7}' => "x",
        '\u{20AC}' => "EUR",
        '\u{2122}' => "(TM)",
        '\u{00A9}' => "(C)",
        '\u{00AE}' => "(R)",
        '\u{00BD}' => "1/2",
        '\u{00BC}' => "1/4",
        '\u{00BE}' => "3/4",
        _ => return None,
    })
}

/// Rewrites `text` so every character can be stored in `encoding`. Returns the new text and, in
/// order of appearance, each character that had to be replaced with what it became. Does not
/// touch characters the encoding can already store.
fn fit(text: &str, encoding: TextEncoding) -> (String, Vec<(char, &'static str)>) {
    let mut fitted = String::with_capacity(text.len());
    let mut replaced = Vec::new();
    for c in text.chars() {
        if can_represent(c, encoding) {
            fitted.push(c);
        } else {
            let stand_in = transliterate(c).unwrap_or("?");
            fitted.push_str(stand_in);
            replaced.push((c, stand_in));
        }
    }
    (fitted, replaced)
}

/// How many distinct replacements a [`Code::EncodeReplaced`] message spells out.
const MAX_LISTED_REPLACEMENTS: usize = 5;

/// A warning for one output line, e.g. `Replaced Ω with ? and ñ with n on line 3 ...`.
fn replacement_diagnostic(
    file: &str,
    line_number: usize,
    encoding: TextEncoding,
    replaced: &[(char, &'static str)],
    before: &str,
    after: &str,
) -> Diagnostic {
    // List each distinct replacement once, in order of first appearance.
    let mut distinct: Vec<(char, &str)> = Vec::new();
    for &(c, stand_in) in replaced {
        if !distinct.iter().any(|&(seen, _)| seen == c) {
            distinct.push((c, stand_in));
        }
    }
    let mut parts: Vec<String> = distinct
        .iter()
        .take(MAX_LISTED_REPLACEMENTS)
        .map(|&(c, stand_in)| {
            if stand_in.is_empty() {
                format!("removed \"{c}\"")
            } else {
                format!("\"{c}\" became \"{stand_in}\"")
            }
        })
        .collect();
    let more = distinct.len().saturating_sub(MAX_LISTED_REPLACEMENTS);
    if more > 0 {
        parts.push(format!("and {more} more"));
    }
    Diagnostic::new(
        Code::EncodeReplaced,
        format!(
            "Characters that {encoding} cannot store were replaced: {}",
            parts.join(", ")
        ),
    )
    .file(file)
    .line(line_number as u64)
    .help(
        "The radio software cannot read these characters from this file. Use plain letters in \
         names if you want them kept exactly.",
    )
    .change(before, after)
}

/// Encodes `text` for an output file. Characters the encoding cannot represent are transliterated
/// where an obvious equivalent exists (é → e, “ → ") or replaced with '?', and reported once per
/// line with [`crate::Code::EncodeReplaced`]. Never emits HTML numeric references (which
/// `encoding_rs` would). Line endings are not changed.
///
/// A byte-order mark is written only for UTF-8 and UTF-16 (`output.bom` is ignored for legacy
/// encodings, which have none). UTF-16 is encoded here because `encoding_rs` cannot produce it.
pub fn encode(file: &str, text: &str, output: OutputEncoding, diags: &mut Diagnostics) -> Vec<u8> {
    let encoding = output.encoding;

    // Fix up each line separately so each problem is reported with its line number. Lines keep
    // their terminators ('\n', and the '\r' before it) so line endings are untouched.
    let mut fitted = String::with_capacity(text.len());
    if is_unicode(encoding) {
        fitted.push_str(text);
    } else {
        for (index, line) in text.split_inclusive('\n').enumerate() {
            let (new_line, replaced) = fit(line, encoding);
            if !replaced.is_empty() {
                let end = ['\r', '\n'];
                diags.push(replacement_diagnostic(
                    file,
                    index + 1,
                    encoding,
                    &replaced,
                    line.trim_end_matches(end),
                    new_line.trim_end_matches(end),
                ));
            }
            fitted.push_str(&new_line);
        }
    }

    let e = encoding.inner();
    let mut bytes = Vec::new();
    if e == encoding_rs::UTF_16LE || e == encoding_rs::UTF_16BE {
        let little = e == encoding_rs::UTF_16LE;
        if output.bom {
            // U+FEFF written in the file's byte order: FF FE for little endian, FE FF for big.
            bytes.extend_from_slice(&utf16_unit(0xFEFF, little));
        }
        for unit in fitted.encode_utf16() {
            bytes.extend_from_slice(&utf16_unit(unit, little));
        }
    } else if e == encoding_rs::UTF_8 {
        if output.bom {
            bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        }
        bytes.extend_from_slice(fitted.as_bytes());
    } else {
        // Everything is representable now, so `encode` has nothing to turn into "&#...;".
        let (encoded, _, _) = e.output_encoding().encode(&fitted);
        bytes.extend_from_slice(&encoded);
    }
    bytes
}

/// One UTF-16 code unit as two bytes.
fn utf16_unit(unit: u16, little_endian: bool) -> [u8; 2] {
    if little_endian {
        unit.to_le_bytes()
    } else {
        unit.to_be_bytes()
    }
}

/// Returns `text` changed so every character can be represented in `encoding` (same
/// transliteration rules as [`encode`]), or `None` if it already can. Drivers call this per item
/// so the change can be reported against the item rather than a file line.
pub fn fit_to_encoding(text: &str, encoding: TextEncoding) -> Option<String> {
    if is_unicode(encoding) {
        return None;
    }
    let (fitted, replaced) = fit(text, encoding);
    if replaced.is_empty() {
        None
    } else {
        Some(fitted)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Severity;

    const W1252: TextEncoding = TextEncoding::WINDOWS_1252;

    fn decode_default(bytes: &[u8]) -> (Result<DecodedText, Fatal>, Diagnostics) {
        let mut diags = Diagnostics::new();
        let result = decode("Channels.csv", bytes, W1252, None, &mut diags);
        (result, diags)
    }

    fn utf16(text: &str, little: bool, bom: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let mut units: Vec<u16> = text.encode_utf16().collect();
        if bom {
            units.insert(0, 0xFEFF);
        }
        for u in units {
            out.extend_from_slice(&utf16_unit(u, little));
        }
        out
    }

    fn output(encoding: TextEncoding, bom: bool) -> OutputEncoding {
        OutputEncoding { encoding, bom }
    }

    fn codes(diags: &Diagnostics) -> Vec<Code> {
        diags.iter().map(|d| d.code).collect()
    }

    // --- decoding: detection paths ---------------------------------------------------------

    #[test]
    fn valid_utf8_is_detected() {
        let (result, diags) = decode_default("Café ñ €".as_bytes());
        let decoded = result.unwrap();
        assert_eq!(decoded.text, "Café ñ €");
        assert_eq!(decoded.encoding, TextEncoding::UTF_8);
        assert_eq!(decoded.detection, Detection::ValidUtf8);
        assert!(!decoded.had_bom);
        assert_eq!(codes(&diags), vec![Code::EncodingDetected]);
        let info = diags.iter().next().unwrap();
        assert_eq!(info.severity, Severity::Info);
        assert_eq!(info.location.file.as_deref(), Some("Channels.csv"));
        assert!(info.message.contains("UTF-8"), "{}", info.message);
    }

    #[test]
    fn utf8_bom_is_detected_and_stripped() {
        let bytes = [&[0xEF, 0xBB, 0xBF][..], "Name\r\n".as_bytes()].concat();
        let (result, diags) = decode_default(&bytes);
        let decoded = result.unwrap();
        assert_eq!(decoded.text, "Name\r\n");
        assert_eq!(decoded.encoding, TextEncoding::UTF_8);
        assert_eq!(decoded.detection, Detection::Bom);
        assert!(decoded.had_bom);
        assert_eq!(codes(&diags), vec![Code::EncodingDetected]);
    }

    #[test]
    fn utf16_boms_are_detected_and_stripped() {
        for little in [true, false] {
            let (result, _) = decode_default(&utf16("Café ñ €\n", little, true));
            let decoded = result.unwrap();
            assert_eq!(decoded.text, "Café ñ €\n");
            assert_eq!(decoded.detection, Detection::Bom);
            assert!(decoded.had_bom);
            let expected = if little {
                TextEncoding::UTF_16LE
            } else {
                TextEncoding::UTF_16BE
            };
            assert_eq!(decoded.encoding, expected);
        }
    }

    #[test]
    fn windows_1252_is_the_fallback_for_invalid_utf8() {
        // "Café ñ €" as Windows-1252 bytes.
        let bytes = b"Caf\xE9 \xF1 \x80";
        let (result, diags) = decode_default(bytes);
        let decoded = result.unwrap();
        assert_eq!(decoded.text, "Café ñ €");
        assert_eq!(decoded.encoding, W1252);
        assert_eq!(decoded.detection, Detection::DriverDefault);
        // Windows-1252 never produces replacement characters, so only the info is reported.
        assert_eq!(codes(&diags), vec![Code::EncodingDetected]);
        assert!(diags.iter().next().unwrap().help.is_some());
    }

    #[test]
    fn driver_default_other_than_1252_is_used() {
        let gbk = TextEncoding::from_label("gbk").unwrap();
        let mut diags = Diagnostics::new();
        // 你好 in GBK.
        let decoded = decode("a.csv", b"\xC4\xE3\xBA\xC3", gbk, None, &mut diags).unwrap();
        assert_eq!(decoded.text, "你好");
        assert_eq!(decoded.detection, Detection::DriverDefault);
        assert_eq!(decoded.encoding.name(), "GBK");
    }

    #[test]
    fn user_override_wins_over_everything() {
        let mut diags = Diagnostics::new();
        // Valid UTF-8 "é", but the user says Windows-1252: shown as the two bytes' characters.
        let decoded = decode("a.csv", "é".as_bytes(), W1252, Some(W1252), &mut diags).unwrap();
        assert_eq!(decoded.text, "Ã©");
        assert_eq!(decoded.detection, Detection::UserOverride);

        // A UTF-8 BOM does not beat an override either: it is just text for Windows-1252.
        let bytes = [0xEF, 0xBB, 0xBF, b'x'];
        let decoded = decode("a.csv", &bytes, W1252, Some(W1252), &mut diags).unwrap();
        assert_eq!(decoded.text, "\u{EF}\u{BB}\u{BF}x");
        assert!(!decoded.had_bom);
    }

    #[test]
    fn user_override_skips_a_matching_bom() {
        let mut diags = Diagnostics::new();
        let bytes = utf16("ab\n", true, true);
        let decoded = decode(
            "a.csv",
            &bytes,
            W1252,
            Some(TextEncoding::UTF_16LE),
            &mut diags,
        )
        .unwrap();
        assert_eq!(decoded.text, "ab\n");
        assert_eq!(decoded.detection, Detection::UserOverride);
        assert!(decoded.had_bom);
    }

    #[test]
    fn user_override_can_read_utf16_without_bom() {
        let mut diags = Diagnostics::new();
        let bytes = utf16("Name,Zone\n", false, false);
        let decoded = decode(
            "a.csv",
            &bytes,
            W1252,
            Some(TextEncoding::UTF_16BE),
            &mut diags,
        )
        .unwrap();
        assert_eq!(decoded.text, "Name,Zone\n");
    }

    #[test]
    fn empty_file_is_empty_utf8() {
        let (result, _) = decode_default(b"");
        let decoded = result.unwrap();
        assert_eq!(decoded.text, "");
        assert_eq!(decoded.encoding, TextEncoding::UTF_8);
    }

    #[test]
    fn detect_reports_bom_length() {
        let (enc, how, len) = detect(&[0xFF, 0xFE, b'a', 0], W1252, None);
        assert_eq!((enc, how, len), (TextEncoding::UTF_16LE, Detection::Bom, 2));
        let (enc, how, len) = detect(b"plain", W1252, None);
        assert_eq!(
            (enc, how, len),
            (TextEncoding::UTF_8, Detection::ValidUtf8, 0)
        );
    }

    // --- decoding: replacements ------------------------------------------------------------

    #[test]
    fn invalid_bytes_with_utf8_default_are_reported_by_line() {
        let mut diags = Diagnostics::new();
        let bytes = b"ok\nbad \xFF here\nfine\n\xC3\n";
        let decoded = decode("a.csv", bytes, TextEncoding::UTF_8, None, &mut diags).unwrap();
        assert!(decoded.text.contains('\u{FFFD}'));
        assert_eq!(
            codes(&diags),
            vec![Code::EncodingDetected, Code::DecodeReplaced]
        );
        let warning = diags.iter().nth(1).unwrap();
        assert_eq!(warning.severity, Severity::Warning);
        assert_eq!(warning.location.line, Some(2));
        assert!(
            warning.message.contains("lines 2, 4"),
            "{}",
            warning.message
        );
    }

    #[test]
    fn long_replacement_lists_are_capped() {
        let mut diags = Diagnostics::new();
        let bytes = b"\xFF\n".repeat(15);
        decode("a.csv", &bytes, TextEncoding::UTF_8, None, &mut diags).unwrap();
        let warning = diags
            .iter()
            .find(|d| d.code == Code::DecodeReplaced)
            .unwrap();
        assert!(
            warning
                .message
                .contains("lines 1, 2, 3, 4, 5, 6, 7, 8, 9, 10 and 5 more"),
            "{}",
            warning.message
        );
    }

    #[test]
    fn single_replacement_says_line_not_lines() {
        let mut diags = Diagnostics::new();
        decode("a.csv", b"a\n\xFF\n", TextEncoding::UTF_8, None, &mut diags).unwrap();
        let warning = diags
            .iter()
            .find(|d| d.code == Code::DecodeReplaced)
            .unwrap();
        assert!(warning.message.contains("on line 2"), "{}", warning.message);
    }

    // --- decoding: binary data -------------------------------------------------------------

    #[test]
    fn nul_bytes_are_not_text() {
        let (result, diags) = decode_default(b"abc\0def");
        let Fatal(diag) = result.unwrap_err();
        assert_eq!(diag.code, Code::NotText);
        assert_eq!(diag.severity, Severity::Error);
        assert_eq!(diag.location.file.as_deref(), Some("Channels.csv"));
        assert!(diags.is_empty(), "fatal errors are returned, not pushed");
    }

    #[test]
    fn many_control_characters_are_not_text() {
        let bytes: Vec<u8> = (1u8..32).cycle().take(200).collect();
        let (result, _) = decode_default(&bytes);
        assert_eq!(result.unwrap_err().0.code, Code::NotText);
    }

    #[test]
    fn a_few_control_characters_are_tolerated() {
        let mut text = "Name,Zone\r\n".repeat(50);
        text.push('\u{1A}'); // DOS end-of-file marker
        let (result, _) = decode_default(text.as_bytes());
        assert!(result.is_ok());
    }

    #[test]
    fn utf16_without_bom_is_not_text_and_help_mentions_utf16() {
        let (result, _) = decode_default(&utf16("Name,Zone\n", true, false));
        let Fatal(diag) = result.unwrap_err();
        assert_eq!(diag.code, Code::NotText);
        assert!(diag.help.unwrap().contains("UTF-16"));
    }

    #[test]
    fn binary_codeplug_fixture_is_not_text() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/anytone_d878uv/basic.rdt"
        );
        let bytes = std::fs::read(path).unwrap();
        let (result, _) = decode_default(&bytes);
        assert_eq!(result.unwrap_err().0.code, Code::NotText);
    }

    #[test]
    fn real_csv_fixture_decodes_and_round_trips() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/opengd77_rt3s/basic/Channels.csv"
        );
        let bytes = std::fs::read(path).unwrap();
        let (result, diags) = decode_default(&bytes);
        let decoded = result.unwrap();
        assert_eq!(decoded.encoding, TextEncoding::UTF_8);
        assert_eq!(codes(&diags), vec![Code::EncodingDetected]);
        let mut out_diags = Diagnostics::new();
        let encoded = encode(
            "Channels.csv",
            &decoded.text,
            output(TextEncoding::UTF_8, false),
            &mut out_diags,
        );
        assert_eq!(encoded, bytes);
        assert!(out_diags.is_empty());
    }

    // --- encoding --------------------------------------------------------------------------

    #[test]
    fn utf8_output_with_and_without_bom() {
        let mut diags = Diagnostics::new();
        let plain = encode("a", "é€\n", output(TextEncoding::UTF_8, false), &mut diags);
        assert_eq!(plain, "é€\n".as_bytes());
        let with_bom = encode("a", "é€\n", output(TextEncoding::UTF_8, true), &mut diags);
        assert_eq!(&with_bom[..3], &[0xEF, 0xBB, 0xBF]);
        assert_eq!(&with_bom[3..], "é€\n".as_bytes());
        assert!(diags.is_empty());
    }

    #[test]
    fn utf16_output_round_trips_through_decode() {
        // Includes a character outside the Basic Multilingual Plane (a surrogate pair).
        let text = "Name,Zone\r\nCafé ñ €,😀\r\n";
        for (encoding, bom_bytes) in [
            (TextEncoding::UTF_16LE, [0xFF, 0xFE]),
            (TextEncoding::UTF_16BE, [0xFE, 0xFF]),
        ] {
            let mut diags = Diagnostics::new();
            let bytes = encode("a", text, output(encoding, true), &mut diags);
            assert_eq!(&bytes[..2], &bom_bytes);
            assert!(diags.is_empty());
            let decoded = decode("a", &bytes, W1252, None, &mut diags).unwrap();
            assert_eq!(decoded.text, text);
            assert_eq!(decoded.encoding, encoding);
            assert!(decoded.had_bom);
        }
    }

    #[test]
    fn utf16_output_without_bom_has_no_marker() {
        let mut diags = Diagnostics::new();
        let bytes = encode("a", "A", output(TextEncoding::UTF_16LE, false), &mut diags);
        assert_eq!(bytes, vec![0x41, 0x00]);
        let bytes = encode("a", "A", output(TextEncoding::UTF_16BE, false), &mut diags);
        assert_eq!(bytes, vec![0x00, 0x41]);
    }

    #[test]
    fn windows_1252_output_keeps_what_it_can_represent() {
        let mut diags = Diagnostics::new();
        let bytes = encode("a", "Café ñ €“x”\r\n", output(W1252, false), &mut diags);
        assert_eq!(bytes, b"Caf\xE9 \xF1 \x80\x93x\x94\r\n");
        assert!(diags.is_empty());
    }

    #[test]
    fn windows_1252_bom_flag_is_ignored() {
        let mut diags = Diagnostics::new();
        let bytes = encode("a", "A", output(W1252, true), &mut diags);
        assert_eq!(bytes, b"A");
    }

    #[test]
    fn unmappable_characters_become_question_marks_not_html_references() {
        let mut diags = Diagnostics::new();
        let bytes = encode(
            "Names.csv",
            "ok\r\nΩmega ✓\r\n",
            output(W1252, false),
            &mut diags,
        );
        assert_eq!(bytes, b"ok\r\n?mega ?\r\n");
        assert_eq!(codes(&diags), vec![Code::EncodeReplaced]);
        let warning = diags.iter().next().unwrap();
        assert_eq!(warning.severity, Severity::Warning);
        assert_eq!(warning.location.file.as_deref(), Some("Names.csv"));
        assert_eq!(warning.location.line, Some(2));
        let change = warning.change.as_ref().unwrap();
        assert_eq!(change.before, "Ωmega ✓");
        assert_eq!(change.after, "?mega ?");
        assert!(
            warning.message.contains("\"Ω\" became \"?\""),
            "{}",
            warning.message
        );
    }

    #[test]
    fn one_warning_per_affected_line() {
        let mut diags = Diagnostics::new();
        let text = "Ω Ω Ω\nplain\nλ\n";
        encode("a.csv", text, output(W1252, false), &mut diags);
        let lines: Vec<_> = diags.iter().map(|d| d.location.line).collect();
        assert_eq!(lines, vec![Some(1), Some(3)]);
        // Repeated characters on a line are listed once.
        let first = diags.iter().next().unwrap();
        assert_eq!(first.message.matches('Ω').count(), 1, "{}", first.message);
    }

    #[test]
    fn transliteration_replaces_common_characters() {
        // ISO-8859-2 has neither the curly quotes, dashes, ellipsis, nor Spanish ñ.
        let latin2 = TextEncoding::from_label("iso-8859-2").unwrap();
        let text = "Peña “Ünder” – 9\u{2003}am… ß ‘x’ €5";
        let fitted = fit_to_encoding(text, latin2).unwrap();
        assert_eq!(fitted, "Pena \"Ünder\" - 9 am... ß 'x' EUR5");
    }

    #[test]
    fn transliteration_for_windows_1252() {
        let fitted = fit_to_encoding("Łódź Dvořák Šárka Ωhm", W1252).unwrap();
        // Letters Windows-1252 has (ó, á, Š) are kept; the rest lose their accents.
        assert_eq!(fitted, "Lódz Dvorák Šárka ?hm");
        // NBSP is in 1252 so it is kept; an em space is not.
        assert_eq!(fit_to_encoding("a\u{A0}b", W1252), None);
        assert_eq!(fit_to_encoding("a\u{2003}b", W1252).unwrap(), "a b");
    }

    #[test]
    fn invisible_characters_and_combining_accents_are_removed() {
        let fitted = fit_to_encoding("e\u{301}\u{200B}x", W1252).unwrap();
        assert_eq!(fitted, "ex");
        let mut diags = Diagnostics::new();
        let bytes = encode("a", "e\u{301}x", output(W1252, false), &mut diags);
        assert_eq!(bytes, b"ex");
        assert!(diags.iter().next().unwrap().message.contains("removed"));
    }

    #[test]
    fn fit_to_encoding_returns_none_when_nothing_changes() {
        assert_eq!(fit_to_encoding("Café ñ €", W1252), None);
        assert_eq!(fit_to_encoding("plain", W1252), None);
        assert_eq!(fit_to_encoding("", W1252), None);
        // Unicode encodings can hold anything.
        assert_eq!(fit_to_encoding("Ω😀", TextEncoding::UTF_8), None);
        assert_eq!(fit_to_encoding("Ω😀", TextEncoding::UTF_16LE), None);
    }

    #[test]
    fn unmappable_emoji_is_one_question_mark() {
        assert_eq!(fit_to_encoding("a😀b", W1252).unwrap(), "a?b");
    }

    #[test]
    fn multibyte_legacy_encodings_encode_without_html_references() {
        let gbk = TextEncoding::from_label("gbk").unwrap();
        let mut diags = Diagnostics::new();
        let bytes = encode("a", "你好 Ω😀", output(gbk, false), &mut diags);
        assert!(!bytes.windows(2).any(|w| w == b"&#"));
        let decoded = decode("a", &bytes, gbk, Some(gbk), &mut diags).unwrap();
        assert!(decoded.text.starts_with("你好 "), "{}", decoded.text);
    }

    #[test]
    fn line_endings_are_preserved() {
        let mut diags = Diagnostics::new();
        let bytes = encode("a", "a\r\nb\nc", output(W1252, false), &mut diags);
        assert_eq!(bytes, b"a\r\nb\nc");
    }

    #[test]
    fn encoding_labels_and_display() {
        assert_eq!(
            TextEncoding::from_label(" UTF8 "),
            Some(TextEncoding::UTF_8)
        );
        assert_eq!(TextEncoding::from_label("latin1"), Some(W1252));
        assert_eq!(TextEncoding::from_label("no-such-encoding"), None);
        assert_eq!(W1252.to_string(), "windows-1252");
    }

    #[test]
    fn decode_never_panics_on_short_or_odd_input() {
        // Odd-length UTF-16, lone BOMs, truncated multibyte sequences.
        for bytes in [
            &[0xFF][..],
            &[0xFF, 0xFE],
            &[0xFF, 0xFE, 0x41],
            &[0xFE, 0xFF, 0x00],
            &[0xEF, 0xBB],
            &[0xEF, 0xBB, 0xBF],
            &[0xE2, 0x82],
        ] {
            let _ = decode_default(bytes);
        }
    }
}
