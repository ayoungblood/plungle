//! The pieces of a MOTOTRBO codeplug document that plungle rebuilds, kept as the CPS wrote them.
//!
//! The CPS writes the document pretty-printed: one element per line, two spaces of indentation
//! per level. A record (a channel, a contact, a list header or list member) is an element whose
//! children are one-line value elements. plungle never re-serializes the whole document: it
//! cuts the records it models out of the original text and writes new ones in the same layout
//! ([`Splice`]), so everything else stays byte for byte as it was.

use std::ops::Range;

use roxmltree::Node;

/// One element written on one line: `<NAME a="1" b="2">text</NAME>` or `<NAME a="1"/>`. Attribute
/// values and text are kept as written (still escaped), so writing it back is exact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    /// `None` for a self-closing element.
    pub text: Option<String>,
}

impl Element {
    /// Parses a whole one-line element. `None` for anything else (child elements, other quoting).
    pub fn parse(s: &str) -> Option<Element> {
        let (mut element, rest, self_closing) = parse_tag(s.trim())?;
        if self_closing {
            return rest.is_empty().then_some(element);
        }
        let close = format!("</{}>", element.name);
        let text = rest.strip_suffix(close.as_str())?;
        if !is_escaped(text) {
            return None;
        }
        element.text = Some(text.to_string());
        Some(element)
    }

    /// Parses just a start tag (`<NAME a="1">`, or `<NAME/>`), ignoring what follows it.
    pub fn parse_start(s: &str) -> Option<Element> {
        parse_tag(s).map(|(element, _, _)| element)
    }

    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Sets an attribute the element already has; one it lacks is not added.
    pub fn set_attr(&mut self, key: &str, value: &str) {
        for (k, v) in &mut self.attrs {
            if k == key {
                *v = value.to_string();
            }
        }
    }

    /// `<NAME a="1">`, without text or end tag.
    pub fn start_tag(&self) -> String {
        format!("<{}{}>", self.name, self.attrs_text())
    }

    /// The whole element as one line.
    pub fn to_xml(&self) -> String {
        match &self.text {
            Some(text) => format!("<{}{}>{text}</{}>", self.name, self.attrs_text(), self.name),
            None => format!("<{}{}/>", self.name, self.attrs_text()),
        }
    }

    fn attrs_text(&self) -> String {
        self.attrs
            .iter()
            .map(|(k, v)| format!(" {k}=\"{v}\""))
            .collect()
    }

    /// Sets `ListID` and `ListLetID` (where present) to the given values.
    fn set_ids(&mut self, list_id: &str, let_id: &str) {
        self.set_attr("ListID", list_id);
        self.set_attr("ListLetID", let_id);
    }
}

/// Reads `<NAME attrs` up to the end of the tag. Returns the element (without text), what follows
/// the tag, and whether the tag was self-closing.
fn parse_tag(s: &str) -> Option<(Element, &str, bool)> {
    let rest = s.strip_prefix('<')?;
    let name_end = rest.find([' ', '>', '/'])?;
    let (name, mut rest) = rest.split_at_checked(name_end)?;
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let mut attrs = Vec::new();
    loop {
        if let Some(after) = rest.strip_prefix("/>") {
            return Some((element(name, attrs), after, true));
        }
        if let Some(after) = rest.strip_prefix('>') {
            return Some((element(name, attrs), after, false));
        }
        // ` key="value"`: the CPS uses double quotes and one space.
        let after = rest.strip_prefix(' ')?;
        let (key, after) = after.split_once("=\"")?;
        let (value, after) = after.split_once('"')?;
        if key.is_empty() || key.contains([' ', '<', '>', '&']) || !is_escaped(value) {
            return None;
        }
        attrs.push((key.to_string(), value.to_string()));
        rest = after;
    }
}

/// Whether text can stand in XML as it is: no `<`, and every `&` starts a reference (`&gt;`,
/// `&#231;`). Kept values may have been edited by hand.
fn is_escaped(text: &str) -> bool {
    if text.contains('<') {
        return false;
    }
    text.split('&').skip(1).all(|after| {
        after.split_once(';').is_some_and(|(name, _)| {
            !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '#')
        })
    })
}

fn element(name: &str, attrs: Vec<(String, String)>) -> Element {
    Element {
        name: name.to_string(),
        attrs,
        text: None,
    }
}

/// A record: an element whose children are one-line value elements ("fields").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rec {
    /// The record's own start tag (`text` is `None`).
    pub tag: Element,
    pub fields: Vec<Element>,
}

impl Rec {
    /// The record at `node`, from the original text. `None` if it is not laid out as expected.
    pub fn from_node(src: &str, node: Node) -> Option<Rec> {
        let tag = Element::parse_start(src.get(node.range())?)?;
        let mut fields = Vec::new();
        for child in node.children().filter(Node::is_element) {
            fields.push(Element::parse(src.get(child.range())?)?);
        }
        Some(Rec { tag, fields })
    }

    pub fn field(&self, name: &str) -> Option<&Element> {
        self.fields.iter().find(|f| f.name == name)
    }

    fn field_mut(&mut self, name: &str) -> Option<&mut Element> {
        self.fields.iter_mut().find(|f| f.name == name)
    }

    /// The text of a field, as written.
    pub fn text(&self, name: &str) -> Option<&str> {
        self.field(name).and_then(|f| f.text.as_deref())
    }

    /// Sets the text of a field the record has (already escaped).
    pub fn set_text(&mut self, name: &str, text: impl Into<String>) {
        if let Some(field) = self.field_mut(name) {
            field.text = Some(text.into());
        }
    }

    pub fn set_attr(&mut self, name: &str, attr: &str, value: &str) {
        if let Some(field) = self.field_mut(name) {
            field.set_attr(attr, value);
        }
    }

    /// Marks a field `Enabled` or `Disabled` (greyed out in the CPS). A field that is `NA` (not
    /// available on this radio) is left alone.
    pub fn set_enabled(&mut self, name: &str, enabled: bool) {
        if let Some(field) = self.field_mut(name)
            && field.attr("Applicable") != Some("NA")
        {
            field.set_attr("Applicable", if enabled { "Enabled" } else { "Disabled" });
        }
    }

    /// Sets a reference triple: `<base TypeID="T">n</base>`, `<baseTYPE>T</baseTYPE>`,
    /// `<baseID>n</baseID>`. `None` writes type `NONE` and identifier `none_id`.
    pub fn set_ref(&mut self, base: &str, target: Option<(&str, u32)>, none_id: u32) {
        let (kind, id) = target.unwrap_or(("NONE", none_id));
        let id = id.to_string();
        self.set_text(base, id.as_str());
        self.set_attr(base, "TypeID", kind);
        self.set_text(&format!("{base}TYPE"), kind);
        self.set_text(&format!("{base}ID"), id);
    }

    /// The record with `ListID`/`ListLetID` replaced in its tag and every field.
    pub fn with_ids(&self, list_id: &str, let_id: &str) -> Rec {
        let mut rec = self.clone();
        rec.tag.set_ids(list_id, let_id);
        for field in &mut rec.fields {
            field.set_ids(list_id, let_id);
        }
        rec
    }

    /// The record as the CPS lays it out, from its `<` (the caller indents the first line).
    pub fn render(&self, indent: &str, nl: &str) -> String {
        if self.fields.is_empty() {
            return self.tag_closed();
        }
        let mut out = self.tag.start_tag();
        for field in &self.fields {
            out.push_str(&format!("{nl}{indent}  {}", field.to_xml()));
        }
        out.push_str(&format!("{nl}{indent}</{}>", self.tag.name));
        out
    }

    fn tag_closed(&self) -> String {
        let mut tag = self.tag.clone();
        tag.text = None;
        tag.to_xml()
    }
}

/// A list (`*_DLT_TYPE`): a header record (`*_DLH_TYPE`) followed by member records (`*_DLL_TYPE`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct List {
    pub tag: Element,
    pub header: Rec,
    pub members: Vec<Rec>,
}

impl List {
    pub fn from_node(src: &str, node: Node) -> Option<List> {
        let tag = Element::parse_start(src.get(node.range())?)?;
        let mut children = node.children().filter(Node::is_element);
        let header = Rec::from_node(src, children.next()?)?;
        let members = children
            .map(|child| Rec::from_node(src, child))
            .collect::<Option<Vec<Rec>>>()?;
        Some(List {
            tag,
            header,
            members,
        })
    }

    pub fn render(&self, indent: &str, nl: &str) -> String {
        let inner = format!("{indent}  ");
        let mut out = self.tag.start_tag();
        out.push_str(&format!("{nl}{inner}{}", self.header.render(&inner, nl)));
        for member in &self.members {
            out.push_str(&format!("{nl}{inner}{}", member.render(&inner, nl)));
        }
        out.push_str(&format!("{nl}{indent}</{}>", self.tag.name));
        out
    }
}

/// A replacement of part of the document text.
#[derive(Debug)]
pub struct Splice {
    pub range: Range<usize>,
    pub text: String,
}

/// The document with the splices applied. Overlapping splices are skipped (never produced).
pub fn apply(src: &str, mut splices: Vec<Splice>) -> String {
    splices.sort_by_key(|s| s.range.start);
    let mut out = String::with_capacity(src.len());
    let mut at = 0;
    for splice in splices {
        if splice.range.start < at {
            continue;
        }
        out.push_str(src.get(at..splice.range.start).unwrap_or_default());
        out.push_str(&splice.text);
        at = splice.range.end;
    }
    out.push_str(src.get(at..).unwrap_or_default());
    out
}

/// Removes an element written on lines of its own, with the line break and indentation before it.
pub fn remove(src: &str, node: Node) -> Splice {
    let range = node.range();
    let indent = line_indent(src, range.start);
    let mut start = range.start;
    if indent.chars().all(char::is_whitespace) {
        start = start.saturating_sub(indent.len() + 1);
        if src
            .get(..start)
            .is_some_and(|before| before.ends_with('\r'))
        {
            start = start.saturating_sub(1);
        }
    }
    Splice {
        range: start..range.end,
        text: String::new(),
    }
}

/// Rewrites a container element (a `*_GRP` or a list) to hold `children`, each given as text
/// from its `<` with its later lines already indented. An empty container is written
/// self-closing, as the CPS writes empty groups.
pub fn rebuild_container(src: &str, node: Node, children: &[String], nl: &str) -> Option<Splice> {
    let range = node.range();
    let tag = Element::parse_start(src.get(range.clone())?)?;
    let indent = line_indent(src, range.start);
    let text = if children.is_empty() {
        tag.to_xml()
    } else {
        let mut out = tag.start_tag();
        for child in children {
            out.push_str(&format!("{nl}{indent}  {child}"));
        }
        out.push_str(&format!("{nl}{indent}</{}>", tag.name));
        out
    };
    Some(Splice { range, text })
}

/// The white space between the start of the line and `pos`.
pub fn line_indent(src: &str, pos: usize) -> &str {
    let before = src.get(..pos).unwrap_or_default();
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    before.get(start..).unwrap_or_default()
}

/// The text of `node` as written, from its `<`.
pub fn raw<'s>(src: &'s str, node: Node) -> &'s str {
    src.get(node.range()).unwrap_or_default()
}

/// The line ending the document uses.
pub fn newline(src: &str) -> &'static str {
    if src.contains("\r\n") { "\r\n" } else { "\n" }
}

/// Escapes text the way the CPS does: `&`, `<` and `>` as entities, other characters outside
/// ASCII (and control characters) as decimal character references (`Fran&#231;ais`).
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            c => out.push_str(&format!("&#{};", u32::from(c))),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_round_trip() {
        for s in [
            r#"<CP_TOT Applicable="Enabled" ListID="2">60</CP_TOT>"#,
            r#"<RC_SEL5RADIOID1 Applicable="NA"/>"#,
            r#"<CP_UKPPERS TypeID="NONE" Alias="" Applicable="Enabled" ListID="14">0</CP_UKPPERS>"#,
            r#"<CP_CNVPERSALIAS Applicable="Enabled" ListID="8">TPL 254.1 &gt; 67.0</CP_CNVPERSALIAS>"#,
            r#"<X></X>"#,
        ] {
            assert_eq!(Element::parse(s).unwrap().to_xml(), s);
        }
        assert!(Element::parse("<A><B/></A>").is_none());
        assert!(Element::parse("<A x='1'/>").is_none());
        assert!(Element::parse("<A>text</B>").is_none());
        assert!(Element::parse("<A>a & b</A>").is_none());
        assert!(Element::parse("<A x=\"&\"/>").is_none());
    }

    #[test]
    fn escaping_matches_the_cps() {
        assert_eq!(
            escape("A > B & Fran\u{e7}ais"),
            "A &gt; B &amp; Fran&#231;ais"
        );
    }
}
