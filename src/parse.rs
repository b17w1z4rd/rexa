//! Recursive-descent parser: pattern string → AST.
//!
//! Grammar (lowest precedence first):
//! ```text
//! alt    := concat ('|' concat)*
//! concat := repeat*
//! repeat := atom ('*' | '+' | '?' | '{n}' | '{n,}' | '{n,m}') '?'?
//! atom   := literal | '.' | class | '(' alt ')' | '(?:' alt ')' | '^' | '$' | escape
//! ```

use std::fmt;

#[derive(Debug, Clone, PartialEq)]
pub enum Node {
    Empty,
    Literal(char),
    Any, // '.' (does not match '\n')
    Class(CharClass),
    StartAnchor,
    EndAnchor,
    WordBoundary(bool), // \b (true) / \B (false)
    Concat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat {
        node: Box<Node>,
        min: u32,
        max: Option<u32>,
        greedy: bool,
    },
    Group {
        node: Box<Node>,
        index: Option<usize>,
    },
}

/// A set of inclusive char ranges, kept sorted and merged.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CharClass {
    pub ranges: Vec<(char, char)>,
    pub negated: bool,
}

impl CharClass {
    pub fn new(mut ranges: Vec<(char, char)>, negated: bool) -> Self {
        ranges.sort();
        let mut merged: Vec<(char, char)> = Vec::new();
        for (lo, hi) in ranges {
            if let Some(last) = merged.last_mut() {
                if (lo as u32) <= (last.1 as u32).saturating_add(1) {
                    if hi > last.1 {
                        last.1 = hi;
                    }
                    continue;
                }
            }
            merged.push((lo, hi));
        }
        CharClass {
            ranges: merged,
            negated,
        }
    }

    pub fn matches(&self, c: char) -> bool {
        let hit = self
            .ranges
            .binary_search_by(|&(lo, hi)| {
                if c < lo {
                    std::cmp::Ordering::Greater
                } else if c > hi {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .is_ok();
        hit != self.negated
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    pub pos: usize,
    pub msg: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "regex parse error at position {}: {}",
            self.pos, self.msg
        )
    }
}

impl std::error::Error for Error {}

pub const MAX_REPEAT: u32 = 1000;

pub struct Parser<'a> {
    chars: Vec<char>,
    pos: usize,
    pub groups: usize,
    pub names: Vec<Option<String>>,
    _src: &'a str,
}

fn digit() -> Vec<(char, char)> {
    vec![('0', '9')]
}
fn word() -> Vec<(char, char)> {
    vec![('0', '9'), ('A', 'Z'), ('_', '_'), ('a', 'z')]
}
fn space() -> Vec<(char, char)> {
    vec![('\t', '\r'), (' ', ' ')]
}

impl<'a> Parser<'a> {
    pub fn new(src: &'a str) -> Self {
        Parser {
            chars: src.chars().collect(),
            pos: 0,
            groups: 0,
            names: vec![None],
            _src: src,
        }
    }

    fn err<T>(&self, msg: impl Into<String>) -> Result<T, Error> {
        Err(Error {
            pos: self.pos,
            msg: msg.into(),
        })
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    pub fn parse(mut self) -> Result<(Node, usize, Vec<Option<String>>), Error> {
        let node = self.alt()?;
        if self.pos < self.chars.len() {
            return self.err("unmatched ')'");
        }
        Ok((node, self.groups, self.names))
    }

    fn alt(&mut self) -> Result<Node, Error> {
        let mut branches = vec![self.concat()?];
        while self.eat('|') {
            branches.push(self.concat()?);
        }
        Ok(if branches.len() == 1 {
            branches.pop().unwrap()
        } else {
            Node::Alt(branches)
        })
    }

    fn concat(&mut self) -> Result<Node, Error> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            items.push(self.repeat()?);
        }
        Ok(match items.len() {
            0 => Node::Empty,
            1 => items.pop().unwrap(),
            _ => Node::Concat(items),
        })
    }

    fn repeat(&mut self) -> Result<Node, Error> {
        let start = self.pos;
        let mut node = self.atom()?;
        loop {
            let (min, max) = match self.peek() {
                Some('*') => (0, None),
                Some('+') => (1, None),
                Some('?') => (0, Some(1)),
                Some('{') => match self.try_counted()? {
                    Some(r) => r,
                    None => break, // not a valid {n,m}: '{' is a literal
                },
                _ => break,
            };
            if matches!(self.peek(), Some('*' | '+' | '?' | '}')) {
                self.pos += 1;
            }
            if matches!(
                node,
                Node::StartAnchor | Node::EndAnchor | Node::WordBoundary(_) | Node::Empty
            ) {
                return Err(Error {
                    pos: start,
                    msg: "nothing to repeat".into(),
                });
            }
            if matches!(node, Node::Repeat { .. }) {
                return self.err("nested quantifier (wrap the inner one in a group)");
            }
            let greedy = !self.eat('?');
            node = Node::Repeat {
                node: Box::new(node),
                min,
                max,
                greedy,
            };
        }
        Ok(node)
    }

    /// Parses `{n}`, `{n,}` or `{n,m}` at the cursor, consuming it. Returns
    /// None with the cursor unchanged if the text is not a valid counted
    /// repetition (it is then matched literally, like most engines do).
    fn try_counted(&mut self) -> Result<Option<(u32, Option<u32>)>, Error> {
        let save = self.pos;
        self.pos += 1;
        let num = |p: &mut Self| -> Option<u32> {
            let s = p.pos;
            while matches!(p.peek(), Some('0'..='9')) {
                p.pos += 1;
            }
            if p.pos == s {
                return None;
            }
            p.chars[s..p.pos].iter().collect::<String>().parse().ok()
        };
        let Some(min) = num(self) else {
            self.pos = save;
            return Ok(None);
        };
        let max = if self.eat(',') { num(self) } else { Some(min) };
        if self.peek() != Some('}') {
            self.pos = save;
            return Ok(None);
        }
        // leave the cursor ON '}' so repeat() consumes it like a 1-char quantifier
        if min > MAX_REPEAT || max.is_some_and(|m| m > MAX_REPEAT) {
            return self.err(format!("repetition count exceeds {MAX_REPEAT}"));
        }
        if max.is_some_and(|m| m < min) {
            return self.err("invalid repetition range {n,m} with m < n");
        }
        Ok(Some((min, max)))
    }

    fn atom(&mut self) -> Result<Node, Error> {
        let Some(c) = self.peek() else {
            return self.err("unexpected end of pattern");
        };
        self.pos += 1;
        match c {
            '.' => Ok(Node::Any),
            '^' => Ok(Node::StartAnchor),
            '$' => Ok(Node::EndAnchor),
            '[' => self.class(),
            '(' => {
                let index = if self.eat('?') {
                    if self.eat(':') {
                        None
                    } else if self.eat('P') || self.peek() == Some('<') {
                        if !self.eat('<') {
                            return self.err("expected '<' after (?P");
                        }
                        let s = self.pos;
                        while matches!(self.peek(), Some(c) if c.is_alphanumeric() || c == '_') {
                            self.pos += 1;
                        }
                        let name: String = self.chars[s..self.pos].iter().collect();
                        if name.is_empty() || !self.eat('>') {
                            return self.err("invalid group name");
                        }
                        self.groups += 1;
                        self.names.push(Some(name));
                        Some(self.groups)
                    } else {
                        return self.err("unsupported group flag");
                    }
                } else {
                    self.groups += 1;
                    self.names.push(None);
                    Some(self.groups)
                };
                let inner = self.alt()?;
                if !self.eat(')') {
                    return self.err("unclosed group");
                }
                Ok(Node::Group {
                    node: Box::new(inner),
                    index,
                })
            }
            ')' => self.err("unmatched ')'"),
            '*' | '+' | '?' => {
                self.pos -= 1;
                self.err("nothing to repeat")
            }
            '\\' => self.escape(false).map(|e| match e {
                Esc::Char(c) => Node::Literal(c),
                Esc::Class(r, neg) => Node::Class(CharClass::new(r, neg)),
                Esc::Boundary(b) => Node::WordBoundary(b),
            }),
            c => Ok(Node::Literal(c)),
        }
    }

    fn escape(&mut self, in_class: bool) -> Result<Esc, Error> {
        let Some(c) = self.peek() else {
            return self.err("trailing backslash");
        };
        self.pos += 1;
        Ok(match c {
            'd' => Esc::Class(digit(), false),
            'D' => Esc::Class(digit(), true),
            'w' => Esc::Class(word(), false),
            'W' => Esc::Class(word(), true),
            's' => Esc::Class(space(), false),
            'S' => Esc::Class(space(), true),
            'b' if !in_class => Esc::Boundary(true),
            'B' if !in_class => Esc::Boundary(false),
            'n' => Esc::Char('\n'),
            't' => Esc::Char('\t'),
            'r' => Esc::Char('\r'),
            '0' => Esc::Char('\0'),
            'x' => {
                let hex: String = self
                    .chars
                    .get(self.pos..self.pos + 2)
                    .unwrap_or(&[])
                    .iter()
                    .collect();
                let v = u32::from_str_radix(&hex, 16).map_err(|_| Error {
                    pos: self.pos,
                    msg: "bad \\x escape".into(),
                })?;
                self.pos += 2;
                Esc::Char(char::from_u32(v).unwrap())
            }
            c if c.is_ascii_alphanumeric() => return self.err(format!("unknown escape \\{c}")),
            c => Esc::Char(c),
        })
    }

    fn class(&mut self) -> Result<Node, Error> {
        let negated = self.eat('^');
        let mut ranges = Vec::new();
        let mut first = true;
        loop {
            let Some(c) = self.peek() else {
                return self.err("unclosed character class");
            };
            if c == ']' && !first {
                self.pos += 1;
                break;
            }
            first = false;
            self.pos += 1;
            let lo = if c == '\\' {
                match self.escape(true)? {
                    Esc::Char(c) => c,
                    Esc::Class(r, neg) => {
                        if neg {
                            ranges.extend(CharClass::complement(&r));
                        } else {
                            ranges.extend(r);
                        }
                        continue;
                    }
                    Esc::Boundary(_) => unreachable!(),
                }
            } else {
                c
            };
            if self.peek() == Some('-') && self.chars.get(self.pos + 1).is_some_and(|&n| n != ']') {
                self.pos += 1;
                let mut hi = self.peek().unwrap();
                self.pos += 1;
                if hi == '\\' {
                    match self.escape(true)? {
                        Esc::Char(c) => hi = c,
                        _ => return self.err("invalid range end"),
                    }
                }
                if hi < lo {
                    return self.err(format!("invalid range {lo}-{hi}"));
                }
                ranges.push((lo, hi));
            } else {
                ranges.push((lo, lo));
            }
        }
        Ok(Node::Class(CharClass::new(ranges, negated)))
    }
}

enum Esc {
    Char(char),
    Class(Vec<(char, char)>, bool),
    Boundary(bool),
}

impl CharClass {
    fn complement(r: &[(char, char)]) -> Vec<(char, char)> {
        let sorted = CharClass::new(r.to_vec(), false).ranges;
        let mut out = Vec::new();
        let mut next: u32 = 0;
        for (lo, hi) in sorted {
            if (lo as u32) > next {
                if let (Some(a), Some(b)) = (char::from_u32(next), prev_char(lo)) {
                    out.push((a, b));
                }
            }
            next = hi as u32 + 1;
            if (0xD800..=0xDFFF).contains(&next) {
                next = 0xE000;
            }
        }
        if next <= 0x10FFFF {
            out.push((char::from_u32(next).unwrap_or('\u{E000}'), char::MAX));
        }
        out
    }
}

fn prev_char(c: char) -> Option<char> {
    let v = c as u32;
    if v == 0 {
        None
    } else if v == 0xE000 {
        Some('\u{D7FF}')
    } else {
        char::from_u32(v - 1)
    }
}
