//! CSV helpers for drivers whose CPS exports one CSV file per table.
//!
//! Reading: [`read_table`] turns decoded text into a [`Table`] (header row plus records, each
//! with the line it started on) and reports structural problems as diagnostics. Drivers then look
//! columns up by header *name* ([`Table::find`]), never by position, because CPS versions add and
//! reorder columns. Writing: [`format_record`] quotes a field only when it has to.
//!
//! Nothing here knows about any particular CPS.

use crate::diagnostics::{Code, Diagnostic, Diagnostics, Severity};

/// One data row of a CSV file.
#[derive(Debug, Clone)]
pub struct Record {
    /// 1-based line number in the file where the record starts.
    pub line: u64,
    fields: Vec<String>,
}

impl Record {
    /// The field at `index`, or "" if the row is shorter than the header (spreadsheets often drop
    /// trailing empty cells).
    pub fn field(&self, index: usize) -> &str {
        self.fields.get(index).map_or("", String::as_str)
    }

    /// All fields of the row, as read (no padding to the header width).
    pub fn fields(&self) -> &[String] {
        &self.fields
    }
}

/// A CSV file: the header row and the data records.
#[derive(Debug, Clone)]
pub struct Table {
    /// The file's path in the package, for diagnostics.
    pub file: String,
    /// The delimiter the file uses (`,` or `;`), sniffed from the header row.
    pub delimiter: u8,
    header: Vec<String>,
    pub records: Vec<Record>,
}

impl Table {
    pub fn header(&self) -> &[String] {
        &self.header
    }

    /// Index of the column called `name`. Compares ignoring case and surrounding spaces, but
    /// otherwise exactly: the CPS's irregular spellings ("Rx Frequency" vs "RX Tone") are part of
    /// the format.
    pub fn find(&self, name: &str) -> Option<usize> {
        self.header.iter().position(|h| same_name(h, name))
    }

    /// Whether the file uses a decimal comma, which goes with a `;` delimiter (a Windows locale
    /// setting). Drivers use it to accept "146,52000".
    pub fn decimal_comma(&self) -> bool {
        self.delimiter == b';'
    }
}

/// Whether two column names are the same, ignoring case and surrounding spaces.
pub fn same_name(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// Guesses the delimiter from the first line: `;` if it has more semicolons than commas (some
/// CPS versions follow the Windows list separator of the user's locale), else `,`.
pub fn sniff_delimiter(text: &str) -> u8 {
    let first_line = text.lines().next().unwrap_or("");
    let commas = first_line.matches(',').count();
    let semicolons = first_line.matches(';').count();
    if semicolons > commas { b';' } else { b',' }
}

/// Splits `text` into a header and records. Blank lines and rows with only empty cells are
/// skipped; a row with more non-empty cells than the header has columns is skipped with a
/// [`Code::CsvMalformed`] error (usually an unquoted delimiter inside a name, which would shift
/// every later column). Returns `None`, after reporting why, if the file has no header row.
///
/// Every record is exactly one physical line. The CPS never quotes fields, so quotes are only
/// honoured where they are well formed (see [`split_line`]); a stray quote can therefore never
/// swallow the lines after it.
pub fn read_table(file: &str, text: &str, diags: &mut Diagnostics) -> Option<Table> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let delimiter = sniff_delimiter(text);
    // Line breaks: "\r\n", "\n" or a lone "\r" (old Mac files), all counted as one line break.
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");

    let mut header: Option<Vec<String>> = None;
    let mut records = Vec::new();
    for (index, line_text) in normalized.split('\n').enumerate() {
        if line_text.trim().is_empty() {
            continue;
        }
        let line = index as u64 + 1;
        let mut fields = split_line(line_text, char::from(delimiter));
        let Some(header_fields) = &header else {
            header = Some(fields);
            continue;
        };
        if fields.iter().all(|f| f.trim().is_empty()) {
            continue;
        }
        if fields.len() > header_fields.len() {
            let extra = fields.split_off(header_fields.len());
            if extra.iter().any(|f| !f.trim().is_empty()) {
                diags.push(
                    Diagnostic::new(
                        Code::CsvMalformed,
                        format!(
                            "this row has {} values but the header has {} columns; the row was skipped",
                            header_fields.len() + extra.len(),
                            header_fields.len()
                        ),
                    )
                    .file(file)
                    .line(line)
                    .help(
                        "A name containing a comma (or semicolon) shifts the other columns. \
                         Remove the delimiter from the name or quote the value.",
                    ),
                );
                continue;
            }
        }
        records.push(Record { line, fields });
    }

    let Some(header) = header else {
        diags.push(
            Diagnostic::new(Code::CsvMalformed, "the file is empty (no header row)")
                .file(file)
                .help("Export the file again from the CPS."),
        );
        return None;
    };
    Some(Table {
        file: file.to_string(),
        delimiter,
        header,
        records,
    })
}

/// Splits one line into fields. A field wrapped in quotes (`"a, b"`, with `""` for a quote) is
/// unquoted, but only if the closing quote is followed by the delimiter or the end of the line.
/// Any other quote is ordinary text: `"Net" VHF` and a lone `"Home` stay as they are, so no
/// text is lost and an unclosed quote cannot run over into the next line.
fn split_line(line: &str, delimiter: char) -> Vec<String> {
    let chars: Vec<char> = line.chars().collect();
    let mut fields = Vec::new();
    let mut start = 0;
    loop {
        let (field, next) = read_field(&chars, start, delimiter);
        fields.push(field);
        match next {
            Some(position) => start = position,
            None => return fields,
        }
    }
}

/// One field starting at `start`: its text, and where the next field starts (`None` at the end
/// of the line).
fn read_field(chars: &[char], start: usize, delimiter: char) -> (String, Option<usize>) {
    if chars.get(start) == Some(&'"')
        && let Some(quoted) = read_quoted(chars, start, delimiter)
    {
        return quoted;
    }
    let mut end = start;
    while chars.get(end).is_some_and(|c| *c != delimiter) {
        end += 1;
    }
    let text: String = chars.get(start..end).unwrap_or_default().iter().collect();
    let next = chars.get(end).map(|_| end + 1);
    (text, next)
}

/// A well-formed quoted field, or `None` if it is not closed or not followed by a delimiter.
fn read_quoted(chars: &[char], start: usize, delimiter: char) -> Option<(String, Option<usize>)> {
    let mut text = String::new();
    let mut i = start + 1;
    loop {
        match chars.get(i)? {
            '"' if chars.get(i + 1) == Some(&'"') => {
                text.push('"');
                i += 2;
            }
            '"' => {
                i += 1;
                break;
            }
            c => {
                text.push(*c);
                i += 1;
            }
        }
    }
    match chars.get(i) {
        None => Some((text, None)),
        Some(c) if *c == delimiter => Some((text, Some(i + 1))),
        Some(_) => None,
    }
}

/// A copy of `diagnostic` with a different severity. Used where the usual severity of a code
/// does not fit (an optional column missing is information, not an error).
pub fn with_severity(mut diagnostic: Diagnostic, severity: Severity) -> Diagnostic {
    diagnostic.severity = severity;
    diagnostic
}

/// Reports every column in `required` that is missing from the header (one
/// [`Code::MissingColumn`] error each). Returns true if all are present.
pub fn require_columns(table: &Table, required: &[&str], diags: &mut Diagnostics) -> bool {
    let mut all_present = true;
    for name in required {
        if table.find(name).is_none() {
            all_present = false;
            diags.push(
                Diagnostic::new(
                    Code::MissingColumn,
                    format!("{} has no \"{name}\" column, so its rows cannot be read", table.file),
                )
                .file(&table.file)
                .line(1)
                .column(*name)
                .help("Check that this is a file exported by the CPS and that its header row was not edited."),
            );
        }
    }
    all_present
}

/// Reports, in one info diagnostic, which of the `optional` columns are missing from the header
/// (older CPS versions have fewer columns); `defaults` says what is used instead.
pub fn report_missing_optional(
    table: &Table,
    optional: &[&str],
    defaults: &str,
    diags: &mut Diagnostics,
) {
    let missing: Vec<&str> = optional
        .iter()
        .copied()
        .filter(|name| table.find(name).is_none())
        .collect();
    if missing.is_empty() {
        return;
    }
    let list = missing
        .iter()
        .map(|m| format!("\"{m}\""))
        .collect::<Vec<_>>()
        .join(", ");
    diags.push(with_severity(
        Diagnostic::new(
            Code::MissingColumn,
            format!(
                "{} has no {list} column{}; {defaults}",
                table.file,
                if missing.len() == 1 { "" } else { "s" }
            ),
        )
        .file(&table.file)
        .line(1)
        .help("This is normal for an older CPS version; export again with the current CPS to include them."),
        Severity::Info,
    ));
}

/// Reports every header column for which `is_known` is false ([`Code::UnknownColumn`], info).
/// `kept_for` names the CPS whose output keeps the values (e.g. "OpenGD77").
pub fn report_unknown_columns(
    table: &Table,
    is_known: impl Fn(&str) -> bool,
    kept_for: &str,
    diags: &mut Diagnostics,
) {
    for name in table.header() {
        if !name.trim().is_empty() && !is_known(name) {
            diags.push(
                Diagnostic::new(
                    Code::UnknownColumn,
                    format!(
                        "{} has a column \"{}\" that plungle does not know; its values are kept for {kept_for} output only",
                        table.file,
                        name.trim()
                    ),
                )
                .file(&table.file)
                .line(1)
                .column(name.trim()),
            );
        }
    }
}

/// One CSV line (without terminator). A field is quoted only if it contains the delimiter, a
/// quote, or a line break; quotes inside are doubled.
pub fn format_record(fields: &[String], delimiter: char) -> String {
    let mut line = String::new();
    for (i, field) in fields.iter().enumerate() {
        if i > 0 {
            line.push(delimiter);
        }
        if field.contains([delimiter, '"', '\r', '\n']) {
            line.push('"');
            line.push_str(&field.replace('"', "\"\""));
            line.push('"');
        } else {
            line.push_str(field);
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_delimiter_from_header() {
        assert_eq!(sniff_delimiter("a,b,c\n1,2,3"), b',');
        assert_eq!(sniff_delimiter("a;b;c\n1,5;2;3"), b';');
        assert_eq!(sniff_delimiter(""), b',');
    }

    #[test]
    fn reads_records_with_lines_and_skips_blank_rows() {
        let mut diags = Diagnostics::new();
        let text = "A,B\n1,2\n\n,\n3,4\n";
        let table = read_table("x.csv", text, &mut diags).unwrap();
        assert!(diags.is_empty());
        assert_eq!(table.records.len(), 2);
        assert_eq!(table.records[1].line, 5);
        assert_eq!(table.find("b"), Some(1));
        assert_eq!(table.records[0].field(7), "");
    }

    #[test]
    fn long_rows_are_skipped_unless_extra_cells_are_empty() {
        let mut diags = Diagnostics::new();
        let table = read_table("x.csv", "A,B\n1,2,3\n4,5,\n", &mut diags).unwrap();
        assert_eq!(table.records.len(), 1);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags.iter().next().unwrap().code, Code::CsvMalformed);
    }

    #[test]
    fn stray_quotes_stay_text_and_never_span_lines() {
        let mut diags = Diagnostics::new();
        let text = "A,B\n\"Net\" VHF,1\n\"Open, x,2\n\"Fine, ok\",3\nlast,4\n";
        let table = read_table("x.csv", text, &mut diags).unwrap();
        // Line 3 has an unclosed quote: its comma splits the field, so the row has three values
        // and is skipped on its own; the lines after it are unaffected.
        assert_eq!(diags.len(), 1);
        assert_eq!(diags.iter().next().unwrap().location.line, Some(3));
        let rows: Vec<(&str, &str)> = table
            .records
            .iter()
            .map(|r| (r.field(0), r.field(1)))
            .collect();
        assert_eq!(
            rows,
            [("\"Net\" VHF", "1"), ("Fine, ok", "3"), ("last", "4")]
        );
    }

    #[test]
    fn empty_file_has_no_table() {
        let mut diags = Diagnostics::new();
        assert!(read_table("x.csv", "", &mut diags).is_none());
        assert_eq!(diags.len(), 1);
    }

    #[test]
    fn quotes_only_when_needed() {
        let fields = vec![
            "plain".to_string(),
            "a,b".to_string(),
            "say \"hi\"".to_string(),
            "\t146.52000".to_string(),
        ];
        assert_eq!(
            format_record(&fields, ','),
            "plain,\"a,b\",\"say \"\"hi\"\"\",\t146.52000"
        );
    }
}
