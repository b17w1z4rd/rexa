//! `rexa`: a tiny grep built on the engine.
//!
//! ```text
//! rexa [-i] [-o] [-n] [-c] [-v] PATTERN [FILE...]
//! ```
use rexa::RegexBuilder;
use std::io::{self, BufRead, IsTerminal, Write};

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut flag = |f: &str| {
        let had = args.iter().any(|a| a == f);
        args.retain(|a| a != f);
        had
    };
    let (ci, only, num, count, invert) =
        (flag("-i"), flag("-o"), flag("-n"), flag("-c"), flag("-v"));
    if args.is_empty() {
        eprintln!("usage: rexa [-i] [-o] [-n] [-c] [-v] PATTERN [FILE...]");
        std::process::exit(2);
    }
    let re = match RegexBuilder::new(&args[0]).case_insensitive(ci).build() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("rexa: {e}");
            std::process::exit(2);
        }
    };
    let files: Vec<String> = args[1..].to_vec();
    let color = io::stdout().is_terminal();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    let mut total = 0usize;
    let inputs: Vec<(String, Box<dyn BufRead>)> = if files.is_empty() {
        vec![("-".into(), Box::new(io::BufReader::new(io::stdin())))]
    } else {
        files
            .iter()
            .map(|f| match std::fs::File::open(f) {
                Ok(h) => (
                    f.clone(),
                    Box::new(io::BufReader::new(h)) as Box<dyn BufRead>,
                ),
                Err(e) => {
                    eprintln!("rexa: {f}: {e}");
                    std::process::exit(2);
                }
            })
            .collect()
    };
    let multi = inputs.len() > 1;
    for (name, reader) in inputs {
        let mut n_file = 0;
        for (lineno, line) in reader.lines().enumerate() {
            let Ok(line) = line else { break };
            let hit = re.is_match(&line);
            if hit == invert {
                continue;
            }
            n_file += 1;
            if count {
                continue;
            }
            let prefix = format!(
                "{}{}",
                if multi {
                    format!("{name}:")
                } else {
                    String::new()
                },
                if num {
                    format!("{}:", lineno + 1)
                } else {
                    String::new()
                }
            );
            if only && !invert {
                for m in re.find_iter(&line) {
                    let _ = writeln!(out, "{prefix}{}", m.as_str());
                }
            } else if color && !invert {
                let mut last = 0;
                let mut s = String::new();
                for m in re.find_iter(&line) {
                    s.push_str(&line[last..m.start]);
                    s.push_str(&format!("\x1b[1;31m{}\x1b[0m", m.as_str()));
                    last = m.end;
                }
                s.push_str(&line[last..]);
                let _ = writeln!(out, "{prefix}{s}");
            } else {
                let _ = writeln!(out, "{prefix}{line}");
            }
        }
        if count {
            let _ = writeln!(
                out,
                "{}{n_file}",
                if multi {
                    format!("{name}:")
                } else {
                    String::new()
                }
            );
        }
        total += n_file;
    }
    let _ = out.flush();
    std::process::exit(if total > 0 { 0 } else { 1 });
}
