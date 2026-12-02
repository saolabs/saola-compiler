//! CLI của rust-compiler. Hiện chỉ có `gate <tên>`: chạy một tầng theo hợp đồng
//! stdin/stdout của các cổng golden PHP (`compiler/tests/Parity/<tên>/subject.php`).
use laravel_rust_compiler::hydration::{hash, IdMode};
use std::io::{self, BufRead, Write};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, gate] if cmd == "gate" => run_gate(gate),
        _ => {
            eprintln!("dùng: rust-saoc gate <hydrate-id>");
            std::process::exit(2);
        }
    }
}

fn run_gate(name: &str) {
    match name {
        "hydrate-id" => gate_hydrate_id(),
        other => {
            eprintln!("rust-saoc: cổng '{other}' chưa port");
            std::process::exit(2);
        }
    }
}

/// stdin: mỗi dòng một base_id. stdout: `mode<TAB>id<TAB>hash`, lần lượt 4 mode.
fn gate_hydrate_id() {
    let ids: Vec<String> = io::stdin()
        .lock()
        .lines()
        .map(|l| l.unwrap().trim_end_matches('\n').to_string())
        .filter(|l| !l.trim().is_empty())
        .collect();
    let out = io::stdout();
    let mut out = io::BufWriter::new(out.lock());
    for mode in ["terse", "compact", "md5", "raw"] {
        let m = IdMode::parse(mode);
        for id in &ids {
            writeln!(out, "{mode}\t{id}\t{}", hash(id, m)).unwrap();
        }
    }
}
