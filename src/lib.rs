//! # rexa
//!
//! A regular-expression engine with **guaranteed linear-time matching**:
//!
//! * **Parser** → AST ([`parse`])
//! * **Compiler** → Thompson NFA program ([`compile`])
//! * **Pike VM** for leftmost-first matches with capture groups ([`pike`])
//! * **Lazy DFA** for fast `is_match` ([`dfa`])
//!
//! There is no backtracking, so patterns like `(a?){30}a{30}` that blow up
//! backtracking engines still run in microseconds.
//!
//! ```
//! let re = rexa::Regex::new(r"(?P<user>\w+)@(?P<host>[\w.]+)").unwrap();
//! let caps = re.captures("mail shashank@example.com today").unwrap();
//! assert_eq!(caps.name("user"), Some("shashank"));
//! assert_eq!(caps.get(2), Some("example.com"));
//! ```

pub mod compile;
pub mod dfa;
pub mod parse;
pub mod pike;

use std::cell::RefCell;

pub use parse::Error;

#[derive(Debug)]
pub struct Regex {
    pattern: String,
    prog: compile::Program,
    names: Vec<Option<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Match<'t> {
    text: &'t str,
    pub start: usize,
    pub end: usize,
}

impl<'t> Match<'t> {
    pub fn as_str(&self) -> &'t str {
        &self.text[self.start..self.end]
    }
    pub fn range(&self) -> std::ops::Range<usize> {
        self.start..self.end
    }
}

#[derive(Debug)]
pub struct Captures<'t, 'r> {
    text: &'t str,
    slots: pike::Slots,
    names: &'r [Option<String>],
}

impl<'t> Captures<'t, '_> {
    pub fn get(&self, i: usize) -> Option<&'t str> {
        match (self.slots.get(2 * i)?, self.slots.get(2 * i + 1)?) {
            (Some(s), Some(e)) => Some(&self.text[*s..*e]),
            _ => None,
        }
    }
    pub fn pos(&self, i: usize) -> Option<(usize, usize)> {
        Some((
            self.slots.get(2 * i).copied()??,
            self.slots.get(2 * i + 1).copied()??,
        ))
    }
    pub fn name(&self, name: &str) -> Option<&'t str> {
        let i = self.names.iter().position(|n| n.as_deref() == Some(name))?;
        self.get(i)
    }
    pub fn len(&self) -> usize {
        self.slots.len() / 2
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

pub struct RegexBuilder {
    pattern: String,
    case_insensitive: bool,
}

impl RegexBuilder {
    pub fn new(pattern: &str) -> Self {
        RegexBuilder {
            pattern: pattern.to_string(),
            case_insensitive: false,
        }
    }
    pub fn case_insensitive(mut self, yes: bool) -> Self {
        self.case_insensitive = yes;
        self
    }
    pub fn build(self) -> Result<Regex, Error> {
        let (ast, groups, names) = parse::Parser::new(&self.pattern).parse()?;
        let prog = compile::Compiler::compile(&ast, groups, self.case_insensitive);
        Ok(Regex {
            pattern: self.pattern,
            prog,
            names,
        })
    }
}

thread_local! {
    static DFA_STATES: RefCell<usize> = const { RefCell::new(0) };
}

impl Regex {
    pub fn new(pattern: &str) -> Result<Regex, Error> {
        RegexBuilder::new(pattern).build()
    }

    pub fn as_str(&self) -> &str {
        &self.pattern
    }

    pub fn program(&self) -> &compile::Program {
        &self.prog
    }

    /// True if the pattern matches anywhere. Uses the lazy DFA unless the
    /// pattern needs word-boundary assertions, which the DFA does not model.
    pub fn is_match(&self, text: &str) -> bool {
        if self.prog.has_word_boundary {
            return pike::search(&self.prog, text, 0, false).is_some();
        }
        let mut dfa = dfa::Dfa::new(&self.prog);
        let m = dfa.is_match(text);
        DFA_STATES.with(|s| *s.borrow_mut() = dfa.state_count());
        m
    }

    /// Same as `is_match` but always uses the Pike VM (useful for testing).
    pub fn is_match_nfa(&self, text: &str) -> bool {
        pike::search(&self.prog, text, 0, false).is_some()
    }

    pub fn find<'t>(&self, text: &'t str) -> Option<Match<'t>> {
        self.find_at(text, 0)
    }

    pub fn find_at<'t>(&self, text: &'t str, start: usize) -> Option<Match<'t>> {
        let slots = pike::search(&self.prog, text, start, false)?;
        Some(Match {
            text,
            start: slots[0]?,
            end: slots[1]?,
        })
    }

    pub fn captures<'t>(&self, text: &'t str) -> Option<Captures<'t, '_>> {
        let slots = pike::search(&self.prog, text, 0, false)?;
        Some(Captures {
            text,
            slots,
            names: &self.names,
        })
    }

    /// Iterates non-overlapping matches. After an empty match the search
    /// resumes one character later, so it always makes progress.
    pub fn find_iter<'r, 't>(&'r self, text: &'t str) -> FindIter<'r, 't> {
        FindIter {
            re: self,
            text,
            pos: 0,
            last_end: None,
        }
    }

    pub fn replace_all(&self, text: &str, rep: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for m in self.find_iter(text) {
            out.push_str(&text[last..m.start]);
            out.push_str(rep);
            last = m.end;
        }
        out.push_str(&text[last..]);
        out
    }

    pub fn split<'t>(&self, text: &'t str) -> Vec<&'t str> {
        let mut out = Vec::new();
        let mut last = 0;
        for m in self.find_iter(text) {
            if m.end == m.start && m.start == last && m.start == 0 {
                continue;
            }
            out.push(&text[last..m.start]);
            last = m.end;
        }
        out.push(&text[last..]);
        out
    }
}

pub struct FindIter<'r, 't> {
    re: &'r Regex,
    text: &'t str,
    pos: usize,
    last_end: Option<usize>,
}

impl<'t> Iterator for FindIter<'_, 't> {
    type Item = Match<'t>;
    fn next(&mut self) -> Option<Match<'t>> {
        loop {
            if self.pos > self.text.len() {
                return None;
            }
            let m = self.re.find_at(self.text, self.pos)?;
            if m.start == m.end && Some(m.end) == self.last_end {
                // empty match right after the previous match: skip a char
                self.pos += self.text[self.pos..].chars().next()?.len_utf8();
                continue;
            }
            self.pos = if m.end == m.start {
                m.end
                    + self.text[m.end..]
                        .chars()
                        .next()
                        .map_or(1, |c| c.len_utf8())
            } else {
                m.end
            };
            self.last_end = Some(m.end);
            return Some(m);
        }
    }
}

/// Number of DFA states built by the last `is_match` on this thread (for benchmarks).
pub fn last_dfa_states() -> usize {
    DFA_STATES.with(|s| *s.borrow())
}
