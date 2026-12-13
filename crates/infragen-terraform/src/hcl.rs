//! A small HCL writer whose output is already `terraform fmt` clean.
//!
//! `terraform fmt` aligns the `=` of consecutive single-line attributes; a blank line, a
//! comment, a nested block or an attribute whose value spans several lines ends the group.
//! The writer reproduces exactly those rules, so generated files pass `fmt -check`.

use std::fmt::Write as _;

/// An HCL expression value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    Str(String),
    /// A raw expression, written verbatim (references such as `module.x.arn`).
    Raw(String),
    List(Vec<Value>),
    Object(Vec<(String, Value)>),
}

impl Value {
    pub fn str(s: impl Into<String>) -> Self {
        Self::Str(s.into())
    }

    pub fn raw(s: impl Into<String>) -> Self {
        Self::Raw(s.into())
    }

    pub fn strs<I, S>(items: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::List(items.into_iter().map(|s| Self::Str(s.into())).collect())
    }

    pub fn opt_str(s: Option<impl Into<String>>) -> Self {
        s.map_or(Self::Null, |s| Self::Str(s.into()))
    }

    pub fn object<K: Into<String>>(entries: impl IntoIterator<Item = (K, Value)>) -> Self {
        Self::Object(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }

    fn is_scalar(&self) -> bool {
        !matches!(self, Self::List(_) | Self::Object(_))
    }

    /// Renders on one line when the value is short and contains no objects.
    fn inline(&self) -> Option<String> {
        match self {
            Self::Null => Some("null".into()),
            Self::Bool(b) => Some(b.to_string()),
            Self::Number(n) => Some(number(*n)),
            Self::Str(s) => Some(quote(s)),
            Self::Raw(r) => Some(r.clone()),
            Self::Object(o) if o.is_empty() => Some("{}".into()),
            Self::Object(_) => None,
            Self::List(items) => {
                if !items.iter().all(Value::is_scalar) {
                    return None;
                }
                let parts: Vec<String> = items.iter().filter_map(Value::inline).collect();
                let line = format!("[{}]", parts.join(", "));
                (line.len() <= 100).then_some(line)
            }
        }
    }

    fn render(&self, indent: usize, out: &mut String) {
        if let Some(line) = self.inline() {
            out.push_str(&line);
            return;
        }
        let pad = "  ".repeat(indent + 1);
        match self {
            Self::List(items) => {
                out.push_str("[\n");
                for item in items {
                    out.push_str(&pad);
                    item.render(indent + 1, out);
                    out.push_str(",\n");
                }
                out.push_str(&"  ".repeat(indent));
                out.push(']');
            }
            Self::Object(entries) => {
                out.push_str("{\n");
                let items: Vec<Item> = entries
                    .iter()
                    .map(|(k, v)| Item::Attr(object_key(k), v.clone()))
                    .collect();
                render_items(&items, indent + 1, out);
                out.push_str(&"  ".repeat(indent));
                out.push('}');
            }
            _ => unreachable!("scalars always render inline"),
        }
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Self::Str(s.to_owned())
    }
}

impl From<String> for Value {
    fn from(s: String) -> Self {
        Self::Str(s)
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Self {
        Self::Bool(b)
    }
}

impl From<u32> for Value {
    fn from(n: u32) -> Self {
        Self::Number(f64::from(n))
    }
}

impl From<f64> for Value {
    fn from(n: f64) -> Self {
        Self::Number(n)
    }
}

/// One line-level element of a body.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Attr(String, Value),
    Block(Block),
    Comment(String),
    Blank,
}

/// `type "label" { body }`
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub kind: String,
    pub labels: Vec<String>,
    pub body: Body,
}

/// A sequence of attributes and blocks.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Body {
    items: Vec<Item>,
}

impl Body {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn attr(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.items.push(Item::Attr(key.to_owned(), value.into()));
        self
    }

    pub fn push_attr(&mut self, key: &str, value: impl Into<Value>) {
        self.items.push(Item::Attr(key.to_owned(), value.into()));
    }

    pub fn block(mut self, kind: &str, labels: &[&str], body: Body) -> Self {
        self.push_block(kind, labels, body);
        self
    }

    pub fn push_block(&mut self, kind: &str, labels: &[&str], body: Body) {
        self.items.push(Item::Block(Block {
            kind: kind.to_owned(),
            labels: labels.iter().map(|l| (*l).to_owned()).collect(),
            body,
        }));
    }

    pub fn comment(mut self, text: &str) -> Self {
        self.push_comment(text);
        self
    }

    pub fn push_comment(&mut self, text: &str) {
        for line in text.lines() {
            self.items.push(Item::Comment(line.to_owned()));
        }
    }

    pub fn blank(mut self) -> Self {
        self.items.push(Item::Blank);
        self
    }

    pub fn push_blank(&mut self) {
        self.items.push(Item::Blank);
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Renders a top-level file.
    pub fn to_file(&self) -> String {
        let mut out = String::new();
        render_items(&self.items, 0, &mut out);
        out
    }
}

fn render_items(items: &[Item], indent: usize, out: &mut String) {
    let pad = "  ".repeat(indent);
    let mut i = 0;
    while i < items.len() {
        match &items[i] {
            Item::Blank => {
                out.push('\n');
                i += 1;
            }
            Item::Comment(c) => {
                let _ = writeln!(out, "{pad}# {c}");
                i += 1;
            }
            Item::Block(b) => {
                // Blocks are separated from neighbouring attributes by a blank line.
                let labels: String = b.labels.iter().map(|l| format!(" {}", quote(l))).collect();
                if b.body.is_empty() {
                    let _ = writeln!(out, "{pad}{}{labels} {{}}", b.kind);
                } else {
                    let _ = writeln!(out, "{pad}{}{labels} {{", b.kind);
                    render_items(&b.body.items, indent + 1, out);
                    let _ = writeln!(out, "{pad}}}");
                }
                i += 1;
            }
            Item::Attr(..) => {
                // Collect the alignment group: consecutive single-line attributes.
                let start = i;
                while i < items.len() {
                    match &items[i] {
                        Item::Attr(_, v) if v.inline().is_some() => i += 1,
                        _ => break,
                    }
                }
                if i == start {
                    // A multi-line attribute stands alone.
                    if let Item::Attr(k, v) = &items[i] {
                        let _ = write!(out, "{pad}{k} = ");
                        v.render(indent, out);
                        out.push('\n');
                    }
                    i += 1;
                    continue;
                }
                let width = items[start..i]
                    .iter()
                    .map(|it| match it {
                        Item::Attr(k, _) => k.chars().count(),
                        _ => 0,
                    })
                    .max()
                    .unwrap_or(0);
                for it in &items[start..i] {
                    if let Item::Attr(k, v) = it {
                        let _ =
                            writeln!(out, "{pad}{k:<width$} = {}", v.inline().unwrap_or_default());
                    }
                }
            }
        }
    }
}

fn object_key(k: &str) -> String {
    let ident = k
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if ident { k.to_owned() } else { quote(k) }
}

/// A quoted HCL string literal with template sequences escaped.
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '$' | '%' if chars.peek() == Some(&'{') => {
                out.push(c);
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        let s = format!("{n:.4}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_single_line_groups_and_breaks_on_multiline() {
        let body = Body::new()
            .attr("region", "eu-west-1")
            .attr("az_count", 3u32)
            .attr(
                "services",
                Value::object([(
                    "api",
                    Value::object([("port", Value::from(8080u32)), ("public", true.into())]),
                )]),
            )
            .attr("x", true);
        let out = body.to_file();
        assert_eq!(
            out,
            "region   = \"eu-west-1\"\naz_count = 3\nservices = {\n  api = {\n    port   = 8080\n    public = true\n  }\n}\nx = true\n"
        );
    }

    #[test]
    fn escapes_templates_and_quotes_keys() {
        assert_eq!(quote("a${b}%{c}\"d"), "\"a$${b}%%{c}\\\"d\"");
        let out = Body::new()
            .attr(
                "tags",
                Value::object([("kubernetes.io/role", Value::from("1"))]),
            )
            .to_file();
        assert!(out.contains("\"kubernetes.io/role\" = \"1\""));
    }

    #[test]
    fn numbers_and_lists() {
        assert_eq!(number(0.5), "0.5");
        assert_eq!(number(16.0), "16");
        let out = Body::new()
            .attr("l", Value::strs(["a", "b"]))
            .attr("e", Value::List(vec![]))
            .to_file();
        assert_eq!(out, "l = [\"a\", \"b\"]\ne = []\n");
    }

    #[test]
    fn blocks_render_with_labels() {
        let out = Body::new()
            .block(
                "terraform",
                &[],
                Body::new().block(
                    "backend",
                    &["s3"],
                    Body::new().attr("bucket", "b").attr("use_lockfile", true),
                ),
            )
            .to_file();
        assert_eq!(
            out,
            "terraform {\n  backend \"s3\" {\n    bucket       = \"b\"\n    use_lockfile = true\n  }\n}\n"
        );
    }
}
