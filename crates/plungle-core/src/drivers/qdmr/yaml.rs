//! The small YAML tree the qdmr drivers work on.
//!
//! Reading uses `saphyr-parser`'s event stream and builds a [`Node`] tree directly, instead of
//! saphyr's own loader, for three reasons: scalars keep their source text (a channel called
//! `0201` must not become the number 201), nesting depth and size are limited while building
//! (hostile input can't exhaust the stack or memory), and every map knows its line number.
//!
//! Writing is by hand ([`quote`], [`Node::flow`], [`write_entry`]) so the output looks like what
//! qdmr writes. Data plungle has no model field for is kept as flow-style text (`{a: 1, b: [2]}`,
//! a one-line form that [`parse`] reads back) in the codeplug's `extras`.

use saphyr_parser::{Event, Parser, ScalarStyle, Tag};

/// Largest YAML file read. A codeplug with thousands of channels is a few MB at most.
pub const MAX_BYTES: usize = 16 * 1024 * 1024;
/// Deepest nesting read. qdmr files nest about 6 levels, RadioFoundry's blocks about 8.
const MAX_DEPTH: usize = 24;
/// Most values read; bounds memory use for input that is small but wide.
const MAX_NODES: usize = 2_000_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    /// `~`, `null`, or nothing after the colon.
    Null,
    /// An unquoted scalar exactly as written: `146.52`, `true`, `Max`, `442.0125 MHz`.
    Plain(String),
    /// A quoted scalar: always text, never a number.
    Text(String),
    /// A value tagged `!default` ("use the radio's global setting").
    Default,
    Seq(Vec<Node>),
    Map(Map),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Map {
    /// Line where the map starts (1-based), for diagnostics.
    pub line: usize,
    pub entries: Vec<(String, Node)>,
}

impl Map {
    pub fn get(&self, key: &str) -> Option<&Node> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

/// Why a file could not be read as YAML.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YamlError {
    pub line: usize,
    pub message: String,
}

impl Node {
    pub fn as_map(&self) -> Option<&Map> {
        match self {
            Node::Map(m) => Some(m),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Node> {
        self.as_map()?.get(key)
    }

    /// The elements of a list; empty for anything else.
    pub fn items(&self) -> &[Node] {
        match self {
            Node::Seq(items) => items,
            _ => &[],
        }
    }

    /// The text of a scalar (plain or quoted).
    pub fn scalar(&self) -> Option<&str> {
        match self {
            Node::Plain(s) | Node::Text(s) => Some(s),
            _ => None,
        }
    }

    /// The scalar's text, or "" for anything else.
    pub fn text(&self) -> &str {
        self.scalar().unwrap_or_default()
    }

    /// A scalar, or an empty list or map: nothing to break across lines.
    fn is_leaf(&self) -> bool {
        match self {
            Node::Seq(items) => items.is_empty(),
            Node::Map(m) => m.entries.is_empty(),
            _ => true,
        }
    }

    /// `true` or `false`, unquoted.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Node::Plain(s) => match s.as_str() {
                "true" | "True" | "TRUE" => Some(true),
                "false" | "False" | "FALSE" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    /// An unquoted decimal or `0x` hexadecimal integer.
    pub fn as_int(&self) -> Option<i64> {
        let Node::Plain(s) = self else { return None };
        match s.strip_prefix("0x") {
            Some(hex) => i64::from_str_radix(hex, 16).ok(),
            None => s.parse().ok(),
        }
    }

    /// An unquoted number, integer or decimal ("146.52000000000001"); never infinity or NaN.
    pub fn as_f64(&self) -> Option<f64> {
        let Node::Plain(s) = self else { return None };
        number(s)
    }

    /// One-line flow form: `{id: ch1, name: X}`, `[a, b]`, scalars quoted only when needed.
    pub fn flow(&self) -> String {
        match self {
            Node::Null => "~".to_string(),
            Node::Default => DEFAULT_VALUE.to_string(),
            Node::Plain(s) => flow_plain(s),
            Node::Text(s) => quote(s),
            Node::Seq(items) => {
                let parts: Vec<String> = items.iter().map(Node::flow).collect();
                format!("[{}]", parts.join(", "))
            }
            Node::Map(m) => {
                let parts: Vec<String> = m
                    .entries
                    .iter()
                    .map(|(k, v)| format!("{}: {}", quote(k), v.flow()))
                    .collect();
                format!("{{{}}}", parts.join(", "))
            }
        }
    }

    /// A collection of scalars (or a scalar): short enough to stay on one line.
    fn is_flat(&self) -> bool {
        match self {
            Node::Seq(items) => items.iter().all(Node::is_leaf),
            Node::Map(m) => m.entries.iter().all(|(_, v)| v.is_leaf()),
            _ => true,
        }
    }

    /// Writes the entries of a map, or the items of a list, as block-style lines indented by
    /// `indent` spaces. Maps and lists of scalars stay on one line, like qdmr writes them.
    pub fn write_block(&self, indent: usize, out: &mut String) {
        match self {
            Node::Map(m) => {
                for (k, v) in &m.entries {
                    write_entry(out, indent, &quote(k), v);
                }
            }
            Node::Seq(items) => {
                for item in items {
                    write_item(out, indent, item);
                }
            }
            scalar => {
                out.push_str(&" ".repeat(indent));
                out.push_str(&scalar.flow());
                out.push('\n');
            }
        }
    }
}

/// The text of a `!default ""` value: the tag with an empty string, as qdmr 0.15 writes it.
pub const DEFAULT_VALUE: &str = "!default \"\"";

/// Writes `key: value` as one or more lines (`key` must already be quoted if needed).
pub fn write_entry(out: &mut String, indent: usize, key: &str, value: &Node) {
    out.push_str(&" ".repeat(indent));
    out.push_str(key);
    out.push(':');
    if value.is_flat() {
        out.push(' ');
        out.push_str(&value.flow());
        out.push('\n');
    } else {
        out.push('\n');
        // qdmr indents a list two spaces under its key, like a map.
        value.write_block(indent + 2, out);
    }
}

fn write_item(out: &mut String, indent: usize, item: &Node) {
    if item.is_flat() {
        out.push_str(&" ".repeat(indent));
        out.push_str("- ");
        out.push_str(&item.flow());
        out.push('\n');
        return;
    }
    // Render the item two columns deeper and turn the padding of its first line into "- ".
    let mut block = String::new();
    item.write_block(indent + 2, &mut block);
    out.push_str(&" ".repeat(indent));
    out.push_str("- ");
    out.push_str(block.get(indent + 2..).unwrap_or(&block));
}

/// A number as qdmr writes them: digits with an optional sign and decimal point.
pub fn number(s: &str) -> Option<f64> {
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    let valid = !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit() || c == '.')
        && digits.chars().filter(|&c| c == '.').count() <= 1
        && digits.chars().any(|c| c.is_ascii_digit());
    if valid { s.parse().ok() } else { None }
}

// --- writing scalars -------------------------------------------------------------------------

/// Words YAML parsers (including YAML 1.1 ones) read as a boolean or null, so a text value with
/// one of these spellings must be quoted.
const RESERVED_WORDS: [&str; 11] = [
    "true", "false", "yes", "no", "on", "off", "null", "y", "n", "nan", "inf",
];

/// `s` as a YAML scalar that reads back as exactly this text: plain when that is certainly
/// unambiguous (starts with a letter; letters, digits, spaces and `_-./()+` only; not a boolean
/// or null word), otherwise double-quoted. Conservative on purpose: when in doubt, quote.
pub fn quote(s: &str) -> String {
    let plain = s.chars().next().is_some_and(char::is_alphabetic)
        && s.chars()
            .all(|c| c.is_alphanumeric() || " _-./()+".contains(c))
        && !s.ends_with(' ')
        && !RESERVED_WORDS.contains(&s.to_lowercase().as_str());
    if plain {
        s.to_string()
    } else {
        double_quoted(s)
    }
}

fn double_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            // Other control and line-separator characters, written visibly.
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{FEFF}') => {
                out.push_str(&format!("\\u{:04X}", u32::from(c)));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A plain scalar kept from the input (a number, a frequency with unit, a word) written back
/// unquoted when that is safe inside a one-line `{}`/`[]`, else double-quoted.
fn flow_plain(s: &str) -> String {
    let first_ok = s
        .chars()
        .next()
        .is_some_and(|c| !"?:,[]{}#&*!|>'\"%@`".contains(c));
    let starts_with_dash_space = s.starts_with("- ") || s == "-";
    let safe = first_ok
        && !starts_with_dash_space
        && s == s.trim()
        && !s.contains(['[', ']', '{', '}', ',', '"', '\''])
        && !s.contains(": ")
        && !s.ends_with(':')
        && !s.contains(" #")
        && !s.chars().any(char::is_control);
    if safe {
        s.to_string()
    } else {
        double_quoted(s)
    }
}

// --- reading ---------------------------------------------------------------------------------

/// Reads one YAML document. Anchors, aliases, several documents, and nesting deeper than
/// [`MAX_DEPTH`] are refused (qdmr writes none of them).
pub fn parse(text: &str) -> Result<Node, YamlError> {
    let mut builder = Builder::default();
    for event in Parser::new_from_str(text) {
        let (event, span) = event.map_err(|e| YamlError {
            line: e.marker().line(),
            message: e.info().to_string(),
        })?;
        builder.event(event, span.start.line())?;
    }
    builder.root.ok_or(YamlError {
        line: 1,
        message: "the file is empty".to_string(),
    })
}

enum Frame {
    Seq(Vec<Node>),
    Map { map: Map, key: Option<String> },
}

#[derive(Default)]
struct Builder {
    stack: Vec<Frame>,
    root: Option<Node>,
    documents: usize,
    nodes: usize,
}

fn fail<T>(line: usize, message: &str) -> Result<T, YamlError> {
    Err(YamlError {
        line,
        message: message.to_string(),
    })
}

impl Builder {
    fn event(&mut self, event: Event, line: usize) -> Result<(), YamlError> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return fail(line, "the file has too many values");
        }
        match event {
            Event::DocumentStart(_) => {
                self.documents += 1;
                if self.documents > 1 {
                    return fail(line, "the file has more than one YAML document");
                }
            }
            Event::Scalar(text, style, anchor, tag) => {
                if anchor != 0 {
                    return fail(line, "anchors and aliases are not supported");
                }
                self.push(scalar_node(text.into_owned(), style, tag.as_deref()), line)?;
            }
            Event::SequenceStart(anchor, _) | Event::MappingStart(anchor, _) => {
                let is_map = matches!(event, Event::MappingStart(..));
                if anchor != 0 {
                    return fail(line, "anchors and aliases are not supported");
                }
                if self.stack.len() >= MAX_DEPTH {
                    return fail(line, "the file is nested too deeply");
                }
                self.stack.push(if is_map {
                    Frame::Map {
                        map: Map {
                            line,
                            entries: Vec::new(),
                        },
                        key: None,
                    }
                } else {
                    Frame::Seq(Vec::new())
                });
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let node = match self.stack.pop() {
                    Some(Frame::Seq(items)) => Node::Seq(items),
                    Some(Frame::Map { map, .. }) => Node::Map(map),
                    None => return fail(line, "unbalanced YAML structure"),
                };
                self.push(node, line)?;
            }
            Event::Alias(_) => return fail(line, "anchors and aliases are not supported"),
            Event::Nothing | Event::StreamStart | Event::StreamEnd | Event::DocumentEnd => {}
        }
        Ok(())
    }

    /// Adds a finished value to the open list or map (as a key, if the map awaits one).
    fn push(&mut self, node: Node, line: usize) -> Result<(), YamlError> {
        match self.stack.last_mut() {
            None => self.root = Some(node),
            Some(Frame::Seq(items)) => items.push(node),
            Some(Frame::Map { map, key }) => match key.take() {
                Some(k) => map.entries.push((k, node)),
                None => match node {
                    Node::Plain(k) | Node::Text(k) => *key = Some(k),
                    Node::Null => *key = Some(String::new()),
                    _ => return fail(line, "only plain text can be used as a key"),
                },
            },
        }
        Ok(())
    }
}

fn scalar_node(text: String, style: ScalarStyle, tag: Option<&Tag>) -> Node {
    // qdmr's "use the radio's value": `!default ""`, or `!<!default> ""` in older versions.
    let is_default = tag.is_some_and(|t| {
        (t.handle == "!" && t.suffix == "default")
            || (t.handle.is_empty() && t.suffix == "!default")
    });
    if is_default {
        return Node::Default;
    }
    let forced_text = tag.is_some_and(|t| t.is_yaml_core_schema() && t.suffix == "str");
    if style != ScalarStyle::Plain || forced_text {
        return Node::Text(text);
    }
    match text.as_str() {
        "" | "~" | "null" | "Null" | "NULL" => Node::Null,
        _ => Node::Plain(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_scalars_keep_their_text() {
        let doc = parse("name: 0201\nf: 146.52000000000001\nq: \"0201\"\nn: ~\n").unwrap();
        assert_eq!(doc.get("name"), Some(&Node::Plain("0201".into())));
        assert_eq!(doc.get("q"), Some(&Node::Text("0201".into())));
        assert_eq!(doc.get("n"), Some(&Node::Null));
        assert_eq!(doc.get("f").and_then(Node::as_f64), Some(146.52));
    }

    #[test]
    fn default_tags_in_both_spellings() {
        let doc = parse("a: !default \"\"\nb: !<!default> \"\"\n").unwrap();
        assert_eq!(doc.get("a"), Some(&Node::Default));
        assert_eq!(doc.get("b"), Some(&Node::Default));
    }

    #[test]
    fn refuses_what_qdmr_never_writes() {
        for bad in [
            "a: &x 1\nb: *x\n",
            "---\na: 1\n---\nb: 2\n",
            "",
            "[[[[",
            "a: b: c",
        ] {
            assert!(parse(bad).is_err(), "{bad:?}");
        }
        let deep = format!("{}1{}", "[".repeat(1000), "]".repeat(1000));
        assert!(parse(&deep).is_err());
    }

    #[test]
    fn quoting_is_conservative_and_reads_back() {
        for (text, expected) in [
            ("Simplex", "Simplex"),
            ("2m Simplex", "\"2m Simplex\""),
            ("true", "\"true\""),
            ("", "\"\""),
            (" lead", "\" lead\""),
            ("a: b", "\"a: b\""),
            ("a # b", "\"a # b\""),
            ("it's", "\"it's\""),
            ("say \"hi\"", "\"say \\\"hi\\\"\""),
            ("Café ünï", "Café ünï"),
            ("tab\there", "\"tab\\there\""),
        ] {
            assert_eq!(quote(text), expected);
            let read = parse(&format!("k: {}\n", quote(text))).unwrap();
            assert_eq!(read.get("k").map(|n| n.text()), Some(text), "{text:?}");
        }
    }

    #[test]
    fn flow_text_reads_back_identically() {
        let source =
            "{a: 1, \"b c\": [x, 0x10, \"7\"], d: {e: !default \"\", f: ~}, g: 442.0125 MHz}";
        let node = parse(source).unwrap();
        let again = parse(&node.flow()).unwrap();
        assert_eq!(strip_lines(&node), strip_lines(&again));
    }

    /// Nodes without line numbers, so trees from different texts compare equal.
    fn strip_lines(node: &Node) -> String {
        node.flow()
    }

    #[test]
    fn blocks_nest_like_qdmr() {
        let node = parse("{a: [1, 2], b: {c: 1, d: {e: 2}}, f: [{g: 1, h: [2]}]}").unwrap();
        let mut out = String::new();
        node.write_block(0, &mut out);
        assert_eq!(
            out,
            "a: [1, 2]\nb:\n  c: 1\n  d: {e: 2}\nf:\n  - g: 1\n    h: [2]\n"
        );
        assert_eq!(parse(&out).unwrap().flow(), node.flow());
    }
}
