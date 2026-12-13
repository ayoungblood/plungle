//! User-facing problem reports.
//!
//! Every problem plungle finds is returned as a [`Diagnostic`] instead of being printed or causing
//! a panic. Front-ends decide how to show them. Each diagnostic has a stable [`Code`] that is
//! documented in `docs/diagnostics.md` (a test keeps that file in sync with [`Code::ALL`]).

use std::fmt;

use serde::{Deserialize, Serialize};

/// How serious a diagnostic is. Ordered from least to most serious.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Worth knowing; no action needed.
    Info,
    /// The operation completed, but the result differs from the input or is probably wrong.
    Warning,
    /// An item or the whole operation could not be completed.
    Error,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Severity::Info => "info",
            Severity::Warning => "warning",
            Severity::Error => "error",
        })
    }
}

/// Declares the [`Code`] enum with, for each code, its stable identifier, severity, and a short
/// title. Identifiers are never reused or renumbered once released.
///
/// Prefixes: `F` files/packages, `T` text encoding, `P` reading CPS input, `S` shared format
/// (plungle JSON), `B` bandplan, `V` validation, `C` conversion/generation, `E` editing,
/// `Q` selection (filtering), `M` merging, `I` internal.
macro_rules! codes {
    ($($(#[$doc:meta])* $variant:ident = ($id:literal, $severity:ident, $title:literal),)*) => {
        /// Stable identifier of a kind of problem. See `docs/diagnostics.md`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Code {
            $($(#[$doc])* $variant,)*
        }

        impl Code {
            /// Every code, in declaration order.
            pub const ALL: &'static [Code] = &[$(Code::$variant,)*];

            /// The stable identifier, e.g. `"P0101"`.
            pub fn id(self) -> &'static str {
                match self { $(Code::$variant => $id,)* }
            }

            /// The default severity of diagnostics with this code. A driver may lower it for a
            /// less important case (e.g. an optional file missing); never raise it.
            pub fn severity(self) -> Severity {
                match self { $(Code::$variant => Severity::$severity,)* }
            }

            /// A short title for documentation and grouping.
            pub fn title(self) -> &'static str {
                match self { $(Code::$variant => $title,)* }
            }

            /// Looks up a code by its identifier.
            pub fn from_id(id: &str) -> Option<Code> {
                match id { $($id => Some(Code::$variant),)* _ => None }
            }
        }
    };
}

codes! {
    // --- F: files and packages ---------------------------------------------------------------
    /// The input contains no files.
    EmptyInput = ("F0001", Error, "No input files"),
    /// A file the driver needs is not in the package.
    MissingFile = ("F0002", Error, "Required file missing"),
    /// A file in the package is not used by the driver.
    UnusedFile = ("F0003", Info, "File not used"),
    /// A zip archive could not be read.
    BadZip = ("F0004", Error, "Unreadable zip archive"),
    /// A zip entry was skipped because its path is unsafe (absolute or contains `..`).
    UnsafeZipPath = ("F0005", Warning, "Unsafe path in zip skipped"),
    /// The zip archive is too large to unpack safely.
    ZipTooLarge = ("F0006", Error, "Zip archive too large"),
    /// Two files in the package have the same name (ignoring case).
    DuplicateFile = ("F0007", Warning, "Duplicate file name"),
    /// A zip archive could not be written.
    ZipWriteFailed = ("F0008", Error, "Could not write zip archive"),

    // --- T: text encoding --------------------------------------------------------------------
    /// The encoding a file was read with (shown so the user can check it).
    EncodingDetected = ("T0001", Info, "Text encoding detected"),
    /// Bytes that are not valid in the encoding were replaced with U+FFFD.
    DecodeReplaced = ("T0002", Warning, "Invalid characters replaced while reading"),
    /// The file looks like binary data, not text.
    NotText = ("T0003", Error, "File is not text"),
    /// Characters the target encoding cannot represent were transliterated or replaced.
    EncodeReplaced = ("T0004", Warning, "Characters replaced while writing"),
    /// An encoding name given by the user is not known.
    UnknownEncoding = ("T0005", Error, "Unknown encoding name"),

    // --- P: reading CPS input ----------------------------------------------------------------
    /// The CSV structure is broken (unterminated quote, wrong field count, ...).
    CsvMalformed = ("P0001", Error, "Malformed CSV"),
    /// A column the driver needs is missing from the header row.
    MissingColumn = ("P0002", Error, "Required column missing"),
    /// A column in the header is not known to the driver; its values are kept as extras.
    UnknownColumn = ("P0003", Info, "Unknown column"),
    /// A field value could not be understood; a default was used instead.
    InvalidValue = ("P0004", Warning, "Invalid value replaced with default"),
    /// A whole record could not be read and was skipped.
    RecordSkipped = ("P0005", Error, "Record skipped"),
    /// A reference (to a channel, talkgroup, list, ...) names an item that doesn't exist.
    UnresolvedReference = ("P0006", Warning, "Reference to unknown item"),
    /// The package does not look like the selected driver's format.
    WrongFormat = ("P0007", Error, "Input does not match the selected format"),
    /// A feature in the input is not supported by plungle yet and was ignored.
    UnsupportedFeature = ("P0008", Warning, "Unsupported feature ignored"),
    /// Two items of the same kind have the same name; references to the name are ambiguous.
    AmbiguousName = ("P0009", Warning, "Duplicate name"),

    // --- S: shared format (plungle JSON) -----------------------------------------------------
    /// The plungle JSON file could not be parsed.
    JsonInvalid = ("S0001", Error, "Invalid plungle JSON"),
    /// The file was written by a newer plungle and cannot be read.
    FormatTooNew = ("S0002", Error, "Shared format version too new"),
    /// The file was written by an older plungle and was upgraded on read.
    FormatMigrated = ("S0003", Info, "Shared format upgraded"),
    /// Two items of the same kind have the same id.
    DuplicateId = ("S0004", Error, "Duplicate id"),
    /// An id was generated or changed to make it unique.
    IdAssigned = ("S0005", Info, "Id assigned"),
    /// A field name in plungle JSON is not known (misspelled, or belongs to another mode); it
    /// was ignored.
    UnknownField = ("S0006", Error, "Unknown field ignored"),

    // --- B: bandplan -------------------------------------------------------------------------
    /// The bandplan file could not be parsed.
    BandplanInvalid = ("B0001", Error, "Invalid bandplan"),
    /// A band's range is empty or inverted.
    BandRangeInvalid = ("B0002", Error, "Invalid band range"),
    /// Two bands overlap.
    BandOverlap = ("B0003", Warning, "Overlapping bands"),
    /// The bandplan in use (shown with validation results).
    BandplanInUse = ("B0004", Info, "Bandplan in use"),
    /// The bandplan file was written by a newer plungle.
    BandplanTooNew = ("B0005", Error, "Bandplan version too new"),

    // --- V: validation -----------------------------------------------------------------------
    /// The codeplug has no channels.
    NoChannels = ("V0001", Error, "No channels"),
    /// An item has an empty name.
    EmptyName = ("V0002", Error, "Empty name"),
    /// Two items of the same kind have the same name.
    DuplicateName = ("V0003", Warning, "Duplicate name"),
    /// The transmit frequency is not in any known band.
    TxOutsideBands = ("V0101", Warning, "Transmit frequency outside known bands"),
    /// The receive frequency is not in any known band.
    RxOutsideBands = ("V0102", Info, "Receive frequency outside known bands"),
    /// Transmit and receive are in different bands.
    Crossband = ("V0103", Info, "Crossband channel"),
    /// The repeater offset is not one of the band's usual offsets.
    UnusualOffset = ("V0104", Warning, "Unusual repeater offset"),
    /// The channel transmits outside amateur bands.
    TxNotAmateur = ("V0105", Warning, "Transmit outside amateur bands"),
    /// A list (zone, scan list, talkgroup list) is empty.
    EmptyList = ("V0201", Info, "Empty list"),
    /// A reference points to an item that does not exist.
    DanglingReference = ("V0202", Error, "Reference to missing item"),
    /// A mode the target radio does not support.
    ModeUnsupported = ("V0301", Error, "Mode not supported by target"),
    /// A frequency outside the target radio's range.
    FrequencyUnsupported = ("V0302", Error, "Frequency not supported by target"),
    /// More items than the target radio allows.
    CountExceeded = ("V0303", Error, "Too many items for target"),
    /// A name longer than the target radio allows.
    NameTooLong = ("V0304", Warning, "Name too long for target"),
    /// A list with more members than the target radio allows.
    ListTooLong = ("V0305", Error, "List too long for target"),

    // --- C: conversion and generation --------------------------------------------------------
    /// A value was changed to fit the target (see the change field).
    ValueChanged = ("C0001", Warning, "Value changed for target"),
    /// A name was shortened to fit the target.
    NameTruncated = ("C0002", Warning, "Name shortened"),
    /// A name was changed to make it unique on the target.
    NameRenamed = ("C0003", Warning, "Name made unique"),
    /// An item was left out of the output.
    ItemDropped = ("C0004", Error, "Item left out"),
    /// A reference was removed because its target was left out.
    ReferenceDropped = ("C0005", Warning, "Reference removed"),
    /// Data the target format cannot store was not written.
    DataNotWritten = ("C0006", Info, "Data not written"),
    /// A value was set to the target's default because the source had none.
    DefaultApplied = ("C0007", Info, "Target default used"),

    // --- E: editing (the codeplug editor, `edit` module) --------------------------------------
    /// A value typed into the editor could not be understood; nothing was changed.
    InvalidEdit = ("E0001", Error, "Value not accepted"),
    /// An edit names an item, field, or kind that does not exist (or cannot be edited).
    UnknownTarget = ("E0002", Error, "Unknown item or field"),
    /// A field does not apply to an item (for example color code on an FM channel); skipped.
    FieldNotApplicable = ("E0003", Warning, "Field does not apply"),
    /// Deleting items removed references to them from other items.
    ReferencesRemoved = ("E0004", Warning, "References removed"),
    /// Changing a channel's mode dropped settings that only exist in the old mode.
    ValuesDropped = ("E0005", Warning, "Settings dropped by mode change"),
    /// Driver-specific data of a channel was cleared because its mode changed.
    ExtrasCleared = ("E0006", Warning, "Driver-specific data cleared"),
    /// Items were not added to a list because they are already in it.
    AlreadyMember = ("E0007", Info, "Already a member"),
    /// Changing a channel's receive frequency moved its transmit frequency by the same amount.
    TxMoved = ("E0008", Warning, "TX moved with RX"),
    /// Find and replace changed an item's name.
    Renamed = ("E0009", Info, "Item renamed"),

    // --- Q: selection (`select` module) --------------------------------------------------------
    /// A selection names a field the item kind does not have.
    UnknownSelectField = ("Q0001", Error, "Unknown field in selection"),
    /// A selection uses an operator the field's type does not support.
    OperatorNotAllowed = ("Q0002", Error, "Operator does not fit the field"),
    /// A selection's value is missing or cannot be understood for the field.
    BadSelectValue = ("Q0003", Error, "Value missing or not understood"),
    /// A selection names a band that is not in the bandplan.
    UnknownBand = ("Q0004", Error, "Unknown band in selection"),
    /// A criterion cannot be used for the kind of item being selected.
    CriterionNotForKind = ("Q0005", Error, "Criterion does not fit this kind of item"),
    /// A selection names a zone or list that does not exist.
    UnknownGroup = ("Q0006", Error, "Unknown zone or list in selection"),
    /// A position range is empty or starts before 1.
    InvalidPosition = ("Q0007", Error, "Invalid position range"),
    /// Keeping a selection removed references to the items that were left out.
    SelectionReferencesRemoved = ("Q0008", Warning, "References removed by selection"),
    /// How many items a selection kept.
    SelectionKept = ("Q0009", Info, "Items left out by selection"),

    // --- M: merging (`merge` module) -----------------------------------------------------------
    /// An incoming item is identical to an existing one and was merged into it.
    IdenticalMerged = ("M0001", Info, "Identical item merged"),
    /// An incoming item conflicted with an existing one; the existing one was kept.
    ExistingKept = ("M0002", Warning, "Incoming item skipped"),
    /// An incoming item conflicted with an existing one; both were kept, the new one renamed.
    BothKept = ("M0003", Info, "Incoming item renamed"),
    /// An incoming item conflicted with an existing one and replaced it.
    ExistingReplaced = ("M0004", Warning, "Existing item replaced"),
    /// An incoming zone or list was combined with the existing one of the same name.
    ListsCombined = ("M0005", Info, "Lists combined"),
    /// "Combine" was asked for an item that is not a zone or list; the existing item was kept.
    CombineNotApplicable = ("M0006", Warning, "Cannot combine this kind of item"),
    /// A reference in the incoming codeplug pointed at a missing item and was removed.
    MergeReferenceDropped = ("M0007", Warning, "Reference removed while merging"),
    /// The incoming codeplug's driver-specific settings were not merged.
    MergeExtrasDropped = ("M0008", Info, "Driver-specific settings not merged"),
    /// A conflict resolution names an item that is not in the incoming codeplug.
    MergeUnknownItem = ("M0009", Warning, "Resolution for an unknown item ignored"),
    /// An added item now refers to an existing item that differs from the one it was made for.
    MergeReferenceRedirected = ("M0010", Warning, "Reference points to the existing item"),

    // --- I: internal -------------------------------------------------------------------------
    /// A bug in plungle. Please report it.
    Internal = ("I0001", Error, "Internal error"),
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

impl Serialize for Code {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for Code {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        Code::from_id(&id).ok_or_else(|| serde::de::Error::custom(format!("unknown code {id}")))
    }
}

/// The kind of codeplug item a diagnostic refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Channel,
    Zone,
    ScanList,
    Talkgroup,
    TalkgroupList,
    RadioId,
    Band,
}

impl ItemKind {
    /// The word used in messages ("channel", "talkgroup list", ...).
    pub fn noun(self) -> &'static str {
        match self {
            ItemKind::Channel => "channel",
            ItemKind::Zone => "zone",
            ItemKind::ScanList => "scan list",
            ItemKind::Talkgroup => "talkgroup",
            ItemKind::TalkgroupList => "talkgroup list",
            ItemKind::RadioId => "radio ID",
            ItemKind::Band => "band",
        }
    }
}

/// A codeplug item, identified for the user by kind and name and for tools by id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemRef {
    pub kind: ItemKind,
    pub id: String,
    pub name: String,
}

/// Where a problem is. All parts are optional; fill in as many as are known.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Location {
    /// Input or output file name, as it appears in the package.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// 1-based line number in the file (for CSV: the line where the record starts).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
    /// Column name as it appears in the file's header row.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// The codeplug item concerned.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<ItemRef>,
    /// The item's field concerned (model field name, e.g. "power").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
}

impl Location {
    pub fn is_empty(&self) -> bool {
        self == &Location::default()
    }
}

impl fmt::Display for Location {
    /// Formats like `Channels.csv:12 [Rx Frequency] channel "Local 2m" (power)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts: Vec<String> = Vec::new();
        match (&self.file, self.line) {
            (Some(file), Some(line)) => parts.push(format!("{file}:{line}")),
            (Some(file), None) => parts.push(file.clone()),
            (None, Some(line)) => parts.push(format!("line {line}")),
            (None, None) => {}
        }
        if let Some(column) = &self.column {
            parts.push(format!("[{column}]"));
        }
        if let Some(item) = &self.item {
            parts.push(format!("{} \"{}\"", item.kind.noun(), item.name));
        }
        if let Some(field) = &self.field {
            parts.push(format!("({field})"));
        }
        f.write_str(&parts.join(" "))
    }
}

/// A before/after record of a value plungle changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub before: String,
    pub after: String,
}

/// One problem or notice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub code: Code,
    pub severity: Severity,
    /// Plain-language description, written for a radio operator.
    pub message: String,
    #[serde(default, skip_serializing_if = "Location::is_empty")]
    pub location: Location,
    /// What the user can do about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    /// For changed values: before and after.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change: Option<Change>,
}

impl Diagnostic {
    /// Creates a diagnostic with the code's severity and no location.
    pub fn new(code: Code, message: impl Into<String>) -> Self {
        Diagnostic {
            code,
            severity: code.severity(),
            message: message.into(),
            location: Location::default(),
            help: None,
            change: None,
        }
    }

    pub fn file(mut self, file: impl Into<String>) -> Self {
        self.location.file = Some(file.into());
        self
    }

    pub fn line(mut self, line: u64) -> Self {
        self.location.line = Some(line);
        self
    }

    pub fn column(mut self, column: impl Into<String>) -> Self {
        self.location.column = Some(column.into());
        self
    }

    pub fn item(mut self, kind: ItemKind, id: impl Into<String>, name: impl Into<String>) -> Self {
        self.location.item = Some(ItemRef {
            kind,
            id: id.into(),
            name: name.into(),
        });
        self
    }

    pub fn field(mut self, field: impl Into<String>) -> Self {
        self.location.field = Some(field.into());
        self
    }

    pub fn help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }

    pub fn change(mut self, before: impl Into<String>, after: impl Into<String>) -> Self {
        self.change = Some(Change {
            before: before.into(),
            after: after.into(),
        });
        self
    }
}

impl fmt::Display for Diagnostic {
    /// One-line form: `warning[P0004] Channels.csv:3 [Power]: message (before → after)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}[{}]", self.severity, self.code)?;
        if !self.location.is_empty() {
            write!(f, " {}", self.location)?;
        }
        write!(f, ": {}", self.message)?;
        if let Some(change) = &self.change {
            write!(f, " ({} → {})", change.before, change.after)?;
        }
        Ok(())
    }
}

/// A collection of diagnostics, in the order they were found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Diagnostics(Vec<Diagnostic>);

impl Diagnostics {
    pub fn new() -> Self {
        Diagnostics(Vec::new())
    }

    pub fn push(&mut self, diagnostic: Diagnostic) {
        self.0.push(diagnostic);
    }

    pub fn extend(&mut self, other: Diagnostics) {
        self.0.extend(other.0);
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Diagnostic> {
        self.0.iter()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn count(&self, severity: Severity) -> usize {
        self.0.iter().filter(|d| d.severity == severity).count()
    }

    pub fn has_errors(&self) -> bool {
        self.0.iter().any(|d| d.severity == Severity::Error)
    }

    /// The most serious severity present, if any.
    pub fn max_severity(&self) -> Option<Severity> {
        self.0.iter().map(|d| d.severity).max()
    }

    pub fn into_vec(self) -> Vec<Diagnostic> {
        self.0
    }
}

impl IntoIterator for Diagnostics {
    type Item = Diagnostic;
    type IntoIter = std::vec::IntoIter<Diagnostic>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a> IntoIterator for &'a Diagnostics {
    type Item = &'a Diagnostic;
    type IntoIter = std::slice::Iter<'a, Diagnostic>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl From<Vec<Diagnostic>> for Diagnostics {
    fn from(v: Vec<Diagnostic>) -> Self {
        Diagnostics(v)
    }
}

/// An error that stops an operation. It carries the diagnostic explaining why (boxed to keep
/// `Result`s small); the operation's other diagnostics are returned alongside it in [`Outcome`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct Fatal(pub Box<Diagnostic>);

impl From<Diagnostic> for Fatal {
    fn from(d: Diagnostic) -> Self {
        Fatal(Box::new(d))
    }
}

/// The result of a high-level operation: the value (if the operation got far enough to produce
/// one, possibly partial) plus every diagnostic, including the fatal one if it failed.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Outcome<T> {
    pub value: Option<T>,
    pub diagnostics: Diagnostics,
}

impl<T> Outcome<T> {
    /// Builds an outcome from a fallible step and the diagnostics collected so far.
    pub fn from_result(result: Result<T, Fatal>, mut diagnostics: Diagnostics) -> Self {
        match result {
            Ok(value) => Outcome {
                value: Some(value),
                diagnostics,
            },
            Err(Fatal(d)) => {
                diagnostics.push(*d);
                Outcome {
                    value: None,
                    diagnostics,
                }
            }
        }
    }

    pub fn has_errors(&self) -> bool {
        self.diagnostics.has_errors()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn code_ids_are_unique_and_well_formed() {
        let mut seen = HashSet::new();
        for code in Code::ALL {
            let id = code.id();
            assert!(seen.insert(id), "duplicate code id {id}");
            assert_eq!(id.len(), 5, "{id}");
            assert!("FTPSBVCEQMI".contains(&id[..1]), "{id}");
            assert!(id[1..].chars().all(|c| c.is_ascii_digit()), "{id}");
            assert_eq!(Code::from_id(id), Some(*code));
        }
    }

    #[test]
    fn display_is_one_line_with_location_and_change() {
        let d = Diagnostic::new(Code::InvalidValue, "power \"9000\" is not a known level")
            .file("Channels.csv")
            .line(3)
            .column("Power")
            .change("9000", "default");
        assert_eq!(
            d.to_string(),
            "warning[P0004] Channels.csv:3 [Power]: power \"9000\" is not a known level (9000 → default)"
        );
    }

    #[test]
    fn diagnostic_round_trips_through_json() {
        let d = Diagnostic::new(Code::NameTruncated, "name shortened")
            .item(ItemKind::Channel, "local-2m", "Local 2m simplex")
            .change("Local 2m simplex", "Local 2m simpl");
        let json = serde_json::to_string(&d).unwrap();
        assert!(json.contains("\"code\":\"C0002\""));
        let back: Diagnostic = serde_json::from_str(&json).unwrap();
        assert_eq!(back, d);
    }

    #[test]
    fn diagnostics_md_documents_every_code() {
        let docs = include_str!("../../../docs/diagnostics.md");
        for code in Code::ALL {
            assert!(
                docs.contains(&format!("### {}", code.id())),
                "docs/diagnostics.md is missing a section for {} ({})",
                code.id(),
                code.title()
            );
        }
    }
}
