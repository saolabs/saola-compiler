//! CLI của rust-compiler. Hiện chỉ có `gate <tên>`: chạy một tầng theo hợp đồng
//! stdin/stdout của các cổng golden PHP (`compiler/tests/Parity/<tên>/subject.php`).
use laravel_rust_compiler::hydration::{hash, HydrateIdGenerator, IdMode};
use laravel_rust_compiler::support as sup;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, gate] if cmd == "gate" => run_gate(gate),
        _ => {
            eprintln!("dùng: rust-saoc gate <hydrate-id|id-generator|balanced|source-split|symbol-collector>");
            std::process::exit(2);
        }
    }
}

fn run_gate(name: &str) {
    match name {
        "hydrate-id" => gate_hydrate_id(),
        "id-generator" => gate_id_generator(),
        "balanced" => gate_balanced(),
        "source-split" => gate_source_split(),
        "symbol-collector" => gate_symbol_collector(),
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

/// stdin: mỗi dòng một JSON `{"op":..,"args":[..]}`. stdout: `chỉ_số<TAB>op<TAB>kết_quả`.
fn gate_id_generator() {
    let mut g = HydrateIdGenerator::new();
    let out = io::stdout();
    let mut out = io::BufWriter::new(out.lock());
    let mut index = 0usize;
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(line).expect("JSON hợp lệ");
        let op = v["op"].as_str().expect("op");
        let a = &v["args"];
        let s0 = || a[0].as_str().expect("args[0] là chuỗi").to_string();
        let result = match op {
            "nextElement" => g.next_element(&s0()),
            "pushElement" => g.push_element(&s0()),
            "pushReactive" => g.push_reactive(&s0()),
            "pushCase" => g.push_case(a[0].as_i64().expect("args[0] là số")),
            "pushLoopIteration" => g.push_loop_iteration(&s0(), a[1].as_str()),
            "pushBlock" => g.push_block(&s0()),
            "pushComponent" => g.push_component(),
            "nextOutput" => g.next_output(),
            "nextComponent" => g.next_component(),
            "nextBlockOutlet" => g.next_block_outlet(),
            "nextYield" => g.next_yield(),
            "depth" => g.depth().to_string(),
            "formatJsId" => g.format_js_id(&s0()),
            "reset" => {
                g.reset();
                "null".to_string()
            }
            "popScope" => g.pop_scope().map_or("null".to_string(), |s| format!("scope:{}", s.prefix)),
            other => panic!("op lạ: {other}"),
        };
        writeln!(out, "{index}\t{op}\t{result}").unwrap();
        index += 1;
    }
}

/// Giống `json_encode(.., UNESCAPED_UNICODE|UNESCAPED_SLASHES)` của PHP, kể cả việc PHP
/// vẫn escape U+2028/U+2029.
fn php_json(v: &Value) -> String {
    serde_json::to_string(v).unwrap().replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029")
}

/// stdin: mỗi dòng một chuỗi JSON. stdout: `chuỗi<TAB>kết_quả` của 5 phép quét.
fn gate_balanced() {
    let out = io::stdout();
    let mut out = io::BufWriter::new(out.lock());
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        if line.trim().is_empty() {
            continue;
        }
        let input: String = serde_json::from_str(&line).expect("chuỗi JSON");
        let halves = |at: Option<usize>| match at {
            None => Value::Null,
            Some(i) => json!([&input[..i], &input[i + 1..]]),
        };
        let ok = |v: Value| json!({"ok": true, "value": v});
        let result = json!({
            "splitStrict": ok(json!(sup::split_top_level(&input, ","))),
            "findStrict": ok(halves(sup::find_assignment(&input))),
            "splitLoose": ok(json!(sup::split_top_level_loose(&input, ","))),
            "findLoose": ok(halves(sup::find_assignment_loose(&input))),
            "extract": ok(json!(sup::extract_parens(&input, 0))),
        });
        writeln!(out, "{}\t{}", php_json(&json!(input)), php_json(&result)).unwrap();
    }
}

/// Thư mục gốc repo: tổ tiên đầu tiên có `builder/src/index.js` (như `repoRoot()` của subject.php).
fn repo_root(from: &std::path::Path) -> std::path::PathBuf {
    let mut dir = from.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    loop {
        if dir.join("builder/src/index.js").is_file() {
            return dir;
        }
        match dir.parent() {
            Some(p) => dir = p.to_path_buf(),
            None => panic!("Không tìm thấy repo root"),
        }
    }
}

/// stdin: mỗi dòng một đường dẫn `.sao`. stdout: `đường_dẫn_tương_đối<TAB>json`.
fn gate_source_split() {
    use laravel_rust_compiler::source::SourceSplitter;
    let splitter = SourceSplitter::default();
    let out = io::stdout();
    let mut out = io::BufWriter::new(out.lock());
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let file = line.trim();
        if file.is_empty() {
            continue;
        }
        let path = std::fs::canonicalize(file).unwrap_or_else(|_| file.into());
        let root = repo_root(&path);
        let payload = match splitter.split(&std::fs::read_to_string(file).expect("đọc được tệp")) {
            Ok(p) => json!({
                "declarations": p.declarations,
                "blade": p.blade,
                "bladeWithSSR": p.blade_with_ssr,
                "script": p.script,
                "style": p.style,
                "cleanedContent": p.cleaned_content,
                "wrapperType": p.wrapper_type,
            }),
            Err(_) => json!({"__error__": "Saola\\Compiler\\CompileException"}),
        };
        let relative = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().to_string();
        writeln!(out, "{relative}\t{}", php_json(&payload)).unwrap();
    }
}

/// stdin: đường dẫn `.sao`. stdout: `đường_dẫn_tương_đối<TAB>json` — bảng ký hiệu tầng gốc theo thứ tự khoá.
fn gate_symbol_collector() {
    use laravel_rust_compiler::preprocessor::SymbolCollector;
    let out = io::stdout();
    let mut out = io::BufWriter::new(out.lock());
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let file = line.trim();
        if file.is_empty() {
            continue;
        }
        let path = std::fs::canonicalize(file).unwrap_or_else(|_| file.into());
        let root = repo_root(&path);
        let mut collector = SymbolCollector::default();
        let table = collector.collect(&std::fs::read_to_string(file).expect("đọc được tệp"));
        let mut payload = serde_json::Map::new();
        for (name, s) in table.root_entries() {
            payload.insert(
                name.clone(),
                json!({
                    "type": s.ty.as_str(),
                    "source": s.source,
                    "stateOf": s.state_of,
                    "assetPath": s.asset_path,
                    "pattern": s.pattern,
                }),
            );
        }
        let relative = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().to_string();
        writeln!(out, "{relative}\t{}", php_json(&Value::Object(payload))).unwrap();
    }
}
