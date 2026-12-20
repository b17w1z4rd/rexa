use rexa::{Regex, RegexBuilder};
use std::time::Instant;

fn m(p: &str, t: &str) -> Option<String> {
    Regex::new(p)
        .unwrap()
        .find(t)
        .map(|m| m.as_str().to_string())
}

#[test]
fn literals_and_classes() {
    assert_eq!(m("abc", "xxabcxx").as_deref(), Some("abc"));
    assert_eq!(m("a.c", "a\nc abc").as_deref(), Some("abc")); // '.' excludes newline
    assert_eq!(m("[0-9]+", "id=4821;").as_deref(), Some("4821"));
    assert_eq!(m("[^a-z ]+", "hello WORLD").as_deref(), Some("WORLD"));
    assert_eq!(
        m(r"\d{3}-\d{4}", "call 555-1234 now").as_deref(),
        Some("555-1234")
    );
    assert_eq!(m(r"[\w.]+@\w+", "x: a.b@host").as_deref(), Some("a.b@host"));
    assert_eq!(m(r"\s+", "a \t\nb").as_deref(), Some(" \t\n"));
    assert_eq!(m("[]a]+", "x]a]").as_deref(), Some("]a]")); // ']' first in class is literal
    assert_eq!(m("[a-]+", "--a-").as_deref(), Some("--a-")); // trailing '-' is literal
    assert_eq!(m(r"\x41+", "zAAA").as_deref(), Some("AAA"));
    assert_eq!(m("é+", "café").as_deref(), Some("é")); // unicode scalar values
}

#[test]
fn quantifiers_greedy_and_lazy() {
    assert_eq!(m("a+", "baaab").as_deref(), Some("aaa"));
    assert_eq!(m("a+?", "baaab").as_deref(), Some("a"));
    assert_eq!(m("<.*>", "<a><b>").as_deref(), Some("<a><b>"));
    assert_eq!(m("<.*?>", "<a><b>").as_deref(), Some("<a>"));
    assert_eq!(m("a{2,3}", "aaaa").as_deref(), Some("aaa"));
    assert_eq!(m("a{2,3}?", "aaaa").as_deref(), Some("aa"));
    assert_eq!(m("a{2,}", "aaaaa").as_deref(), Some("aaaaa"));
    assert_eq!(m("x{3}", "xxxx").as_deref(), Some("xxx"));
    assert_eq!(m("a{,2}", "a{,2}").as_deref(), Some("a{,2}")); // not a valid counter: literal
    assert_eq!(m("colou?r", "color colour").as_deref(), Some("color"));
}

#[test]
fn alternation_is_leftmost_first() {
    assert_eq!(m("foo|foobar", "foobar").as_deref(), Some("foo"));
    assert_eq!(m("foobar|foo", "foobar").as_deref(), Some("foobar"));
    assert_eq!(m("cat|dog", "hotdog cat").as_deref(), Some("dog"));
    assert_eq!(m("(a|ab)(c|bcd)", "abcd").as_deref(), Some("abcd"));
}

#[test]
fn anchors_and_boundaries() {
    assert!(Regex::new("^abc$").unwrap().is_match("abc"));
    assert!(!Regex::new("^abc$").unwrap().is_match("abcd"));
    assert!(!Regex::new("^b").unwrap().is_match("ab"));
    assert!(Regex::new("c$").unwrap().is_match("abc"));
    assert_eq!(m(r"\bcat\b", "concat cat catalog").map(|_| ()), Some(()));
    let re = Regex::new(r"\bcat\b").unwrap();
    assert_eq!(re.find("concat cat catalog").unwrap().start, 7);
    assert_eq!(m(r"\Bcat", "concat").as_deref(), Some("cat"));
    assert!(Regex::new("^$").unwrap().is_match(""));
    assert!(Regex::new("a|^b").unwrap().is_match("xa"));
}

#[test]
fn captures_and_named_groups() {
    let re = Regex::new(r"(\d{4})-(\d{2})-(\d{2})").unwrap();
    let c = re.captures("on 2026-12-20.").unwrap();
    assert_eq!(
        (c.get(0), c.get(1), c.get(2), c.get(3)),
        (Some("2026-12-20"), Some("2026"), Some("12"), Some("20"))
    );
    let re = Regex::new(r"(?P<k>\w+)=(?P<v>\w*)").unwrap();
    let c = re.captures("  key=value ").unwrap();
    assert_eq!((c.name("k"), c.name("v")), (Some("key"), Some("value")));
    // optional group that did not participate
    let re = Regex::new("(a)|(b)").unwrap();
    let c = re.captures("b").unwrap();
    assert_eq!((c.get(1), c.get(2)), (None, Some("b")));
    // last iteration of a repeated group wins
    let re = Regex::new("(?:(a)|b)+").unwrap();
    let c = re.captures("ab").unwrap();
    assert_eq!(c.get(1), Some("a"));
    let re = Regex::new("(a*)+").unwrap();
    let c = re.captures("b").unwrap();
    assert_eq!(c.get(0), Some(""));
    let re = Regex::new("(?:x(\\d))+").unwrap();
    let c = re.captures("x1x2x3").unwrap();
    assert_eq!(c.get(1), Some("3"));
}

#[test]
fn iteration_replace_split() {
    let re = Regex::new(r"\d+").unwrap();
    let all: Vec<_> = re.find_iter("a1 b22 c333").map(|m| m.as_str()).collect();
    assert_eq!(all, vec!["1", "22", "333"]);
    assert_eq!(re.replace_all("a1 b22 c333", "#"), "a# b# c#");
    assert_eq!(
        Regex::new(r"\s*,\s*").unwrap().split("a , b,c ,d"),
        vec!["a", "b", "c", "d"]
    );
    let empties: Vec<_> = Regex::new("x*")
        .unwrap()
        .find_iter("axxb")
        .map(|m| m.range())
        .collect();
    assert_eq!(empties, vec![0..0, 1..3, 4..4]);
}

#[test]
fn case_insensitive() {
    let re = RegexBuilder::new("hello [a-c]+")
        .case_insensitive(true)
        .build()
        .unwrap();
    assert_eq!(
        re.find("SAY HeLLo ABCabc!").unwrap().as_str(),
        "HeLLo ABCabc"
    );
    assert!(re.is_match("HELLO B"));
}

#[test]
fn parse_errors() {
    for bad in [
        "(", "a)", "*a", "a**", "[a", "[z-a]", r"\q", "a{5,2}", "a{1001}", "(?<>x)", "x|*",
    ] {
        assert!(Regex::new(bad).is_err(), "{bad} should fail to parse");
    }
    let e = Regex::new("ab(cd").unwrap_err();
    assert!(e.to_string().contains("unclosed group"));
}

/// The classic catastrophic-backtracking pattern. A backtracking engine
/// takes ~2^n steps on (a?){n}a{n} against "a"*n; we are linear.
#[test]
fn pathological_patterns_are_linear() {
    let n = 40;
    let re = Regex::new(&format!("(?:a?){{{n}}}a{{{n}}}")).unwrap();
    let text = "a".repeat(n);
    let t = Instant::now();
    assert!(re.is_match(&text));
    assert!(re.is_match_nfa(&text));
    assert_eq!(re.find(&text).unwrap().as_str().len(), n);
    assert!(t.elapsed().as_millis() < 500, "took {:?}", t.elapsed());

    let re = Regex::new("(x+x+)+y").unwrap();
    let text = "x".repeat(5000);
    let t = Instant::now();
    assert!(!re.is_match(&text));
    assert!(re.find(&text).is_none());
    assert!(t.elapsed().as_millis() < 2000, "took {:?}", t.elapsed());
}

// ---- differential test: lazy DFA vs Pike VM on random patterns/inputs ----
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[(self.next() % xs.len() as u64) as usize]
    }
}

fn gen(r: &mut Rng, depth: u32) -> String {
    let atoms = ["a", "b", "c", ".", "[ab]", "[^a]", "\\d", "(?:)", "^", "$"];
    match if depth == 0 { 0 } else { r.next() % 6 } {
        0 | 1 => r.pick(&atoms).to_string(),
        2 => format!("{}{}", gen(r, depth - 1), gen(r, depth - 1)),
        3 => format!("(?:{}|{})", gen(r, depth - 1), gen(r, depth - 1)),
        4 => format!(
            "({}){}",
            gen(r, depth - 1),
            r.pick(&["*", "+", "?", "*?", "{1,2}", "{2}"])
        ),
        _ => format!("({})", gen(r, depth - 1)),
    }
}

#[test]
fn dfa_agrees_with_pike_vm() {
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    let mut checked = 0;
    for _ in 0..3000 {
        let pat = gen(&mut r, 4);
        let Ok(re) = Regex::new(&pat) else { continue };
        for _ in 0..8 {
            let len = (r.next() % 8) as usize;
            let text: String = (0..len)
                .map(|_| {
                    *r.pick(&["a", "b", "c", "1", "\n"])
                        .as_bytes()
                        .first()
                        .unwrap() as char
                })
                .collect();
            assert_eq!(
                re.is_match(&text),
                re.is_match_nfa(&text),
                "pattern {pat:?} text {text:?}"
            );
            if let Some(mm) = re.find(&text) {
                // the reported match must itself match when anchored to its span
                let anchored = Regex::new(&format!("^(?:{pat})$")).unwrap();
                if !pat.contains('^') && !pat.contains('$') {
                    assert!(
                        anchored.is_match_nfa(mm.as_str()),
                        "{pat:?} reported {:?} in {text:?}",
                        mm.as_str()
                    );
                }
            }
            checked += 1;
        }
    }
    assert!(checked > 10_000);
}
