//! Compile-time regex validator and Thompson NFA bytecode compiler.
//!
//! OpenAPI 3.1 / JSON Schema `pattern` strings are validated at compile time and lowered to
//! compact bytecode executed by a linear-time Thompson NFA VM in `core/schema/nfa.ebe`
//! (and mirrored by `matches` here for compile-time literal checks and tests).

pub const OP_MATCH: u8 = 0;
pub const OP_CHAR: u8 = 1;
pub const OP_ANY: u8 = 2;
pub const OP_CLASS: u8 = 3;
pub const OP_JMP: u8 = 4;
pub const OP_SPLIT: u8 = 5;
pub const OP_ANCHOR_START: u8 = 6;
pub const OP_ANCHOR_END: u8 = 7;
pub const OP_ANY_ALL: u8 = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegexError {
    pub message: String,
    pub offset: usize,
}

impl std::fmt::Display for RegexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at offset {}", self.message, self.offset)
    }
}

#[derive(Debug, Clone)]
enum Ast {
    Empty,
    Char(char),
    Any,
    Class { negated: bool, ranges: Vec<(u32, u32)> },
    AnchorStart,
    AnchorEnd,
    Concat(Vec<Ast>),
    Alt(Vec<Ast>),
    Repeat { inner: Box<Ast>, min: u32, max: Option<u32> },
}

struct Parser<'a> {
    chars: Vec<(usize, char)>,
    pos: usize,
    _src: &'a str,
}

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Self {
        Self { chars: src.char_indices().collect(), pos: 0, _src: src }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).map(|(_, c)| *c)
    }

    fn offset(&self) -> usize {
        self.chars.get(self.pos).map(|(o, _)| *o).unwrap_or(self._src.len())
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += 1;
        Some(c)
    }

    fn err(&self, message: impl Into<String>) -> RegexError {
        RegexError { message: message.into(), offset: self.offset() }
    }

    fn parse_alt(&mut self) -> Result<Ast, RegexError> {
        let mut branches = vec![self.parse_concat()?];
        while self.peek() == Some('|') {
            self.bump();
            branches.push(self.parse_concat()?);
        }
        if branches.len() == 1 { Ok(branches.pop().unwrap()) } else { Ok(Ast::Alt(branches)) }
    }

    fn parse_concat(&mut self) -> Result<Ast, RegexError> {
        let mut parts = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            parts.push(self.parse_quantified()?);
        }
        match parts.len() {
            0 => Ok(Ast::Empty),
            1 => Ok(parts.pop().unwrap()),
            _ => Ok(Ast::Concat(parts)),
        }
    }

    fn parse_quantified(&mut self) -> Result<Ast, RegexError> {
        let atom = self.parse_atom()?;
        let Some(c) = self.peek() else { return Ok(atom) };
        let (min, max) = match c {
            '?' => {
                self.bump();
                (0, Some(1))
            }
            '*' => {
                self.bump();
                (0, None)
            }
            '+' => {
                self.bump();
                (1, None)
            }
            '{' => self.parse_braced_quant()?,
            _ => return Ok(atom),
        };
        // Optional non-greedy `?` modifier: Thompson NFA boolean match is unaffected.
        if self.peek() == Some('?') {
            self.bump();
        }
        if matches!(self.peek(), Some('?' | '*' | '+' | '{')) {
            return Err(self.err("nested quantifier without grouping"));
        }
        Ok(Ast::Repeat { inner: Box::new(atom), min, max })
    }

    fn parse_braced_quant(&mut self) -> Result<(u32, Option<u32>), RegexError> {
        let start = self.offset();
        self.bump(); // '{'
        let min = self.parse_uint().ok_or_else(|| RegexError {
            message: "expected quantifier count after `{`".to_string(),
            offset: start,
        })?;
        let max = if self.peek() == Some(',') {
            self.bump();
            if self.peek() == Some('}') {
                None
            } else {
                Some(self.parse_uint().ok_or_else(|| self.err("expected upper bound in `{m,n}`"))?)
            }
        } else {
            Some(min)
        };
        if self.bump() != Some('}') {
            return Err(self.err("unclosed `{` quantifier"));
        }
        if let Some(mx) = max {
            if mx < min {
                return Err(RegexError {
                    message: format!("quantifier range {{{min},{mx}}} has min > max"),
                    offset: start,
                });
            }
            if mx > 128 {
                return Err(RegexError {
                    message: format!(
                        "quantifier upper bound {mx} exceeds compile-time limit (128)"
                    ),
                    offset: start,
                });
            }
        } else if min > 128 {
            return Err(RegexError {
                message: format!("quantifier lower bound {min} exceeds compile-time limit (128)"),
                offset: start,
            });
        }
        Ok((min, max))
    }

    fn parse_uint(&mut self) -> Option<u32> {
        let mut val: u32 = 0;
        let mut any = false;
        while let Some(c) = self.peek() {
            if let Some(d) = c.to_digit(10) {
                any = true;
                val = val.saturating_mul(10).saturating_add(d);
                self.bump();
            } else {
                break;
            }
        }
        any.then_some(val)
    }

    fn parse_atom(&mut self) -> Result<Ast, RegexError> {
        let c = self.peek().ok_or_else(|| self.err("unexpected end of pattern"))?;
        match c {
            '^' => {
                self.bump();
                Ok(Ast::AnchorStart)
            }
            '$' => {
                self.bump();
                Ok(Ast::AnchorEnd)
            }
            '.' => {
                self.bump();
                Ok(Ast::Any)
            }
            '(' => {
                self.bump();
                // Support non-capturing `(?:...)` cleanly
                if self.peek() == Some('?') {
                    self.bump();
                    if self.bump() != Some(':') {
                        return Err(self.err(
                            "only `(?:...)` non-capturing groups are supported in schema patterns",
                        ));
                    }
                }
                let inner = self.parse_alt()?;
                if self.bump() != Some(')') {
                    return Err(self.err("unclosed `(` in pattern"));
                }
                Ok(inner)
            }
            '[' => self.parse_class(),
            '\\' => self.parse_escape(false),
            '*' | '+' | '?' | '{' | '}' => Err(self.err(format!("unexpected quantifier `{c}`"))),
            _ => {
                self.bump();
                Ok(Ast::Char(c))
            }
        }
    }

    fn parse_class(&mut self) -> Result<Ast, RegexError> {
        let start = self.offset();
        self.bump(); // '['
        let negated = if self.peek() == Some('^') {
            self.bump();
            true
        } else {
            false
        };
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        let mut first = true;
        while let Some(c) = self.peek() {
            if c == ']' && !first {
                self.bump();
                if ranges.len() > 250 {
                    return Err(RegexError {
                        message: "character class has too many ranges".to_string(),
                        offset: start,
                    });
                }
                return Ok(Ast::Class { negated, ranges });
            }
            first = false;
            if c == '\\' {
                let esc = self.parse_escape(true)?;
                match esc {
                    Ast::Char(ch) => {
                        let lo = ch as u32;
                        if self.peek() == Some('-')
                            && self.chars.get(self.pos + 1).map(|(_, x)| *x) != Some(']')
                        {
                            self.bump();
                            let hi = self.parse_class_single_char()? as u32;
                            if hi < lo {
                                return Err(self.err("character class range is reversed"));
                            }
                            ranges.push((lo, hi));
                        } else {
                            ranges.push((lo, lo));
                        }
                    }
                    Ast::Class { negated: false, ranges: rs } => ranges.extend(rs),
                    Ast::Class { negated: true, .. } => {
                        return Err(
                            self.err("negated shorthand class inside `[...]` is not supported")
                        );
                    }
                    _ => unreachable!(),
                }
            } else {
                self.bump();
                let lo = c as u32;
                if self.peek() == Some('-')
                    && self.chars.get(self.pos + 1).map(|(_, x)| *x) != Some(']')
                {
                    self.bump();
                    let hi = self.parse_class_single_char()? as u32;
                    if hi < lo {
                        return Err(self.err("character class range is reversed"));
                    }
                    ranges.push((lo, hi));
                } else {
                    ranges.push((lo, lo));
                }
            }
        }
        Err(RegexError { message: "unclosed `[` character class".to_string(), offset: start })
    }

    fn parse_class_single_char(&mut self) -> Result<char, RegexError> {
        let c = self.peek().ok_or_else(|| self.err("unclosed character class range"))?;
        if c == '\\' {
            match self.parse_escape(true)? {
                Ast::Char(ch) => Ok(ch),
                _ => Err(self.err("shorthand class cannot be a range endpoint")),
            }
        } else {
            self.bump();
            Ok(c)
        }
    }

    fn parse_escape(&mut self, in_class: bool) -> Result<Ast, RegexError> {
        self.bump(); // '\'
        let c = self.bump().ok_or_else(|| self.err("trailing backslash in pattern"))?;
        Ok(match c {
            'd' => Ast::Class { negated: false, ranges: vec![('0' as u32, '9' as u32)] },
            'D' => Ast::Class { negated: true, ranges: vec![('0' as u32, '9' as u32)] },
            'w' => Ast::Class {
                negated: false,
                ranges: vec![
                    ('0' as u32, '9' as u32),
                    ('A' as u32, 'Z' as u32),
                    ('_' as u32, '_' as u32),
                    ('a' as u32, 'z' as u32),
                ],
            },
            'W' => Ast::Class {
                negated: true,
                ranges: vec![
                    ('0' as u32, '9' as u32),
                    ('A' as u32, 'Z' as u32),
                    ('_' as u32, '_' as u32),
                    ('a' as u32, 'z' as u32),
                ],
            },
            's' => Ast::Class {
                negated: false,
                ranges: vec![('\t' as u32, '\r' as u32), (' ' as u32, ' ' as u32)],
            },
            'S' => Ast::Class {
                negated: true,
                ranges: vec![('\t' as u32, '\r' as u32), (' ' as u32, ' ' as u32)],
            },
            'n' => Ast::Char('\n'),
            'r' => Ast::Char('\r'),
            't' => Ast::Char('\t'),
            '0'..='9' if !in_class => {
                return Err(
                    self.err("backreferences are not supported in linear-time schema patterns")
                );
            }
            'x' => {
                let code = self.parse_hex(2)?;
                let ch = char::from_u32(code).ok_or_else(|| self.err("invalid hex escape"))?;
                Ast::Char(ch)
            }
            'u' => {
                let code = self.parse_hex(4)?;
                let ch = char::from_u32(code).ok_or_else(|| self.err("invalid unicode escape"))?;
                Ast::Char(ch)
            }
            other => Ast::Char(other),
        })
    }

    fn parse_hex(&mut self, digits: usize) -> Result<u32, RegexError> {
        let mut val = 0u32;
        for _ in 0..digits {
            let c = self.bump().ok_or_else(|| self.err("incomplete hex escape"))?;
            let d = c.to_digit(16).ok_or_else(|| self.err("invalid hex digit in escape"))?;
            val = (val << 4) | d;
        }
        Ok(val)
    }
}

struct Emitter {
    code: Vec<u8>,
}

impl Emitter {
    fn new() -> Self {
        Self { code: Vec::new() }
    }

    fn pc(&self) -> Result<u16, RegexError> {
        u16::try_from(self.code.len()).map_err(|_| RegexError {
            message: "compiled pattern exceeds 64 KiB bytecode limit".to_string(),
            offset: 0,
        })
    }

    fn emit_u8(&mut self, v: u8) {
        self.code.push(v);
    }

    fn emit_u16(&mut self, v: u16) {
        self.code.extend_from_slice(&v.to_le_bytes());
    }

    fn emit_u32(&mut self, v: u32) {
        self.code.extend_from_slice(&v.to_le_bytes());
    }

    fn patch_u16(&mut self, at: usize, v: u16) {
        let bytes = v.to_le_bytes();
        self.code[at] = bytes[0];
        self.code[at + 1] = bytes[1];
    }

    fn emit(&mut self, ast: &Ast) -> Result<(), RegexError> {
        match ast {
            Ast::Empty => {}
            Ast::Char(c) => {
                self.emit_u8(OP_CHAR);
                self.emit_u32(*c as u32);
            }
            Ast::Any => self.emit_u8(OP_ANY),
            Ast::AnchorStart => self.emit_u8(OP_ANCHOR_START),
            Ast::AnchorEnd => self.emit_u8(OP_ANCHOR_END),
            Ast::Class { negated, ranges } => {
                self.emit_u8(OP_CLASS);
                self.emit_u8(u8::from(*negated));
                self.emit_u8(ranges.len() as u8);
                for (lo, hi) in ranges {
                    self.emit_u32(*lo);
                    self.emit_u32(*hi);
                }
            }
            Ast::Concat(parts) => {
                for p in parts {
                    self.emit(p)?;
                }
            }
            Ast::Alt(branches) => {
                let mut end_jmps = Vec::new();
                for (idx, branch) in branches.iter().enumerate() {
                    let is_last = idx + 1 == branches.len();
                    if is_last {
                        self.emit(branch)?;
                    } else {
                        self.emit_u8(OP_SPLIT);
                        let a_slot = self.code.len();
                        self.emit_u16(0);
                        let b_slot = self.code.len();
                        self.emit_u16(0);
                        let a_pc = self.pc()?;
                        self.patch_u16(a_slot, a_pc);
                        self.emit(branch)?;
                        self.emit_u8(OP_JMP);
                        let end_slot = self.code.len();
                        self.emit_u16(0);
                        end_jmps.push(end_slot);
                        let b_pc = self.pc()?;
                        self.patch_u16(b_slot, b_pc);
                    }
                }
                let end_pc = self.pc()?;
                for slot in end_jmps {
                    self.patch_u16(slot, end_pc);
                }
            }
            Ast::Repeat { inner, min, max } => {
                for _ in 0..*min {
                    self.emit(inner)?;
                }
                match max {
                    Some(mx) => {
                        for _ in *min..*mx {
                            self.emit_u8(OP_SPLIT);
                            let body_slot = self.code.len();
                            self.emit_u16(0);
                            let skip_slot = self.code.len();
                            self.emit_u16(0);
                            let body_pc = self.pc()?;
                            self.patch_u16(body_slot, body_pc);
                            self.emit(inner)?;
                            let skip_pc = self.pc()?;
                            self.patch_u16(skip_slot, skip_pc);
                        }
                    }
                    None => {
                        let loop_pc = self.pc()?;
                        self.emit_u8(OP_SPLIT);
                        let body_slot = self.code.len();
                        self.emit_u16(0);
                        let exit_slot = self.code.len();
                        self.emit_u16(0);
                        let body_pc = self.pc()?;
                        self.patch_u16(body_slot, body_pc);
                        self.emit(inner)?;
                        self.emit_u8(OP_JMP);
                        self.emit_u16(loop_pc);
                        let exit_pc = self.pc()?;
                        self.patch_u16(exit_slot, exit_pc);
                    }
                }
            }
        }
        Ok(())
    }
}

/// Validate `pattern` and compile it to linear-time Thompson NFA bytecode.
///
/// Matches OpenAPI / JSON Schema (ECMA-262) semantics: unanchored search unless `^` / `$`
/// are written in the pattern.
pub fn compile(pattern: &str) -> Result<Vec<u8>, RegexError> {
    let mut parser = Parser::new(pattern);
    let ast = parser.parse_alt()?;
    if parser.peek().is_some() {
        return Err(parser.err("unexpected trailing character in pattern"));
    }
    let mut em = Emitter::new();
    // Unanchored search prefix: `(?s:.)*?`
    // 0: SPLIT body(9), step(5)
    // 5: ANY_ALL
    // 6: JMP 0
    // 9: <body...>
    em.emit_u8(OP_SPLIT);
    let body_slot = em.code.len();
    em.emit_u16(0);
    let step_slot = em.code.len();
    em.emit_u16(0);
    let step_pc = em.pc()?;
    em.patch_u16(step_slot, step_pc);
    em.emit_u8(OP_ANY_ALL);
    em.emit_u8(OP_JMP);
    em.emit_u16(0);
    let body_pc = em.pc()?;
    em.patch_u16(body_slot, body_pc);
    em.emit(&ast)?;
    em.emit_u8(OP_MATCH);
    let _ = em.pc()?;
    Ok(em.code)
}

/// Execute compiled Thompson NFA bytecode against `input` in O(len(input) * len(code)).
pub fn matches(code: &[u8], input: &str) -> bool {
    let chars: Vec<u32> = input.chars().map(|c| c as u32).collect();
    let len = chars.len();
    let mut current: Vec<usize> = Vec::new();
    let mut next: Vec<usize> = Vec::new();
    let mut seen = vec![0u32; code.len().max(1)];
    let mut epoch: u32 = 1;

    fn add_thread(
        code: &[u8],
        pc: usize,
        pos: usize,
        len: usize,
        out: &mut Vec<usize>,
        seen: &mut [u32],
        epoch: u32,
    ) {
        let mut stack = vec![pc];
        while let Some(p) = stack.pop() {
            if p >= code.len() || seen[p] == epoch {
                continue;
            }
            seen[p] = epoch;
            match code[p] {
                OP_JMP => {
                    let target = u16::from_le_bytes([code[p + 1], code[p + 2]]) as usize;
                    stack.push(target);
                }
                OP_SPLIT => {
                    let a = u16::from_le_bytes([code[p + 1], code[p + 2]]) as usize;
                    let b = u16::from_le_bytes([code[p + 3], code[p + 4]]) as usize;
                    stack.push(b);
                    stack.push(a);
                }
                OP_ANCHOR_START => {
                    if pos == 0 {
                        stack.push(p + 1);
                    }
                }
                OP_ANCHOR_END => {
                    if pos == len {
                        stack.push(p + 1);
                    }
                }
                _ => out.push(p),
            }
        }
    }

    add_thread(code, 0, 0, len, &mut current, &mut seen, epoch);
    for (pos, &ch) in chars.iter().enumerate() {
        for &pc in &current {
            if code[pc] == OP_MATCH {
                return true;
            }
        }
        epoch = epoch.wrapping_add(1);
        next.clear();
        for &pc in &current {
            match code[pc] {
                OP_CHAR => {
                    let want = u32::from_le_bytes([
                        code[pc + 1],
                        code[pc + 2],
                        code[pc + 3],
                        code[pc + 4],
                    ]);
                    if ch == want {
                        add_thread(code, pc + 5, pos + 1, len, &mut next, &mut seen, epoch);
                    }
                }
                OP_ANY => {
                    if ch != ('\n' as u32) {
                        add_thread(code, pc + 1, pos + 1, len, &mut next, &mut seen, epoch);
                    }
                }
                OP_ANY_ALL => {
                    add_thread(code, pc + 1, pos + 1, len, &mut next, &mut seen, epoch);
                }
                OP_CLASS => {
                    let negated = code[pc + 1] != 0;
                    let count = code[pc + 2] as usize;
                    let mut hit = false;
                    let mut off = pc + 3;
                    for _ in 0..count {
                        let lo = u32::from_le_bytes([
                            code[off],
                            code[off + 1],
                            code[off + 2],
                            code[off + 3],
                        ]);
                        let hi = u32::from_le_bytes([
                            code[off + 4],
                            code[off + 5],
                            code[off + 6],
                            code[off + 7],
                        ]);
                        if ch >= lo && ch <= hi {
                            hit = true;
                            break;
                        }
                        off += 8;
                    }
                    if hit != negated {
                        add_thread(
                            code,
                            pc + 3 + count * 8,
                            pos + 1,
                            len,
                            &mut next,
                            &mut seen,
                            epoch,
                        );
                    }
                }
                _ => {}
            }
        }
        std::mem::swap(&mut current, &mut next);
    }
    current.iter().any(|&pc| code[pc] == OP_MATCH)
}
