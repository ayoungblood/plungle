//! Selecting items by criteria (REQUIREMENTS R-FILT-01).
//!
//! A [`Selection`] names one item kind and a [`Criterion`] tree, and serializes to JSON (see
//! `docs/selection.md`). [`evaluate`] turns it into the ids of the matching items in codeplug
//! order; [`keep`] removes everything else. A selection is first *compiled*: every field name,
//! operator, and value is checked and parsed once, so all problems are reported together before
//! any item is looked at, and a selection with a problem selects nothing.
//!
//! Field criteria use the editor's field schema and typed values, so "146.52" and "146.520"
//! are the same frequency and tones compare by value, exactly as when editing.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::bandplan::{Band, Bandplan};
use crate::diagnostics::{Code, Diagnostic, Diagnostics, ItemKind, Outcome};
use crate::edit::{
    Context, Edit, FieldInfo, FieldType, FieldValue, apply_edit, field_infos, find_field,
    item_values, list, parse_value,
};
use crate::model::{Codeplug, Id};

/// Which items of one kind to select.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Selection {
    pub kind: ItemKind,
    #[serde(rename = "match")]
    pub criterion: Criterion,
}

/// One test, or a combination of tests. In JSON each is an object with one key naming it, e.g.
/// `{"band": "70 cm"}` or `{"not": {...}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Criterion {
    /// Every criterion matches (an empty list matches everything).
    All(Vec<Criterion>),
    /// At least one criterion matches (an empty list matches nothing).
    Any(Vec<Criterion>),
    /// The criterion does not match.
    Not(Box<Criterion>),
    /// A test on one field.
    Field(FieldCriterion),
    /// The item's position in the codeplug's list, counting from 1, from `from` to `to`
    /// inclusive.
    Position { from: usize, to: usize },
    /// Channels whose receive frequency is in the bandplan band with this name (ignoring case).
    Band(String),
    /// Channels in a zone or scan list, or talkgroups in a talkgroup list: the one with `id`, or
    /// in any list of that kind when there is no `id`.
    MemberOf {
        kind: ItemKind,
        #[serde(default)]
        id: Option<Id>,
    },
}

/// A test on one field of the selected kind (keys as in the editor, see `fields`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldCriterion {
    pub field: String,
    pub op: Op,
    /// What to compare with, as the user would type it into the editor (not for `empty` and
    /// `not_empty`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// The upper end of `between`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value2: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Is,
    IsNot,
    /// The displayed text contains the value, ignoring case.
    Contains,
    /// The displayed text matches the value as a whole: `*` is any run of characters, `?` one
    /// character, ignoring case.
    Matches,
    Less,
    Greater,
    /// `value` <= field <= `value2`.
    Between,
    Empty,
    NotEmpty,
}

impl Op {
    fn name(self) -> &'static str {
        match self {
            Op::Is => "is",
            Op::IsNot => "is_not",
            Op::Contains => "contains",
            Op::Matches => "matches",
            Op::Less => "less",
            Op::Greater => "greater",
            Op::Between => "between",
            Op::Empty => "empty",
            Op::NotEmpty => "not_empty",
        }
    }
}

// --- field classes -----------------------------------------------------------------------------

/// What a field can be compared with, which decides the operators it allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    /// Compared as text: names, tones, enum choices, references (by the referenced item's name).
    Text,
    /// Compared as a number: frequencies, offsets, power, timeout, squelch, plain numbers, counts.
    Number,
    Bool,
}

impl Class {
    fn of(info: &FieldInfo) -> Class {
        match info.field_type {
            FieldType::Text | FieldType::Tone | FieldType::Enum | FieldType::Reference => {
                Class::Text
            }
            FieldType::Frequency
            | FieldType::Offset
            | FieldType::Power
            | FieldType::Timeout
            | FieldType::Squelch
            | FieldType::Number => Class::Number,
            FieldType::Bool => Class::Bool,
            // Calculated fields: the zones of a channel are text, the others are counts.
            FieldType::Derived if info.key == "zones" => Class::Text,
            FieldType::Derived => Class::Number,
        }
    }

    fn allowed(self) -> &'static [Op] {
        match self {
            Class::Text => &[
                Op::Is,
                Op::IsNot,
                Op::Contains,
                Op::Matches,
                Op::Empty,
                Op::NotEmpty,
            ],
            Class::Number => &[
                Op::Is,
                Op::IsNot,
                Op::Less,
                Op::Greater,
                Op::Between,
                Op::Empty,
                Op::NotEmpty,
            ],
            Class::Bool => &[Op::Is, Op::IsNot, Op::Empty, Op::NotEmpty],
        }
    }
}

/// The number a value is ordered by (hertz for frequencies, milliwatts for power, ...). Values
/// without a number ("default" power, timeout "off") are not ordered: they match no `less`,
/// `greater`, or `between`.
fn number(value: &FieldValue) -> Option<i64> {
    match value {
        FieldValue::Freq(f) => i64::try_from(f.hz()).ok(),
        FieldValue::Offset(hz) => Some(*hz),
        FieldValue::Power(crate::values::Power::Milliwatts(mw)) => Some(i64::from(*mw)),
        FieldValue::Timeout(crate::values::Timeout::Seconds(s)) => Some(i64::from(*s)),
        FieldValue::Squelch(crate::values::Squelch::Percent(p)) => Some(i64::from(*p)),
        FieldValue::Number(n) => Some(i64::from(*n)),
        FieldValue::Count(n) => i64::try_from(*n).ok(),
        _ => None,
    }
}

/// A field with nothing in it. A field that does not apply to the item (`None`, e.g. color code
/// on an FM channel) counts as empty.
fn is_empty(value: Option<&FieldValue>) -> bool {
    match value {
        None => true,
        Some(FieldValue::Text(s) | FieldValue::Names(s)) => s.is_empty(),
        Some(FieldValue::Tone(tone)) => tone.is_none(),
        Some(FieldValue::Ref(id)) => id.is_none(),
        Some(_) => false,
    }
}

// --- compiled selection ------------------------------------------------------------------------

/// The test of one field criterion, with its values already parsed.
#[derive(Debug)]
enum Test {
    Is(FieldValue),
    IsNot(FieldValue),
    /// Lowercase text to look for.
    Contains(String),
    /// Lowercase wildcard pattern.
    Matches(Vec<char>),
    Less(i64),
    Greater(i64),
    Between(i64, i64),
    Empty,
    NotEmpty,
}

/// A checked selection, ready to test items.
enum Compiled<'a> {
    All(Vec<Compiled<'a>>),
    Any(Vec<Compiled<'a>>),
    Not(Box<Compiled<'a>>),
    Field {
        /// Position of the field in the kind's field list (and in the item's values).
        column: usize,
        info: &'static FieldInfo,
        test: Test,
    },
    Position {
        from: usize,
        to: usize,
    },
    /// Bands with the wanted name (a bandplan may split one band over several entries).
    Band(Vec<&'a Band>),
    /// Ids that are in at least one of the chosen groups.
    Members(HashSet<&'a Id>),
}

/// What an item is tested against.
struct Row<'a> {
    /// Position in the codeplug's list, from 0.
    index: usize,
    id: &'a Id,
    values: &'a [Option<FieldValue>],
}

/// What testing needs besides the item.
struct Env<'a> {
    codeplug: &'a Codeplug,
    ctx: &'a Context<'a>,
}

impl Compiled<'_> {
    fn matches(&self, row: &Row, env: &Env) -> bool {
        match self {
            Compiled::All(parts) => parts.iter().all(|p| p.matches(row, env)),
            Compiled::Any(parts) => parts.iter().any(|p| p.matches(row, env)),
            Compiled::Not(part) => !part.matches(row, env),
            Compiled::Field { column, info, test } => {
                let value = row.values.get(*column).and_then(Option::as_ref);
                test.holds(value, info, env.ctx)
            }
            Compiled::Position { from, to } => (*from..=*to).contains(&(row.index + 1)),
            Compiled::Band(bands) => env
                .codeplug
                .channels
                .get(row.index)
                .is_some_and(|c| bands.iter().any(|b| b.contains(c.rx_frequency))),
            Compiled::Members(members) => members.contains(row.id),
        }
    }
}

impl Test {
    fn holds(&self, value: Option<&FieldValue>, info: &FieldInfo, ctx: &Context) -> bool {
        match (self, value) {
            (Test::Empty, v) => is_empty(v),
            (Test::NotEmpty, v) => !is_empty(v),
            // "is not" is the opposite of "is", so it also matches items the field does not
            // apply to; combine it with a mode test to avoid them.
            (Test::IsNot(want), v) => !v.is_some_and(|v| same(v, want)),
            // The remaining tests never match a field that does not apply.
            (_, None) => false,
            (Test::Is(want), Some(v)) => same(v, want),
            (Test::Contains(text), Some(v)) => shown(v, info, ctx).contains(text.as_str()),
            (Test::Matches(pattern), Some(v)) => {
                let text: Vec<char> = shown(v, info, ctx).chars().collect();
                wildcard_match(pattern, &text)
            }
            (Test::Less(n), Some(v)) => number(v).is_some_and(|x| x < *n),
            (Test::Greater(n), Some(v)) => number(v).is_some_and(|x| x > *n),
            (Test::Between(low, high), Some(v)) => {
                number(v).is_some_and(|x| (*low..=*high).contains(&x))
            }
        }
    }
}

/// Typed equality. Text ignores case (like references by name and merge conflicts do).
fn same(a: &FieldValue, b: &FieldValue) -> bool {
    match (a, b) {
        (FieldValue::Text(a) | FieldValue::Names(a), FieldValue::Text(b)) => {
            a.to_lowercase() == b.to_lowercase()
        }
        _ => a == b,
    }
}

/// The lowercase text the grid shows for the value (what `contains` and `matches` test).
fn shown(value: &FieldValue, info: &FieldInfo, ctx: &Context) -> String {
    value.format(info, ctx).0.to_lowercase()
}

/// Whether `text` matches `pattern` as a whole, where `*` stands for any run of characters
/// (including none) and `?` for exactly one. Both are already lowercase. Linear in practice:
/// on a mismatch it only backtracks to the most recent `*`.
fn wildcard_match(pattern: &[char], text: &[char]) -> bool {
    let (mut p, mut t) = (0, 0);
    // After the last `*` seen: where the pattern resumes, and where in the text to retry from.
    let mut retry: Option<(usize, usize)> = None;
    while t < text.len() {
        match pattern.get(p) {
            Some('*') => {
                p += 1;
                retry = Some((p, t));
            }
            Some(c) if *c == '?' || Some(c) == text.get(t) => {
                p += 1;
                t += 1;
            }
            _ => match retry {
                // Let the last `*` swallow one more character and try again.
                Some((resume, from)) => {
                    p = resume;
                    t = from + 1;
                    retry = Some((resume, from + 1));
                }
                None => return false,
            },
        }
    }
    pattern.iter().skip(p).all(|c| *c == '*')
}

// --- compiling ---------------------------------------------------------------------------------

struct Compiler<'a> {
    codeplug: &'a Codeplug,
    bandplan: &'a Bandplan,
    kind: ItemKind,
    diags: Diagnostics,
}

/// "is, is_not, contains"
fn op_names(ops: &[Op]) -> String {
    ops.iter().map(|o| o.name()).collect::<Vec<_>>().join(", ")
}

impl<'a> Compiler<'a> {
    fn compile(&mut self, criterion: &'a Criterion) -> Option<Compiled<'a>> {
        match criterion {
            Criterion::All(parts) => self.compile_all(parts).map(Compiled::All),
            Criterion::Any(parts) => self.compile_all(parts).map(Compiled::Any),
            Criterion::Not(part) => self.compile(part).map(|c| Compiled::Not(Box::new(c))),
            Criterion::Field(field) => self.field(field),
            Criterion::Position { from, to } => self.position(*from, *to),
            Criterion::Band(name) => self.band(name),
            Criterion::MemberOf { kind, id } => self.member_of(*kind, id.as_ref()),
        }
    }

    /// Compiles every part, so all their problems are reported; `None` if any had one.
    fn compile_all(&mut self, parts: &'a [Criterion]) -> Option<Vec<Compiled<'a>>> {
        let compiled: Vec<Option<Compiled>> = parts.iter().map(|p| self.compile(p)).collect();
        compiled.into_iter().collect()
    }

    fn fail(&mut self, diagnostic: Diagnostic) -> Option<Compiled<'a>> {
        self.diags.push(diagnostic);
        None
    }

    fn position(&mut self, from: usize, to: usize) -> Option<Compiled<'a>> {
        if from == 0 || to < from {
            return self.fail(
                Diagnostic::new(
                    Code::InvalidPosition,
                    format!("The position range {from} to {to} selects nothing."),
                )
                .help(
                    "Positions count from 1, and \"from\" must not be larger than \"to\", for example 1 to 16.",
                ),
            );
        }
        Some(Compiled::Position { from, to })
    }

    fn band(&mut self, name: &str) -> Option<Compiled<'a>> {
        if self.kind != ItemKind::Channel {
            return self.fail(
                Diagnostic::new(
                    Code::CriterionNotForKind,
                    format!(
                        "A band test only applies to channels, not to {}s.",
                        self.kind.noun()
                    ),
                )
                .help("Select channels, or remove the band test."),
            );
        }
        let wanted = name.trim().to_lowercase();
        let bands: Vec<&Band> = self
            .bandplan
            .bands
            .iter()
            .filter(|b| b.name.trim().to_lowercase() == wanted)
            .collect();
        if bands.is_empty() {
            let known: Vec<&str> = self
                .bandplan
                .bands
                .iter()
                .map(|b| b.name.as_str())
                .collect();
            return self.fail(
                Diagnostic::new(
                    Code::UnknownBand,
                    format!("The bandplan has no band named \"{name}\"."),
                )
                .help(format!(
                    "The bands are: {}. Check the spelling, or load a bandplan that has this band.",
                    known.join(", ")
                )),
            );
        }
        Some(Compiled::Band(bands))
    }

    fn member_of(&mut self, group_kind: ItemKind, id: Option<&Id>) -> Option<Compiled<'a>> {
        let fits = matches!(
            (self.kind, group_kind),
            (ItemKind::Channel, ItemKind::Zone | ItemKind::ScanList)
                | (ItemKind::Talkgroup, ItemKind::TalkgroupList)
        );
        if !fits {
            return self.fail(
                Diagnostic::new(
                    Code::CriterionNotForKind,
                    format!(
                        "A {} cannot be a member of a {}.",
                        self.kind.noun(),
                        group_kind.noun()
                    ),
                )
                .help("Channels are in zones and scan lists; talkgroups are in talkgroup lists."),
            );
        }
        let cp = self.codeplug;
        // (id, members) of every group of the wanted kind.
        let groups: Vec<(&Id, &Vec<Id>)> = match group_kind {
            ItemKind::Zone => cp.zones.iter().map(|g| (&g.id, &g.channels)).collect(),
            ItemKind::ScanList => cp.scan_lists.iter().map(|g| (&g.id, &g.channels)).collect(),
            _ => cp
                .talkgroup_lists
                .iter()
                .map(|g| (&g.id, &g.talkgroups))
                .collect(),
        };
        if let Some(wanted) = id
            && !groups.iter().any(|(gid, _)| *gid == wanted)
        {
            return self.fail(
                Diagnostic::new(
                    Code::UnknownGroup,
                    format!(
                        "There is no {} with the id \"{wanted}\".",
                        group_kind.noun()
                    ),
                )
                .help("Use the id of an existing item, or leave out \"id\" to match any."),
            );
        }
        let members = groups
            .iter()
            .filter(|(gid, _)| id.is_none_or(|wanted| *gid == wanted))
            .flat_map(|(_, members)| members.iter())
            .collect();
        Some(Compiled::Members(members))
    }

    fn field(&mut self, criterion: &FieldCriterion) -> Option<Compiled<'a>> {
        let Some(info) = find_field(self.kind, &criterion.field) else {
            let keys: Vec<&str> = field_infos(self.kind).iter().map(|f| f.key).collect();
            return self.fail(
                Diagnostic::new(
                    Code::UnknownSelectField,
                    format!(
                        "A {} has no field \"{}\".",
                        self.kind.noun(),
                        criterion.field
                    ),
                )
                .field(&criterion.field)
                .help(format!("The fields are: {}.", keys.join(", "))),
            );
        };
        let class = Class::of(info);
        let op = criterion.op;
        if !class.allowed().contains(&op) {
            return self.fail(
                Diagnostic::new(
                    Code::OperatorNotAllowed,
                    format!(
                        "\"{}\" cannot be tested with \"{}\".",
                        info.label,
                        op.name()
                    ),
                )
                .field(info.key)
                .help(format!(
                    "For this field use one of: {}.",
                    op_names(class.allowed())
                )),
            );
        }
        let test = self.test(info, class, criterion)?;
        let column = field_infos(self.kind)
            .iter()
            .position(|f| f.key == info.key)?;
        Some(Compiled::Field { column, info, test })
    }

    /// Parses the values the operator needs.
    fn test(&mut self, info: &'static FieldInfo, class: Class, c: &FieldCriterion) -> Option<Test> {
        match c.op {
            Op::Empty => Some(Test::Empty),
            Op::NotEmpty => Some(Test::NotEmpty),
            Op::Contains => {
                let text = self.needs_value(info, c.op, c.value.as_deref(), "value")?;
                Some(Test::Contains(text.to_lowercase()))
            }
            Op::Matches => {
                let text = self.needs_value(info, c.op, c.value.as_deref(), "value")?;
                Some(Test::Matches(text.to_lowercase().chars().collect()))
            }
            Op::Is | Op::IsNot => {
                let text = self.needs_value(info, c.op, c.value.as_deref(), "value")?;
                let value = self.parse(info, class, text)?;
                Some(if c.op == Op::Is {
                    Test::Is(value)
                } else {
                    Test::IsNot(value)
                })
            }
            Op::Less | Op::Greater => {
                let text = self.needs_value(info, c.op, c.value.as_deref(), "value")?;
                let n = self.parse_number(info, class, text)?;
                Some(if c.op == Op::Less {
                    Test::Less(n)
                } else {
                    Test::Greater(n)
                })
            }
            Op::Between => {
                // Check both before giving up, so a missing second value is reported too.
                let low = self
                    .needs_value(info, c.op, c.value.as_deref(), "value")
                    .and_then(|t| self.parse_number(info, class, t));
                let high = self
                    .needs_value(info, c.op, c.value2.as_deref(), "value2")
                    .and_then(|t| self.parse_number(info, class, t));
                let (low, high) = (low?, high?);
                if low > high {
                    self.diags.push(
                        Diagnostic::new(
                            Code::BadSelectValue,
                            format!(
                                "The range for \"{}\" starts above where it ends.",
                                info.label
                            ),
                        )
                        .field(info.key)
                        .help("Put the smaller value in \"value\" and the larger in \"value2\"."),
                    );
                    return None;
                }
                Some(Test::Between(low, high))
            }
        }
    }

    fn needs_value<'v>(
        &mut self,
        info: &FieldInfo,
        op: Op,
        value: Option<&'v str>,
        which: &str,
    ) -> Option<&'v str> {
        if value.is_none() {
            self.diags.push(
                Diagnostic::new(
                    Code::BadSelectValue,
                    format!(
                        "The test \"{}\" on \"{}\" needs a \"{which}\".",
                        op.name(),
                        info.label
                    ),
                )
                .field(info.key)
                .help(format!(
                    "Add \"{which}\" to the criterion, written as you would type it in the editor."
                )),
            );
        }
        value
    }

    /// The typed value of `text` for the field, parsed as when editing.
    fn parse(&mut self, info: &FieldInfo, class: Class, text: &str) -> Option<FieldValue> {
        let parsed = if info.field_type == FieldType::Derived {
            // Calculated fields have no editor parser.
            match class {
                Class::Number => text.trim().parse::<usize>().ok().map(FieldValue::Count),
                _ => Some(FieldValue::Text(text.trim().to_string())),
            }
            .ok_or(None)
        } else {
            parse_value(info, text, self.codeplug).map_err(Some)
        };
        match parsed {
            Ok(value) => Some(value),
            Err(why) => {
                // Reuse the editor's explanation of what was wrong with the value.
                let (message, help) = match why {
                    Some(fatal) => (fatal.0.message, fatal.0.help),
                    None => (format!("\"{text}\" is not a whole number."), None),
                };
                self.diags.push(
                    Diagnostic::new(Code::BadSelectValue, message)
                        .field(info.key)
                        .help(help.unwrap_or_else(|| "Type a value like in the editor.".into())),
                );
                None
            }
        }
    }

    fn parse_number(&mut self, info: &FieldInfo, class: Class, text: &str) -> Option<i64> {
        let value = self.parse(info, class, text)?;
        let n = number(&value);
        if n.is_none() {
            self.diags.push(
                Diagnostic::new(
                    Code::BadSelectValue,
                    format!(
                        "\"{text}\" is not a number that \"{}\" can be compared with.",
                        info.label
                    ),
                )
                .field(info.key)
                .help(
                    "Less, greater, and between need an actual number, not \"default\" or \"off\".",
                ),
            );
        }
        n
    }
}

// --- public operations -------------------------------------------------------------------------

/// The ids of the items the selection matches, in codeplug order. If the selection has any
/// problem, no ids are returned and the diagnostics list every problem found.
pub fn evaluate(
    codeplug: &Codeplug,
    bandplan: &Bandplan,
    selection: &Selection,
) -> Outcome<Vec<Id>> {
    let mut compiler = Compiler {
        codeplug,
        bandplan,
        kind: selection.kind,
        diags: Diagnostics::new(),
    };
    let compiled = if selection.kind == ItemKind::Band {
        compiler.fail(
            Diagnostic::new(Code::CriterionNotForKind, "plungle cannot select bands.").help(
                "Select channels, zones, scan lists, talkgroups, talkgroup lists, or radio IDs.",
            ),
        )
    } else {
        compiler.compile(&selection.criterion)
    };
    let Some(compiled) = compiled else {
        return Outcome {
            value: None,
            diagnostics: compiler.diags,
        };
    };

    let ctx = Context::new(codeplug);
    let env = Env {
        codeplug,
        ctx: &ctx,
    };
    let ids = item_values(codeplug, &ctx, selection.kind)
        .into_iter()
        .enumerate()
        .filter(|(index, (id, values))| {
            let row = Row {
                index: *index,
                id,
                values,
            };
            compiled.matches(&row, &env)
        })
        .map(|(_, (id, _))| id)
        .collect();
    Outcome {
        value: Some(ids),
        diagnostics: compiler.diags,
    }
}

/// A copy of the codeplug with every item of the selection's kind that the selection does not
/// match removed, along with all references to the removed items (a removed channel leaves its
/// zones, scan lists, ...). Each reference removed is reported (R-CONV-06).
pub fn keep(codeplug: &Codeplug, bandplan: &Bandplan, selection: &Selection) -> Outcome<Codeplug> {
    let selected = evaluate(codeplug, bandplan, selection);
    let mut diags = selected.diagnostics;
    let Some(selected) = selected.value else {
        return Outcome {
            value: None,
            diagnostics: diags,
        };
    };
    let kind = selection.kind;
    let wanted: HashSet<&Id> = selected.iter().collect();
    let all: Vec<&Id> = list(codeplug, kind).map(|l| l.ids()).unwrap_or_default();
    let removed: Vec<Id> = all
        .iter()
        .filter(|id| !wanted.contains(*id))
        .map(|id| (*id).clone())
        .collect();
    diags.push(
        Diagnostic::new(
            Code::SelectionKept,
            format!(
                "Kept {} of {} {}s; {} left out.",
                selected.len(),
                all.len(),
                kind.noun(),
                removed.len()
            ),
        )
        .help("Only the items the selection matches are kept."),
    );

    // Removing items is what the editor's delete does, including the clean-up of references.
    let mut result = codeplug.clone();
    let mut removal = Diagnostics::new();
    let outcome = apply_edit(
        &mut result,
        &Edit::Delete { kind, ids: removed },
        &mut removal,
    );
    for mut d in removal {
        // The editor's wording is about deleting and undoing; say what happened here.
        d.code = Code::SelectionReferencesRemoved;
        d.severity = d.code.severity();
        d.message = d
            .message
            .replace(" deleted.", " left out by the selection.");
        d.help = Some(
            "The item stays in the codeplug without the reference. Select the referenced items too to keep it."
                .to_string(),
        );
        diags.push(d);
    }
    Outcome::from_result(outcome.map(|_| result), diags)
}
