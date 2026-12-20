# rexa

A regular-expression engine in Rust with **guaranteed linear-time matching** and zero dependencies. It uses the same family of techniques as RE2 and Rust's `regex` crate: a Thompson NFA, a Pike VM for submatches, and a lazily built DFA. There is no backtracking, so no input can trigger catastrophic (ReDoS) blow-up.

```rust
use rexa::Regex;

let re = Regex::new(r"(?P<user>\w+)@(?P<host>[\w.]+)").unwrap();
let caps = re.captures("mail shashank@example.com today").unwrap();
assert_eq!(caps.name("host"), Some("example.com"));

let re = Regex::new(r"\d+").unwrap();
assert_eq!(re.replace_all("a1 b22 c333", "#"), "a# b# c#");
```

```console
$ cargo run --release --bin rexa -- -i -n 'error: \w+' app.log     # bundled mini-grep
1:error: disk full
3:ERROR: again 42
```

## Pipeline

```
pattern ──parse.rs──► AST ──compile.rs──► NFA program (Char/Any/Class/Split/Jmp/Save/Assert/Match)
                                              │
                         ┌────────────────────┴─────────────────────┐
                    dfa.rs (is_match)                          pike.rs (find / captures)
           subset states built on demand, cached,        lock-step thread simulation, one
           flushed past 4096 states, so memory is        thread per instruction, priority
           bounded and the scan stays linear             order = leftmost-first semantics
```

**Parser.** Recursive descent with precise error positions. It supports literals, `.`, classes (`[a-z]`, `[^…]`, literal `]` and `-` placement, `\d\w\s` inside classes), escapes (`\d \D \w \W \s \S \n \t \xNN`), anchors `^ $`, word boundaries `\b \B`, groups `( )`, non-capturing `(?: )`, named groups `(?P<name> )`/`(?<name> )`, alternation, and the quantifiers `* + ? {n} {n,} {n,m}` with lazy variants. Invalid `{…}` is matched literally, as in other engines.

**Compiler.** Thompson construction. `Split(x, y)` prefers `x`, so the order of its branches encodes greedy vs. lazy and alternation priority. Counted repeats expand into nested optionals, so `e{0,2}` becomes `(e(e)?)?`, and empty-width loop bodies are dropped. Case-insensitive mode folds literals and classes into case-closed classes at compile time.

**Pike VM.** Keeps a priority-ordered list of threads with a sparse set for O(1) deduplication. Epsilon closure uses an explicit stack, so deep programs cannot overflow the native stack, and capture slots are restored on the way back. When a thread reaches `Match`, every lower-priority thread is cut, which gives Perl-style leftmost-first results with correct captures. Total work is **O(pattern × input)**.

**Lazy DFA.** States are sorted sets of NFA instruction indices. Transitions are computed the first time they are needed and memoised. Unanchored search folds the start closure into every state instead of restarting. `$` is resolved at end of input. If the cache passes its limit it is flushed rather than grown, so patterns whose full DFA would be exponential still run in bounded memory.

## Correctness

```bash
cargo test
```

- Unit-style tests for classes, greedy and lazy quantifiers, leftmost-first alternation, anchors and boundaries, captures (including groups that did not participate and the last iteration of a repeated group), `find_iter` empty-match progress, `replace_all`, `split`, case-insensitivity, and 11 malformed patterns.
- **Differential fuzzing:** 3,000 randomly generated patterns × 8 inputs check that the **lazy DFA and the Pike VM always agree**. It also checks that every reported match re-matches when anchored to its own span. This test found a real bug during development: `$` followed by `^` on empty input in the DFA.
- **Oracle check against Python's `re`:** 1,728 of 1,732 random pattern/input pairs gave the same first match. All 4 differences involve a repeated group whose body can match the empty string, such as `((.)*?)+`. That is an area where backtracking engines and automata engines are known to disagree.
- A **ReDoS regression test** runs `(a?){40}a{40}` and `(x+x+)+y` against 5,000 `x`s. A backtracking engine needs about 2^n steps for these, and the test requires them to finish in milliseconds.

## Benchmarks

`cargo run --release --example bench` on a 2-vCPU cloud VM:

```
(a?){10}a{10} on a^10 (DFA)                              18.10µs
(a?){20}a{20} on a^20 (DFA)                              40.02µs
(a?){30}a{30} on a^30 (DFA)                              74.56µs   ← backtrackers take seconds here
(a?){40}a{40} on a^40 (DFA)                             110.24µs   ← …and effectively forever here
is_match  POST /admin/\w+ 5\d\d over 4 MB (lazy DFA)     84.33ms  (50 MB/s, 18 DFA states)
find      same pattern (Pike VM)                         95.00ms  (44 MB/s)
```

## Limitations and next steps

The DFA transition table is a `HashMap<(state, char)>`. Byte classes and a dense table would give a large speed-up. Other gaps: no literal prefiltering (memchr/Aho–Corasick), no multiline or dotall flags, and no Unicode property classes (`\p{L}`).

## License

MIT
