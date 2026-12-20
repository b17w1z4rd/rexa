//! Pike VM: simulates the NFA in lock-step over the input, keeping at most
//! one thread per instruction. That bounds the work at O(|regex| × |input|)
//! regardless of the pattern, which rules out catastrophic backtracking.
//! Threads are kept in priority order, which gives Perl-style leftmost-first
//! semantics (greedy/lazy, alternation order) along with capture positions.

use crate::compile::{Inst, Program};

pub type Slots = Vec<Option<usize>>;

/// Sparse set for O(1) clear/insert/contains over instruction indices.
struct SparseSet {
    dense: Vec<usize>,
    sparse: Vec<usize>,
}

impl SparseSet {
    fn new(n: usize) -> Self {
        SparseSet {
            dense: Vec::with_capacity(n),
            sparse: vec![0; n],
        }
    }
    fn contains(&self, x: usize) -> bool {
        let i = self.sparse[x];
        i < self.dense.len() && self.dense[i] == x
    }
    fn insert(&mut self, x: usize) {
        self.sparse[x] = self.dense.len();
        self.dense.push(x);
    }
    fn clear(&mut self) {
        self.dense.clear();
    }
}

struct Threads {
    set: SparseSet,
    caps: Vec<Slots>, // indexed by pc
}

impl Threads {
    fn new(n: usize, slots: usize) -> Self {
        Threads {
            set: SparseSet::new(n),
            caps: vec![vec![None; slots]; n],
        }
    }
}

pub fn is_word(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_alphanumeric() || c == '_')
}

/// Context for zero-width assertions at byte position `at`.
#[derive(Clone, Copy)]
struct Ctx {
    at: usize,
    len: usize,
    prev: Option<char>,
    next: Option<char>,
}

fn add_thread(
    prog: &Program,
    list: &mut Threads,
    pc: usize,
    caps: &mut Slots,
    ctx: Ctx,
    stack: &mut Vec<Frame>,
) {
    // Iterative DFS (explicit stack) so deep epsilon chains can't overflow
    // the native stack. Frames restore capture slots on the way back.
    stack.push(Frame::Explore(pc));
    while let Some(f) = stack.pop() {
        let pc = match f {
            Frame::Restore(slot, old) => {
                caps[slot] = old;
                continue;
            }
            Frame::Explore(pc) => pc,
        };
        if list.set.contains(pc) {
            continue;
        }
        list.set.insert(pc);
        match prog.insts[pc] {
            Inst::Jmp(x) => stack.push(Frame::Explore(x)),
            Inst::Split(x, y) => {
                stack.push(Frame::Explore(y)); // lower priority, explored second
                stack.push(Frame::Explore(x));
            }
            Inst::Save(slot) => {
                stack.push(Frame::Restore(slot, caps[slot]));
                caps[slot] = Some(ctx.at);
                stack.push(Frame::Explore(pc + 1));
            }
            Inst::AssertStart => {
                if ctx.at == 0 {
                    stack.push(Frame::Explore(pc + 1));
                }
            }
            Inst::AssertEnd => {
                if ctx.at == ctx.len {
                    stack.push(Frame::Explore(pc + 1));
                }
            }
            Inst::WordBoundary(want) => {
                if (is_word(ctx.prev) != is_word(ctx.next)) == want {
                    stack.push(Frame::Explore(pc + 1));
                }
            }
            _ => list.caps[pc].clone_from(caps), // consuming instruction or Match: record a thread
        }
    }
}

enum Frame {
    Explore(usize),
    Restore(usize, Option<usize>),
}

/// Finds the leftmost-first match starting the search at byte offset `start`.
pub fn search(prog: &Program, text: &str, start: usize, anchored: bool) -> Option<Slots> {
    let n = prog.insts.len();
    let mut clist = Threads::new(n, prog.slots);
    let mut nlist = Threads::new(n, prog.slots);
    let mut matched: Option<Slots> = None;
    let mut stack = Vec::new();
    let mut scratch: Slots = vec![None; prog.slots];
    let len = text.len();
    let mut at = start;
    let mut prev = text[..start].chars().next_back();
    let anchored = anchored || prog.anchored_start;

    loop {
        let next = text[at..].chars().next();
        let ctx = Ctx {
            at,
            len,
            prev,
            next,
        };
        // Seed a new thread at this position (lowest priority) unless a match
        // is already known: leftmost-first means later starts can't win.
        if matched.is_none() && (!anchored || at == start) {
            scratch.iter_mut().for_each(|s| *s = None);
            add_thread(prog, &mut clist, 0, &mut scratch, ctx, &mut stack);
        }
        if clist.set.dense.is_empty() {
            break;
        }
        let after = next.map(|c| at + c.len_utf8());
        let next_ctx = Ctx {
            at: after.unwrap_or(at),
            len,
            prev: next,
            next: after.and_then(|a| text[a..].chars().next()),
        };
        for i in 0..clist.set.dense.len() {
            let pc = clist.set.dense[i];
            let ok = match (&prog.insts[pc], next) {
                (Inst::Match, _) => {
                    matched = Some(clist.caps[pc].clone());
                    break; // cut off all lower-priority threads
                }
                (Inst::Char(c), Some(x)) => *c == x,
                (Inst::Any, Some(x)) => x != '\n',
                (Inst::Class(k), Some(x)) => prog.classes[*k].matches(x),
                _ => false,
            };
            if ok {
                let mut caps = std::mem::take(&mut clist.caps[pc]);
                add_thread(prog, &mut nlist, pc + 1, &mut caps, next_ctx, &mut stack);
                clist.caps[pc] = caps;
            }
        }
        std::mem::swap(&mut clist, &mut nlist);
        nlist.set.clear();
        match after {
            Some(a) => {
                prev = next;
                at = a;
            }
            None => {
                // Input exhausted: threads in clist can still only hit Match.
                for &pc in &clist.set.dense {
                    if prog.insts[pc] == Inst::Match {
                        matched = Some(clist.caps[pc].clone());
                        break;
                    }
                }
                break;
            }
        }
    }
    matched
}
