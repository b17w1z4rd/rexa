//! cargo run --release --example bench
use rexa::Regex;
use std::time::Instant;

fn time<T>(label: &str, bytes: usize, f: impl FnOnce() -> T) -> T {
    let t = Instant::now();
    let r = f();
    let dt = t.elapsed();
    if bytes >= 1 << 20 {
        println!(
            "{label:<54} {:>9.2?}  ({:.0} MB/s)",
            dt,
            bytes as f64 / dt.as_secs_f64() / 1e6
        );
    } else {
        println!("{label:<54} {:>9.2?}", dt);
    }
    r
}

fn main() {
    // 1. Catastrophic backtracking case: exponential for backtrackers, linear here.
    for n in [10, 20, 30, 40] {
        let re = Regex::new(&format!("(?:a?){{{n}}}a{{{n}}}")).unwrap();
        let text = "a".repeat(n);
        time(&format!("(a?){{{n}}}a{{{n}}} on a^{n} (DFA)"), n, || {
            assert!(re.is_match(&text))
        });
    }
    // 2. Throughput on 4 MB of log-like text.
    let mut log = String::new();
    let mut x: u64 = 7;
    while log.len() < 4 << 20 {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        log.push_str(&format!(
            "2026-12-20T10:{:02}:{:02} host{} GET /api/v1/items/{} 200 {}ms\n",
            x % 60,
            (x >> 8) % 60,
            x % 9,
            x % 100000,
            x % 900
        ));
    }
    log.push_str("2026-12-20T23:59:59 host1 POST /admin/login 500 12ms\n");
    let re = Regex::new(r"POST /admin/\w+ 5\d\d").unwrap();
    time(
        "is_match  POST /admin/\\w+ 5\\d\\d over 4 MB (lazy DFA)",
        log.len(),
        || assert!(re.is_match(&log)),
    );
    println!("    DFA states built: {}", rexa::last_dfa_states());
    time("find      same pattern (Pike VM)", log.len(), || {
        assert!(re.find(&log).is_some())
    });
    // 3. A pattern whose full DFA would have 2^13 states: the cache flushes instead.
    let re = Regex::new("(?:a|b)*a(?:a|b){12}c").unwrap();
    let text: String = (0..1_000_000)
        .map(|i| if (i * 7919) % 3 == 0 { 'a' } else { 'b' })
        .collect();
    time(
        "is_match  (a|b)*a(a|b){12}c over 1 MB (state blow-up)",
        text.len(),
        || assert!(!re.is_match(&text)),
    );
}
