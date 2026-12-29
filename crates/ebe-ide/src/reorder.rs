//! Putting the fields of a struct in another order, each with what is written about it.

use ebe_sema::ty::Span;
use ebe_syntax::{AstNode, SyntaxElement as Element, SyntaxKind, ast};

fn start(element: &Element) -> usize {
    u32::from(element.text_range().start()) as usize
}

fn end(element: &Element) -> usize {
    u32::from(element.text_range().end()) as usize
}

/// Where the line ends that the elements from `from` on are on, and whether a comma is on
/// it: after the newline that follows only commas and comments. `None` when something else
/// is on the line, or a comment on it runs over its end.
fn rest_of_line(elements: &[Element], from: usize, text: &str) -> Option<(usize, bool)> {
    let mut comma = false;
    for element in &elements[from..] {
        match element.kind() {
            SyntaxKind::COMMA => comma = true,
            SyntaxKind::COMMENT if !text[start(element)..end(element)].contains('\n') => {}
            SyntaxKind::WHITESPACE => {
                if let Some(at) = text[start(element)..end(element)].find('\n') {
                    return Some((start(element) + at + 1, comma));
                }
            }
            _ => return None,
        }
    }
    None
}

/// The edit that puts the fields of the struct in the order of `order`, which names each
/// of them once.
///
/// A field moves with the comments above it, its attributes, and a comment after it on
/// its line. Blank lines between fields are not kept: they grouped the old order. A list
/// on one line stays on one line. `None` when the list is laid out in a way this cannot
/// take apart: two fields on a line of a list of several lines, a comment inside a list
/// on one line, a field left out by `#[cfg]` (`order` does not name it).
pub(crate) fn reorder_fields(
    text: &str,
    item: &ast::Struct,
    order: &[String],
) -> Option<(Span, String)> {
    let list = item.syntax().children().find(|c| c.kind() == SyntaxKind::FIELD_LIST)?;
    let elements: Vec<Element> = list.children_with_tokens().collect();
    let fields: Vec<(usize, String)> = elements
        .iter()
        .enumerate()
        .filter_map(|(at, element)| {
            let field = ast::Field::cast(element.as_node()?.clone())?;
            Some((at, field.name()?.text()))
        })
        .collect();
    let places: Vec<usize> = order
        .iter()
        .map(|name| fields.iter().position(|(_, n)| n == name))
        .collect::<Option<_>>()?;
    let mut seen = places.clone();
    seen.sort_unstable();
    seen.dedup();
    if seen.len() != fields.len() || order.len() != fields.len() {
        return None;
    }
    if places.iter().enumerate().all(|(new, old)| new == *old) {
        return None;
    }
    let whole = (u32::from(list.text_range().start()), u32::from(list.text_range().end()));
    let field_text = |place: usize| {
        let element = &elements[fields[place].0];
        &text[start(element)..end(element)]
    };
    let (first, last) = (fields.first()?.0, fields.last()?.0);

    if !text[whole.0 as usize..whole.1 as usize].contains('\n') {
        let comment = list.descendants_with_tokens().any(|e| e.kind() == SyntaxKind::COMMENT);
        if comment {
            return None;
        }
        // from the last field on: a comma perhaps, and the brace
        let trailing_comma = elements[last + 1..].iter().any(|e| e.kind() == SyntaxKind::COMMA);
        let close = elements.last()?;
        let after = elements[last + 1..]
            .iter()
            .rfind(|e| e.kind() == SyntaxKind::COMMA)
            .map_or(end(&elements[last]), end);
        let mut out = text[whole.0 as usize..start(&elements[first])].to_string();
        out.push_str(&places.iter().map(|place| field_text(*place)).collect::<Vec<_>>().join(", "));
        if trailing_comma {
            out.push(',');
        }
        out.push_str(&text[after..end(close)]);
        return Some((whole, out));
    }

    // a list of several lines: every field with the lines that are its own
    let open = elements.iter().position(|e| e.kind() == SyntaxKind::L_BRACE)?;
    let (mut from, _) = rest_of_line(&elements, open + 1, text)?;
    let begin = from;
    let mut chunks = Vec::new();
    for (at, _) in &fields {
        let field = &elements[*at];
        if start(field) < from {
            return None;
        }
        let (to, comma) = rest_of_line(&elements, at + 1, text)?;
        let mut chunk = String::new();
        // without the blank lines above it
        let mut lines = text[from..start(field)]
            .split_inclusive('\n')
            .skip_while(|line| line.trim().is_empty())
            .peekable();
        if lines.peek().is_none() {
            // the indentation of the field itself
            chunk.push_str(text[from..start(field)].rsplit('\n').next().unwrap_or(""));
        }
        lines.for_each(|line| chunk.push_str(line));
        chunk.push_str(&text[start(field)..end(field)]);
        if !comma {
            chunk.push(',');
        }
        chunk.push_str(&text[end(field)..to]);
        chunks.push(chunk);
        from = to;
    }
    let out: String = places.iter().map(|place| chunks[*place].as_str()).collect();
    Some(((begin as u32, from as u32), out))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reordered(text: &str, order: &[&str]) -> Option<String> {
        let parse = ebe_syntax::parse(text);
        let item = parse.syntax().descendants().find_map(ast::Struct::cast).unwrap();
        let order: Vec<String> = order.iter().map(|name| name.to_string()).collect();
        let ((from, to), new) = reorder_fields(text, &item, &order)?;
        let mut out = text.to_string();
        out.replace_range(from as usize..to as usize, &new);
        Some(out)
    }

    #[test]
    fn a_field_moves_with_what_is_written_about_it() {
        let text = "/// A sample.
pub struct Sample { // what it holds
    /// Whether it is set.
    flag: bool, // rarely

    // where the next one is,
    // if there is one
    #[cfg(unix)]
    pub next: *u8,
    /* a small
       number */
    small: u8
    // nothing more
}
";
        assert_eq!(
            reordered(text, &["next", "flag", "small"]).unwrap(),
            "/// A sample.
pub struct Sample { // what it holds
    // where the next one is,
    // if there is one
    #[cfg(unix)]
    pub next: *u8,
    /// Whether it is set.
    flag: bool, // rarely
    /* a small
       number */
    small: u8,
    // nothing more
}
"
        );
        assert_eq!(
            reordered(text, &["small", "next", "flag"]).unwrap(),
            "/// A sample.
pub struct Sample { // what it holds
    /* a small
       number */
    small: u8,
    // where the next one is,
    // if there is one
    #[cfg(unix)]
    pub next: *u8,
    /// Whether it is set.
    flag: bool, // rarely
    // nothing more
}
"
        );
    }

    #[test]
    fn a_list_on_one_line_stays_on_one_line() {
        assert_eq!(
            reordered(
                "struct Sample { flag: bool, next: *u8, small: u8 }\n",
                &["next", "flag", "small"]
            )
            .unwrap(),
            "struct Sample { next: *u8, flag: bool, small: u8 }\n"
        );
        assert_eq!(
            reordered("struct Pair<A>{a: Vec<A>,b: u8,}", &["b", "a"]).unwrap(),
            "struct Pair<A>{b: u8, a: Vec<A>,}"
        );
    }

    #[test]
    fn line_endings_and_blank_lines() {
        assert_eq!(
            reordered("struct Sample {\r\n    a: u8,\r\n\r\n    b: u64\r\n}\r\n", &["b", "a"])
                .unwrap(),
            "struct Sample {\r\n    b: u64,\r\n    a: u8,\r\n}\r\n"
        );
    }

    #[test]
    fn a_list_that_cannot_be_taken_apart_is_left() {
        // two fields on a line of a list of several lines
        assert_eq!(
            reordered("struct Sample {\n    a: u8, b: u64,\n    c: u8,\n}\n", &["b", "a", "c"]),
            None
        );
        assert_eq!(reordered("struct Sample { a: u8,\n    b: u64,\n}\n", &["b", "a"]), None);
        assert_eq!(reordered("struct Sample {\n    a: u8,\n    b: u64 }\n", &["b", "a"]), None);
        // a comment in a list on one line
        assert_eq!(reordered("struct Sample { a: u8, /* wide */ b: u64 }\n", &["b", "a"]), None);
        // a comment that runs over the end of a field's line
        assert_eq!(
            reordered(
                "struct Sample {\n    a: u8, /* one\n    two */\n    b: u64,\n}\n",
                &["b", "a"]
            ),
            None
        );
        // the order does not name every field, or names one that is not there
        assert_eq!(
            reordered("struct Sample {\n    a: u8,\n    b: u64,\n    c: u8,\n}\n", &["b", "a"]),
            None
        );
        assert_eq!(reordered("struct Sample {\n    a: u8,\n    b: u64,\n}\n", &["b", "x"]), None);
        // nothing to do
        assert_eq!(reordered("struct Sample {\n    a: u8,\n    b: u64,\n}\n", &["a", "b"]), None);
    }
}
