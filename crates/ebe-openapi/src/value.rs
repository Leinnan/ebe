//! Spanned JSON and YAML 1.2 document parser.
//!
//! Every node and object key keeps its exact byte `Span` in the source file so compiler
//! diagnostics and LSP go-to-definition can jump straight into `.openapi.json` / `.yaml`.

use crate::ir::Span;

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub kind: ValueKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ValueKind {
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    Array(Vec<Node>),
    Object(Vec<(String, Span, Node)>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueError {
    pub message: String,
    pub span: Span,
}

impl std::fmt::Display for ValueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl Node {
    pub fn as_str(&self) -> Option<&str> {
        match &self.kind {
            ValueKind::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match &self.kind {
            ValueKind::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_i128(&self) -> Option<i128> {
        match &self.kind {
            ValueKind::Int(i) => Some(*i),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match &self.kind {
            ValueKind::Int(i) if *i >= 0 => u64::try_from(*i).ok(),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match &self.kind {
            ValueKind::Int(i) => Some(*i as f64),
            ValueKind::Float(f) => Some(*f),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Node]> {
        match &self.kind {
            ValueKind::Array(a) => Some(a.as_slice()),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[(String, Span, Node)]> {
        match &self.kind {
            ValueKind::Object(o) => Some(o.as_slice()),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&Node> {
        self.as_object()?.iter().find(|(k, _, _)| k == key).map(|(_, _, v)| v)
    }

    pub fn get_entry(&self, key: &str) -> Option<(Span, &Node)> {
        self.as_object()?.iter().find(|(k, _, _)| k == key).map(|(_, s, v)| (*s, v))
    }

    /// Format this value as compact canonical JSON (for default/example preservation).
    pub fn to_json_compact(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    fn write_json(&self, out: &mut String) {
        match &self.kind {
            ValueKind::Null => out.push_str("null"),
            ValueKind::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            ValueKind::Int(i) => out.push_str(&i.to_string()),
            ValueKind::Float(f) => out.push_str(&format!("{f}")),
            ValueKind::Str(s) => write_json_string(s, out),
            ValueKind::Array(items) => {
                out.push('[');
                for (i, it) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    it.write_json(out);
                }
                out.push(']');
            }
            ValueKind::Object(entries) => {
                out.push('{');
                for (i, (k, _, v)) in entries.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    write_json_string(k, out);
                    out.push(':');
                    v.write_json(out);
                }
                out.push('}');
            }
        }
    }
}

pub fn write_json_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Parse either JSON or YAML 1.2 into a spanned `Node`.
pub fn parse_document(src: &str) -> Result<Node, ValueError> {
    let trimmed = src.trim_start();
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        let mut p = JsonParser::new(src);
        let node = p.parse_value()?;
        p.skip_ws();
        if p.pos < p.bytes.len() {
            return Err(ValueError {
                message: "unexpected trailing content after JSON document".to_string(),
                span: (p.pos as u32, p.bytes.len() as u32),
            });
        }
        Ok(node)
    } else {
        parse_yaml(src)
    }
}

// =============================================================================
// Spanned JSON parser
// =============================================================================

struct JsonParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(src: &'a str) -> Self {
        Self { src, bytes: src.as_bytes(), pos: 0 }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn err(&self, start: usize, msg: impl Into<String>) -> ValueError {
        ValueError {
            message: msg.into(),
            span: (start as u32, (self.pos.max(start + 1).min(self.bytes.len())) as u32),
        }
    }

    fn parse_value(&mut self) -> Result<Node, ValueError> {
        self.skip_ws();
        let start = self.pos;
        let b = self.peek().ok_or_else(|| self.err(start, "unexpected end of JSON"))?;
        match b {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => {
                let (s, span) = self.parse_string()?;
                Ok(Node { kind: ValueKind::Str(s), span })
            }
            b't' => self.expect_kw("true", ValueKind::Bool(true)),
            b'f' => self.expect_kw("false", ValueKind::Bool(false)),
            b'n' => self.expect_kw("null", ValueKind::Null),
            b'-' | b'0'..=b'9' => self.parse_number(),
            _ => Err(self.err(start, format!("unexpected character `{}` in JSON", b as char))),
        }
    }

    fn expect_kw(&mut self, kw: &str, kind: ValueKind) -> Result<Node, ValueError> {
        let start = self.pos;
        if self.src[self.pos..].starts_with(kw) {
            self.pos += kw.len();
            Ok(Node { kind, span: (start as u32, self.pos as u32) })
        } else {
            Err(self.err(start, format!("expected `{kw}`")))
        }
    }

    fn parse_object(&mut self) -> Result<Node, ValueError> {
        let start = self.pos;
        self.pos += 1; // '{'
        let mut entries = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(Node {
                kind: ValueKind::Object(entries),
                span: (start as u32, self.pos as u32),
            });
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(self.err(self.pos, "expected string key in JSON object"));
            }
            let (key, kspan) = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(self.err(self.pos, "expected `:` after JSON object key"));
            }
            self.pos += 1;
            let val = self.parse_value()?;
            entries.push((key, kspan, val));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(self.err(self.pos, "expected `,` or `}` in JSON object")),
            }
        }
        Ok(Node { kind: ValueKind::Object(entries), span: (start as u32, self.pos as u32) })
    }

    fn parse_array(&mut self) -> Result<Node, ValueError> {
        let start = self.pos;
        self.pos += 1; // '['
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(Node {
                kind: ValueKind::Array(items),
                span: (start as u32, self.pos as u32),
            });
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(self.err(self.pos, "expected `,` or `]` in JSON array")),
            }
        }
        Ok(Node { kind: ValueKind::Array(items), span: (start as u32, self.pos as u32) })
    }

    fn parse_string(&mut self) -> Result<(String, Span), ValueError> {
        let start = self.pos;
        self.pos += 1; // '"'
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok((out, (start as u32, self.pos as u32)));
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self
                    .bytes
                    .get(self.pos)
                    .ok_or_else(|| self.err(start, "unterminated escape"))?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&code)
                            && self.src[self.pos..].starts_with("\\u")
                        {
                            self.pos += 2;
                            let low = self.parse_hex4()?;
                            let combined =
                                0x10000 + (((code as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                            let ch = char::from_u32(combined)
                                .ok_or_else(|| self.err(start, "invalid surrogate pair"))?;
                            out.push(ch);
                        } else {
                            let ch = char::from_u32(code as u32)
                                .ok_or_else(|| self.err(start, "invalid unicode escape"))?;
                            out.push(ch);
                        }
                    }
                    _ => {
                        return Err(self.err(
                            self.pos - 1,
                            format!("unknown JSON escape `\\{}`", esc as char),
                        ));
                    }
                }
            } else {
                let ch = self.src[self.pos..].chars().next().unwrap();
                out.push(ch);
                self.pos += ch.len_utf8();
            }
        }
        Err(self.err(start, "unterminated JSON string"))
    }

    fn parse_hex4(&mut self) -> Result<u16, ValueError> {
        let start = self.pos;
        if self.pos + 4 > self.bytes.len() {
            return Err(self.err(start, "incomplete `\\uXXXX` escape"));
        }
        let hex = &self.src[self.pos..self.pos + 4];
        self.pos += 4;
        u16::from_str_radix(hex, 16).map_err(|_| self.err(start, "invalid hex in `\\uXXXX` escape"))
    }

    fn parse_number(&mut self) -> Result<Node, ValueError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        let mut is_float = false;
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let text = &self.src[start..self.pos];
        let span = (start as u32, self.pos as u32);
        if is_float {
            let f = text
                .parse::<f64>()
                .map_err(|_| self.err(start, format!("invalid number `{text}`")))?;
            Ok(Node { kind: ValueKind::Float(f), span })
        } else if let Ok(i) = text.parse::<i128>() {
            Ok(Node { kind: ValueKind::Int(i), span })
        } else {
            let f = text
                .parse::<f64>()
                .map_err(|_| self.err(start, format!("invalid number `{text}`")))?;
            Ok(Node { kind: ValueKind::Float(f), span })
        }
    }
}

// =============================================================================
// Spanned YAML 1.2 subset parser (block mappings/sequences, flow, block scalars)
// =============================================================================

#[derive(Debug, Clone)]
struct YamlLine<'a> {
    indent: usize,
    /// Byte offset in original source where content (after leading spaces) starts.
    content_start: usize,
    content: &'a str,
    raw_start: usize,
    raw: &'a str,
}

fn strip_yaml_comment(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if in_double => {
                i += 2;
                continue;
            }
            b'"' if !in_single => in_double = !in_double,
            b'\'' if !in_double => in_single = !in_single,
            b'#' if !in_single
                && !in_double
                && (i == 0 || bytes[i - 1] == b' ' || bytes[i - 1] == b'\t') =>
            {
                return s[..i].trim_end();
            }
            _ => {}
        }
        i += 1;
    }
    s.trim_end()
}

/// Find the byte index of `: ` (or trailing `:`) outside quotes/flow brackets.
fn find_mapping_colon(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut in_single = false;
    let mut in_double = false;
    let mut depth = 0i32;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if in_double => {
                i += 2;
                continue;
            }
            b'"' if !in_single => in_double = !in_double,
            b'\'' if !in_double => in_single = !in_single,
            b'[' | b'{' if !in_single && !in_double => depth += 1,
            b']' | b'}' if !in_single && !in_double => depth -= 1,
            b':' if !in_single
                && !in_double
                && depth == 0
                && (i + 1 == bytes.len() || bytes[i + 1] == b' ' || bytes[i + 1] == b'\t') =>
            {
                return Some(i);
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn parse_yaml(src: &str) -> Result<Node, ValueError> {
    let mut lines = Vec::new();
    let mut offset = 0usize;
    for raw in src.split('\n') {
        let raw_no_cr = raw.strip_suffix('\r').unwrap_or(raw);
        let indent = raw_no_cr.bytes().take_while(|b| *b == b' ').count();
        let trimmed = raw_no_cr[indent..].trim_end();
        lines.push(YamlLine {
            indent,
            content_start: offset + indent,
            content: trimmed,
            raw_start: offset,
            raw: raw_no_cr,
        });
        offset += raw.len() + 1;
    }
    let mut idx = 0;
    skip_ignorable(&lines, &mut idx);
    if idx < lines.len() && lines[idx].content == "---" {
        idx += 1;
        skip_ignorable(&lines, &mut idx);
    }
    if idx >= lines.len() {
        return Ok(Node { kind: ValueKind::Null, span: (0, 0) });
    }
    let base_indent = lines[idx].indent;
    parse_yaml_block(src, &lines, &mut idx, base_indent)
}

fn is_ignorable(line: &YamlLine<'_>) -> bool {
    line.content.is_empty() || line.content.starts_with('#')
}

fn skip_ignorable(lines: &[YamlLine<'_>], idx: &mut usize) {
    while *idx < lines.len() && is_ignorable(&lines[*idx]) {
        *idx += 1;
    }
}

fn parse_yaml_block(
    src: &str,
    lines: &[YamlLine<'_>],
    idx: &mut usize,
    min_indent: usize,
) -> Result<Node, ValueError> {
    skip_ignorable(lines, idx);
    if *idx >= lines.len() {
        let end = src.len() as u32;
        return Ok(Node { kind: ValueKind::Null, span: (end, end) });
    }
    let line = &lines[*idx];
    let stripped = strip_yaml_comment(line.content);
    if stripped == "-" || stripped.starts_with("- ") {
        parse_yaml_seq(src, lines, idx, line.indent)
    } else if stripped.starts_with('{') || stripped.starts_with('[') {
        let start = line.content_start;
        *idx += 1;
        parse_flow_inline(src, start, stripped)
    } else if find_mapping_colon(stripped).is_some() {
        parse_yaml_map(src, lines, idx, line.indent)
    } else {
        let start = line.content_start;
        let end = start + stripped.len();
        *idx += 1;
        let _ = min_indent;
        parse_yaml_scalar(stripped, (start as u32, end as u32))
    }
}

fn parse_yaml_seq(
    src: &str,
    lines: &[YamlLine<'_>],
    idx: &mut usize,
    seq_indent: usize,
) -> Result<Node, ValueError> {
    let start = lines[*idx].content_start as u32;
    let mut end = start;
    let mut items = Vec::new();
    while *idx < lines.len() {
        skip_ignorable(lines, idx);
        if *idx >= lines.len() {
            break;
        }
        let line = &lines[*idx];
        if line.indent < seq_indent || line.content == "..." {
            break;
        }
        if line.indent != seq_indent {
            return Err(ValueError {
                message: "unexpected indentation in YAML sequence".to_string(),
                span: (line.content_start as u32, (line.content_start + line.content.len()) as u32),
            });
        }
        let stripped = strip_yaml_comment(line.content);
        if !(stripped == "-" || stripped.starts_with("- ")) {
            break;
        }
        let after_dash = if stripped.len() > 1 { stripped[1..].trim_start() } else { "" };
        let after_offset = line.content_start + (stripped.len() - after_dash.len());
        *idx += 1;
        let item = if after_dash.is_empty() {
            skip_ignorable(lines, idx);
            if *idx < lines.len() && lines[*idx].indent > seq_indent {
                let child_indent = lines[*idx].indent;
                parse_yaml_block(src, lines, idx, child_indent)?
            } else {
                Node {
                    kind: ValueKind::Null,
                    span: (line.content_start as u32, (line.content_start + 1) as u32),
                }
            }
        } else if let Some(colon) = find_mapping_colon(after_dash) {
            // Inline mapping starting on the `- key: val` line!
            let item_indent = after_offset - line.raw_start;
            let (k, kspan, v) = parse_yaml_map_entry(
                src,
                lines,
                idx,
                item_indent,
                after_offset,
                after_dash,
                colon,
            )?;
            let mut entries = vec![(k, kspan, v)];
            let mut map_end = entries[0].2.span.1;
            while *idx < lines.len() {
                skip_ignorable(lines, idx);
                if *idx >= lines.len() || lines[*idx].indent < item_indent {
                    break;
                }
                if lines[*idx].indent != item_indent {
                    break;
                }
                let l = &lines[*idx];
                let st = strip_yaml_comment(l.content);
                let Some(c) = find_mapping_colon(st) else { break };
                *idx += 1;
                let (k2, ks2, v2) =
                    parse_yaml_map_entry(src, lines, idx, item_indent, l.content_start, st, c)?;
                map_end = v2.span.1;
                entries.push((k2, ks2, v2));
            }
            Node { kind: ValueKind::Object(entries), span: (after_offset as u32, map_end) }
        } else if after_dash.starts_with('{') || after_dash.starts_with('[') {
            parse_flow_inline(src, after_offset, after_dash)?
        } else if after_dash == "|" || after_dash == "|-" || after_dash == ">" || after_dash == ">-"
        {
            parse_block_scalar(lines, idx, seq_indent, after_dash, after_offset)
        } else {
            parse_yaml_scalar(
                after_dash,
                (after_offset as u32, (after_offset + after_dash.len()) as u32),
            )?
        };
        end = item.span.1;
        items.push(item);
    }
    Ok(Node { kind: ValueKind::Array(items), span: (start, end) })
}

fn parse_yaml_map(
    src: &str,
    lines: &[YamlLine<'_>],
    idx: &mut usize,
    map_indent: usize,
) -> Result<Node, ValueError> {
    let start = lines[*idx].content_start as u32;
    let mut end = start;
    let mut entries = Vec::new();
    while *idx < lines.len() {
        skip_ignorable(lines, idx);
        if *idx >= lines.len() {
            break;
        }
        let line = &lines[*idx];
        if line.indent < map_indent || line.content == "..." {
            break;
        }
        if line.indent != map_indent {
            return Err(ValueError {
                message: "unexpected indentation in YAML mapping".to_string(),
                span: (line.content_start as u32, (line.content_start + line.content.len()) as u32),
            });
        }
        let stripped = strip_yaml_comment(line.content);
        let Some(colon) = find_mapping_colon(stripped) else {
            return Err(ValueError {
                message: format!("expected `key: value` in YAML mapping, found `{stripped}`"),
                span: (line.content_start as u32, (line.content_start + stripped.len()) as u32),
            });
        };
        *idx += 1;
        let (key, kspan, val) =
            parse_yaml_map_entry(src, lines, idx, map_indent, line.content_start, stripped, colon)?;
        end = val.span.1;
        entries.push((key, kspan, val));
    }
    Ok(Node { kind: ValueKind::Object(entries), span: (start, end) })
}

fn parse_yaml_map_entry(
    src: &str,
    lines: &[YamlLine<'_>],
    idx: &mut usize,
    map_indent: usize,
    line_start: usize,
    stripped: &str,
    colon: usize,
) -> Result<(String, Span, Node), ValueError> {
    let raw_key = stripped[..colon].trim();
    let key_span = (line_start as u32, (line_start + colon) as u32);
    let key = unquote_yaml_key(raw_key, key_span)?;
    let rest_raw = &stripped[colon + 1..];
    let rest = rest_raw.trim_start();
    let val_start = line_start + colon + 1 + (rest_raw.len() - rest.len());

    let val = if rest.is_empty() {
        skip_ignorable(lines, idx);
        if *idx < lines.len() {
            let next = &lines[*idx];
            let next_stripped = strip_yaml_comment(next.content);
            if next.indent > map_indent
                || (next.indent == map_indent
                    && (next_stripped == "-" || next_stripped.starts_with("- ")))
            {
                let child_indent = next.indent;
                parse_yaml_block(src, lines, idx, child_indent)?
            } else {
                Node { kind: ValueKind::Null, span: key_span }
            }
        } else {
            Node { kind: ValueKind::Null, span: key_span }
        }
    } else if rest == "|"
        || rest == "|-"
        || rest == "|+"
        || rest == ">"
        || rest == ">-"
        || rest == ">+"
    {
        parse_block_scalar(lines, idx, map_indent, rest, val_start)
    } else if rest.starts_with('{') || rest.starts_with('[') {
        parse_flow_inline(src, val_start, rest)?
    } else {
        parse_yaml_scalar(rest, (val_start as u32, (val_start + rest.len()) as u32))?
    };
    Ok((key, key_span, val))
}

fn parse_block_scalar(
    lines: &[YamlLine<'_>],
    idx: &mut usize,
    parent_indent: usize,
    indicator: &str,
    start: usize,
) -> Node {
    let folded = indicator.starts_with('>');
    let strip_final = indicator.ends_with('-');
    let mut block_indent: Option<usize> = None;
    let mut out = String::new();
    let mut end = start;
    while *idx < lines.len() {
        let line = &lines[*idx];
        if line.raw.trim().is_empty() {
            out.push('\n');
            end = line.raw_start + line.raw.len();
            *idx += 1;
            continue;
        }
        if line.indent <= parent_indent {
            break;
        }
        let bi = *block_indent.get_or_insert(line.indent);
        let slice_from = bi.min(line.raw.len());
        let text = &line.raw[slice_from..];
        if !out.is_empty() && !out.ends_with('\n') {
            out.push(if folded { ' ' } else { '\n' });
        }
        out.push_str(text);
        end = line.raw_start + line.raw.len();
        *idx += 1;
    }
    if strip_final {
        while out.ends_with('\n') {
            out.pop();
        }
    } else if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    Node { kind: ValueKind::Str(out), span: (start as u32, end as u32) }
}

fn parse_flow_inline(src: &str, offset: usize, text: &str) -> Result<Node, ValueError> {
    // Flow syntax `{ a: 1, "b": [2, 3] }` or `[1, "two", true]`.
    let mut p = FlowParser { src, base: offset, bytes: text.as_bytes(), pos: 0 };
    p.parse_value()
}

struct FlowParser<'a> {
    src: &'a str,
    base: usize,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> FlowParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn span(&self, start: usize, end: usize) -> Span {
        ((self.base + start) as u32, (self.base + end) as u32)
    }

    fn parse_value(&mut self) -> Result<Node, ValueError> {
        self.skip_ws();
        let start = self.pos;
        match self.peek() {
            Some(b'[') => {
                self.pos += 1;
                let mut items = Vec::new();
                self.skip_ws();
                if self.peek() == Some(b']') {
                    self.pos += 1;
                    return Ok(Node {
                        kind: ValueKind::Array(items),
                        span: self.span(start, self.pos),
                    });
                }
                loop {
                    items.push(self.parse_value()?);
                    self.skip_ws();
                    match self.peek() {
                        Some(b',') => {
                            self.pos += 1;
                            self.skip_ws();
                            if self.peek() == Some(b']') {
                                self.pos += 1;
                                break;
                            }
                        }
                        Some(b']') => {
                            self.pos += 1;
                            break;
                        }
                        _ => {
                            return Err(ValueError {
                                message: "expected `,` or `]` in YAML flow sequence".to_string(),
                                span: self.span(self.pos, self.pos + 1),
                            });
                        }
                    }
                }
                Ok(Node { kind: ValueKind::Array(items), span: self.span(start, self.pos) })
            }
            Some(b'{') => {
                self.pos += 1;
                let mut entries = Vec::new();
                self.skip_ws();
                if self.peek() == Some(b'}') {
                    self.pos += 1;
                    return Ok(Node {
                        kind: ValueKind::Object(entries),
                        span: self.span(start, self.pos),
                    });
                }
                loop {
                    self.skip_ws();
                    let kstart = self.pos;
                    let key_node = self.parse_flow_atom(true)?;
                    let kspan = self.span(kstart, self.pos);
                    let key = match key_node.kind {
                        ValueKind::Str(s) => s,
                        ValueKind::Int(i) => i.to_string(),
                        ValueKind::Bool(b) => b.to_string(),
                        _ => {
                            return Err(ValueError {
                                message: "expected string key in YAML flow mapping".to_string(),
                                span: kspan,
                            });
                        }
                    };
                    self.skip_ws();
                    if self.peek() != Some(b':') {
                        return Err(ValueError {
                            message: "expected `:` in YAML flow mapping".to_string(),
                            span: self.span(self.pos, self.pos + 1),
                        });
                    }
                    self.pos += 1;
                    let val = self.parse_value()?;
                    entries.push((key, kspan, val));
                    self.skip_ws();
                    match self.peek() {
                        Some(b',') => {
                            self.pos += 1;
                            self.skip_ws();
                            if self.peek() == Some(b'}') {
                                self.pos += 1;
                                break;
                            }
                        }
                        Some(b'}') => {
                            self.pos += 1;
                            break;
                        }
                        _ => {
                            return Err(ValueError {
                                message: "expected `,` or `}` in YAML flow mapping".to_string(),
                                span: self.span(self.pos, self.pos + 1),
                            });
                        }
                    }
                }
                Ok(Node { kind: ValueKind::Object(entries), span: self.span(start, self.pos) })
            }
            Some(_) => self.parse_flow_atom(false),
            None => Err(ValueError {
                message: "unexpected end of YAML flow value".to_string(),
                span: self.span(start, start),
            }),
        }
    }

    fn parse_flow_atom(&mut self, stop_colon: bool) -> Result<Node, ValueError> {
        self.skip_ws();
        let start = self.pos;
        match self.peek() {
            Some(b'"') => {
                let mut jp = JsonParser::new(&self.src[self.base + self.pos..]);
                let (s, sp) = jp.parse_string().map_err(|e| ValueError {
                    message: e.message,
                    span: self.span(start, self.pos + 1),
                })?;
                self.pos += (sp.1 - sp.0) as usize;
                Ok(Node { kind: ValueKind::Str(s), span: self.span(start, self.pos) })
            }
            Some(b'\'') => {
                self.pos += 1;
                let mut out = String::new();
                while self.pos < self.bytes.len() {
                    if self.bytes[self.pos] == b'\'' {
                        if self.bytes.get(self.pos + 1) == Some(&b'\'') {
                            out.push('\'');
                            self.pos += 2;
                        } else {
                            self.pos += 1;
                            return Ok(Node {
                                kind: ValueKind::Str(out),
                                span: self.span(start, self.pos),
                            });
                        }
                    } else {
                        let ch = self.src[self.base + self.pos..].chars().next().unwrap();
                        out.push(ch);
                        self.pos += ch.len_utf8();
                    }
                }
                Err(ValueError {
                    message: "unterminated single-quoted YAML string".to_string(),
                    span: self.span(start, self.pos),
                })
            }
            _ => {
                while self.pos < self.bytes.len() {
                    let b = self.bytes[self.pos];
                    if matches!(b, b',' | b']' | b'}') || (stop_colon && b == b':') {
                        break;
                    }
                    self.pos += 1;
                }
                let text = std::str::from_utf8(&self.bytes[start..self.pos]).unwrap_or("").trim();
                parse_yaml_scalar(text, self.span(start, self.pos))
            }
        }
    }
}

fn unquote_yaml_key(raw: &str, span: Span) -> Result<String, ValueError> {
    if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        let mut jp = JsonParser::new(raw);
        let (s, _) = jp.parse_string().map_err(|e| ValueError { message: e.message, span })?;
        Ok(s)
    } else if raw.starts_with('\'') && raw.ends_with('\'') && raw.len() >= 2 {
        Ok(raw[1..raw.len() - 1].replace("''", "'"))
    } else {
        Ok(raw.to_string())
    }
}

fn parse_yaml_scalar(raw: &str, span: Span) -> Result<Node, ValueError> {
    if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        let mut jp = JsonParser::new(raw);
        let (s, _) = jp.parse_string().map_err(|e| ValueError { message: e.message, span })?;
        return Ok(Node { kind: ValueKind::Str(s), span });
    }
    if raw.starts_with('\'') && raw.ends_with('\'') && raw.len() >= 2 {
        return Ok(Node { kind: ValueKind::Str(raw[1..raw.len() - 1].replace("''", "'")), span });
    }
    match raw {
        "null" | "Null" | "NULL" | "~" => return Ok(Node { kind: ValueKind::Null, span }),
        "true" | "True" | "TRUE" => return Ok(Node { kind: ValueKind::Bool(true), span }),
        "false" | "False" | "FALSE" => return Ok(Node { kind: ValueKind::Bool(false), span }),
        _ => {}
    }
    if let Ok(i) = raw.parse::<i128>() {
        return Ok(Node { kind: ValueKind::Int(i), span });
    }
    if (raw.contains('.') || raw.contains('e') || raw.contains('E'))
        && !raw.starts_with('.')
        && let Ok(f) = raw.parse::<f64>()
        && f.is_finite()
    {
        return Ok(Node { kind: ValueKind::Float(f), span });
    }
    Ok(Node { kind: ValueKind::Str(raw.to_string()), span })
}
