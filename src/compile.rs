//! AST → Thompson NFA program (a list of instructions, à la Pike/Cox).
//!
//! `Split(x, y)` forks execution, preferring `x`: the order of the two
//! branches is what gives greedy vs. lazy quantifiers and leftmost-first
//! alternation their priority.

use crate::parse::{CharClass, Node};

#[derive(Debug, Clone, PartialEq)]
pub enum Inst {
    Char(char),
    Any,
    Class(usize),
    Split(usize, usize),
    Jmp(usize),
    Save(usize),
    AssertStart,
    AssertEnd,
    WordBoundary(bool),
    Match,
}

#[derive(Debug, Clone)]
pub struct Program {
    pub insts: Vec<Inst>,
    pub classes: Vec<CharClass>,
    pub slots: usize, // 2 * (groups + 1)
    pub anchored_start: bool,
    pub has_word_boundary: bool,
}

pub struct Compiler {
    insts: Vec<Inst>,
    classes: Vec<CharClass>,
    case_insensitive: bool,
}

const PLACEHOLDER: usize = usize::MAX;

impl Compiler {
    pub fn compile(ast: &Node, groups: usize, case_insensitive: bool) -> Program {
        let mut c = Compiler {
            insts: Vec::new(),
            classes: Vec::new(),
            case_insensitive,
        };
        c.emit(Inst::Save(0));
        c.node(ast);
        c.emit(Inst::Save(1));
        c.emit(Inst::Match);
        let has_wb = c.insts.iter().any(|i| matches!(i, Inst::WordBoundary(_)));
        Program {
            anchored_start: starts_anchored(ast),
            insts: c.insts,
            classes: c.classes,
            slots: 2 * (groups + 1),
            has_word_boundary: has_wb,
        }
    }

    fn emit(&mut self, i: Inst) -> usize {
        self.insts.push(i);
        self.insts.len() - 1
    }

    fn pc(&self) -> usize {
        self.insts.len()
    }

    fn patch_split(&mut self, at: usize, x: usize, y: usize) {
        self.insts[at] = Inst::Split(x, y);
    }

    fn class(&mut self, cc: CharClass) {
        let idx = match self.classes.iter().position(|c| *c == cc) {
            Some(i) => i,
            None => {
                self.classes.push(cc);
                self.classes.len() - 1
            }
        };
        self.emit(Inst::Class(idx));
    }

    fn fold_case(&self, ranges: &[(char, char)]) -> Vec<(char, char)> {
        let mut out = ranges.to_vec();
        for &(lo, hi) in ranges {
            // fold every char of small ranges; large ranges fold their ASCII part
            let (lo, hi) = (lo as u32, (hi as u32).min(lo as u32 + 0x3000));
            for v in lo..=hi {
                if let Some(c) = char::from_u32(v) {
                    for f in c.to_lowercase().chain(c.to_uppercase()) {
                        if f != c {
                            out.push((f, f));
                        }
                    }
                }
            }
        }
        out
    }

    fn node(&mut self, n: &Node) {
        match n {
            Node::Empty => {}
            Node::Literal(c) => {
                if self.case_insensitive && (c.is_lowercase() || c.is_uppercase()) {
                    let cc = CharClass::new(self.fold_case(&[(*c, *c)]), false);
                    self.class(cc);
                } else {
                    self.emit(Inst::Char(*c));
                }
            }
            Node::Any => {
                self.emit(Inst::Any);
            }
            Node::Class(cc) => {
                let cc = if self.case_insensitive {
                    CharClass::new(self.fold_case(&cc.ranges), cc.negated)
                } else {
                    cc.clone()
                };
                self.class(cc);
            }
            Node::StartAnchor => {
                self.emit(Inst::AssertStart);
            }
            Node::EndAnchor => {
                self.emit(Inst::AssertEnd);
            }
            Node::WordBoundary(b) => {
                self.emit(Inst::WordBoundary(*b));
            }
            Node::Concat(items) => items.iter().for_each(|i| self.node(i)),
            Node::Alt(branches) => {
                // split L1, next ; L1: branch0 ; jmp end ; next: split L2, ... ; last branch
                let mut jumps = Vec::new();
                for (i, b) in branches.iter().enumerate() {
                    if i + 1 < branches.len() {
                        let split = self.emit(Inst::Split(PLACEHOLDER, PLACEHOLDER));
                        self.node(b);
                        jumps.push(self.emit(Inst::Jmp(PLACEHOLDER)));
                        let next = self.pc();
                        self.patch_split(split, split + 1, next);
                    } else {
                        self.node(b);
                    }
                }
                let end = self.pc();
                for j in jumps {
                    self.insts[j] = Inst::Jmp(end);
                }
            }
            Node::Group { node, index } => match index {
                Some(i) => {
                    self.emit(Inst::Save(2 * i));
                    self.node(node);
                    self.emit(Inst::Save(2 * i + 1));
                }
                None => self.node(node),
            },
            Node::Repeat {
                node,
                min,
                max,
                greedy,
            } => self.repeat(node, *min, *max, *greedy),
        }
    }

    fn repeat(&mut self, n: &Node, min: u32, max: Option<u32>, greedy: bool) {
        // Mandatory copies: e{3,} = e e e e*
        for _ in 0..min {
            self.node(n);
        }
        match max {
            None => {
                // L: split body, out ; body ; jmp L ; out:
                let split = self.emit(Inst::Split(PLACEHOLDER, PLACEHOLDER));
                let body = self.pc();
                let before = self.pc();
                self.node(n);
                if self.pc() == before {
                    // empty-width body (e.g. (a*)*): avoid an infinite epsilon loop
                    self.insts.truncate(split);
                    return;
                }
                self.emit(Inst::Jmp(split));
                let out = self.pc();
                if greedy {
                    self.patch_split(split, body, out)
                } else {
                    self.patch_split(split, out, body)
                }
            }
            Some(max) => {
                // Optional copies nested so that once one is skipped, all later ones are:
                // e{0,2} = (e(e)?)?
                let mut splits = Vec::new();
                for _ in min..max {
                    let s = self.emit(Inst::Split(PLACEHOLDER, PLACEHOLDER));
                    splits.push(s);
                    self.node(n);
                }
                let out = self.pc();
                for s in splits {
                    if greedy {
                        self.patch_split(s, s + 1, out)
                    } else {
                        self.patch_split(s, out, s + 1)
                    }
                }
            }
        }
    }
}

fn starts_anchored(n: &Node) -> bool {
    match n {
        Node::StartAnchor => true,
        Node::Concat(items) => items.first().is_some_and(starts_anchored),
        Node::Group { node, .. } => starts_anchored(node),
        Node::Alt(bs) => bs.iter().all(starts_anchored),
        _ => false,
    }
}
