//! Lazy DFA for `is_match`.
//!
//! DFA states are sets of NFA instructions (after epsilon closure). Rather
//! than doing the exponential subset construction up front, states and
//! transitions are built on demand while scanning and cached. If the cache
//! grows past a limit it is flushed, so memory stays bounded and the scan
//! stays linear in the input.

use crate::compile::{Inst, Program};
use std::collections::HashMap;

const CACHE_LIMIT: usize = 4096;

#[derive(Clone)]
struct State {
    pcs: Box<[usize]>, // consuming instructions, Match and AssertEnd
    is_match: bool,
}

pub struct Dfa<'p> {
    prog: &'p Program,
    states: Vec<State>,
    ids: HashMap<Box<[usize]>, usize>,
    trans: HashMap<(usize, char), usize>,
    restart: Vec<usize>, // closure of pc 0 when not at the start (for unanchored search)
    pub cache_flushes: usize,
}

impl<'p> Dfa<'p> {
    pub fn new(prog: &'p Program) -> Self {
        let mut d = Dfa {
            prog,
            states: Vec::new(),
            ids: HashMap::new(),
            trans: HashMap::new(),
            restart: Vec::new(),
            cache_flushes: 0,
        };
        d.restart = d.closure(&[0], false);
        d
    }

    /// Epsilon closure, skipping Save (captures don't matter for is_match).
    fn closure(&self, seeds: &[usize], at_start: bool) -> Vec<usize> {
        let mut seen = vec![false; self.prog.insts.len()];
        let mut out = Vec::new();
        let mut stack: Vec<usize> = seeds.iter().rev().copied().collect();
        while let Some(pc) = stack.pop() {
            if seen[pc] {
                continue;
            }
            seen[pc] = true;
            match self.prog.insts[pc] {
                Inst::Jmp(x) => stack.push(x),
                Inst::Split(x, y) => {
                    stack.push(y);
                    stack.push(x);
                }
                Inst::Save(_) => stack.push(pc + 1),
                Inst::AssertStart => {
                    if at_start {
                        stack.push(pc + 1)
                    }
                }
                Inst::WordBoundary(_) => unreachable!("word boundaries use the Pike VM"),
                _ => out.push(pc), // Char/Any/Class/Match/AssertEnd
            }
        }
        out.sort_unstable();
        out
    }

    fn intern(&mut self, pcs: Vec<usize>) -> usize {
        let key: Box<[usize]> = pcs.into_boxed_slice();
        if let Some(&id) = self.ids.get(&key) {
            return id;
        }
        let is_match = key.iter().any(|&pc| self.prog.insts[pc] == Inst::Match);
        self.states.push(State {
            pcs: key.clone(),
            is_match,
        });
        let id = self.states.len() - 1;
        self.ids.insert(key, id);
        id
    }

    fn step(&mut self, s: usize, c: char, unanchored: bool) -> usize {
        if let Some(&t) = self.trans.get(&(s, c)) {
            return t;
        }
        let mut seeds = Vec::new();
        for &pc in self.states[s].pcs.iter() {
            let ok = match &self.prog.insts[pc] {
                Inst::Char(x) => *x == c,
                Inst::Any => c != '\n',
                Inst::Class(k) => self.prog.classes[*k].matches(c),
                _ => false,
            };
            if ok {
                seeds.push(pc + 1);
            }
        }
        let mut next = self.closure(&seeds, false);
        if unanchored {
            next.extend_from_slice(&self.restart);
            next.sort_unstable();
            next.dedup();
        }
        if self.states.len() >= CACHE_LIMIT {
            // Flush, keeping only the current state so its id stays valid.
            let keep = self.states[s].clone();
            self.states.clear();
            self.ids.clear();
            self.trans.clear();
            self.cache_flushes += 1;
            let s2 = self.intern(keep.pcs.to_vec());
            let t = self.intern(next);
            self.trans.insert((s2, c), t);
            return t;
        }
        let t = self.intern(next);
        self.trans.insert((s, c), t);
        t
    }

    /// Can the state reach Match at end of input? Only zero-width steps remain
    /// there: `$` holds, and `^` holds too if the input was empty.
    fn matches_at_end(&self, s: usize, at_start: bool) -> bool {
        let seeds: Vec<usize> = self.states[s]
            .pcs
            .iter()
            .filter(|&&pc| self.prog.insts[pc] == Inst::AssertEnd)
            .map(|&pc| pc + 1)
            .collect();
        if seeds.is_empty() {
            return false;
        }
        let mut stack = seeds;
        let mut seen = vec![false; self.prog.insts.len()];
        while let Some(pc) = stack.pop() {
            if seen[pc] {
                continue;
            }
            seen[pc] = true;
            match self.prog.insts[pc] {
                Inst::Match => return true,
                Inst::Jmp(x) => stack.push(x),
                Inst::Split(x, y) => {
                    stack.push(x);
                    stack.push(y);
                }
                Inst::Save(_) | Inst::AssertEnd => stack.push(pc + 1),
                Inst::AssertStart if at_start => stack.push(pc + 1),
                _ => {}
            }
        }
        false
    }

    pub fn is_match(&mut self, text: &str) -> bool {
        let unanchored = !self.prog.anchored_start;
        let start = self.closure(&[0], true);
        let mut s = self.intern(start);
        if self.states[s].is_match {
            return true;
        }
        for c in text.chars() {
            s = self.step(s, c, unanchored);
            if self.states[s].is_match {
                return true;
            }
            if self.states[s].pcs.is_empty() {
                return false; // dead state
            }
        }
        self.matches_at_end(s, text.is_empty())
    }

    pub fn state_count(&self) -> usize {
        self.states.len()
    }
}
