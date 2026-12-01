// Small helpers for laying out text in columns.

fn spaces(count: usize) -> String {
    " ".repeat(count)
}

/// `text` with spaces in front until it is `width` bytes wide.
pub fn pad_left(text: &str, width: usize) -> String {
    if text.len() >= width {
        return text.to_string();
    }
    let mut out = spaces(width - text.len());
    out.push_str(text);
    out
}

/// `text` with spaces after it until it is `width` bytes wide.
pub fn pad_right(text: &str, width: usize) -> String {
    let mut out = text.to_string();
    if text.len() < width {
        out.push_str(spaces(width - text.len()).as_str());
    }
    out
}

/// Every word with its first letter in upper case.
pub fn title_case(text: &str) -> String {
    let mut out = String::new();
    let mut start_of_word = true;
    for b in text.bytes() {
        if start_of_word && b >= 97 && b <= 122 {
            out.push((b - 32) as char);
        } else {
            out.push(b as char);
        }
        start_of_word = b == 32;
    }
    out
}

/// Break `text` at spaces into lines of at most `width` bytes; a longer word gets its own line.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.len() + 1 + word.len() > width {
            lines.push(replace_with_empty(&mut line));
        }
        if !line.is_empty() {
            line.push_str(" ");
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

fn replace_with_empty(line: &mut String) -> String {
    let full = line.clone();
    line.clear();
    full
}

/// One `symbol` for every `unit` in `value`.
pub fn bar(value: i64, unit: i64, symbol: &str) -> String {
    let mut out = String::new();
    let mut left = value / unit;
    while left > 0 {
        out.push_str(symbol);
        left -= 1;
    }
    out
}
