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
        [cmd, file] if cmd == "expr-census" => expr_census(file),
        [cmd, file] if cmd == "expr-diff" => expr_diff(file),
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

/// Thống kê parser IR trên corpus (`tools/extract_expressions.py`): mỗi dòng `kind<TAB>tệp<TAB>JSON`.
/// Kiểm: parse được hay lỗi theo loại, và round-trip `parse(print(parse(x))) == parse(x)`.
fn expr_census(file: &str) {
    use laravel_rust_compiler::expr::*;
    use std::collections::{BTreeMap, HashSet};

    #[derive(Default)]
    struct Stat {
        rows: usize,
        ok_rows: usize,
        unique: HashSet<String>,
        ok_unique: HashSet<String>,
        errors: BTreeMap<&'static str, (usize, Vec<(String, String)>)>,
        roundtrip_fail: Vec<String>,
    }
    let mut stats: BTreeMap<String, Stat> = BTreeMap::new();
    let mut funcs: BTreeMap<String, usize> = BTreeMap::new();
    let mut methods: BTreeMap<String, usize> = BTreeMap::new();

    fn walk(e: &Expr, f: &mut dyn FnMut(&Expr)) {
        f(e);
        match e {
            Expr::Template(ps) => ps.iter().for_each(|p| if let TemplatePart::Expr(x) = p { walk(x, f) }),
            Expr::Member { obj, .. } => walk(obj, f),
            Expr::Index { obj, key, .. } => { walk(obj, f); walk(key, f) }
            Expr::Call { callee, args, .. } => { walk(callee, f); args.iter().for_each(|a| walk(a, f)) }
            Expr::Unary { expr, .. } => walk(expr, f),
            Expr::Binary { left, right, .. } | Expr::Logical { left, right, .. } => { walk(left, f); walk(right, f) }
            Expr::Ternary { cond, then, otherwise } => { walk(cond, f); walk(then, f); walk(otherwise, f) }
            Expr::Array(xs) => xs.iter().for_each(|x| walk(x, f)),
            Expr::Object(es) => es.iter().for_each(|en| match en {
                ObjectEntry::Flag(x) => walk(x, f),
                ObjectEntry::Pair(k, v) => { if let ObjectKey::Computed(c) = k { walk(c, f) } walk(v, f) }
            }),
            Expr::Arrow { body, .. } => walk(body, f),
            Expr::Cast { expr, .. } => walk(expr, f),
            Expr::Assign { target, value } => { walk(target, f); walk(value, f) }
            _ => {}
        }
    }

    for line in std::fs::read_to_string(file).expect("đọc corpus").lines() {
        let mut it = line.splitn(3, '\t');
        let (Some(kind), Some(path), Some(raw)) = (it.next(), it.next(), it.next()) else { continue };
        let src: String = serde_json::from_str(raw).expect("JSON");
        let st = stats.entry(kind.to_string()).or_default();
        st.rows += 1;
        st.unique.insert(src.clone());

        // Trả về (các biểu thức đã parse, chuỗi in lại, kết quả parse lại)
        let result: Result<(Vec<Expr>, String, Result<Vec<Expr>, ParseError>), ParseError> = match kind {
            "handler" => parse_handler(&src).map(|es| {
                let printed = es.iter().map(print).collect::<Vec<_>>().join("; ");
                let again = parse_handler(&printed);
                (es, printed, again)
            }),
            "foreach" => parse_foreach_head(&src).map(|h| {
                let printed = match &h.key {
                    Some(k) => format!("{} as {k} => {}", print(&h.source), h.item),
                    None => format!("{} as {}", print(&h.source), h.item),
                };
                let again = parse_foreach_head(&printed).map(|h2| vec![h2.source]);
                (vec![h.source], printed, again)
            }),
            _ => parse_expr(&src).map(|e| {
                let printed = print(&e);
                let again = parse_expr(&printed).map(|x| vec![x]);
                (vec![e], printed, again)
            }),
        };
        match result {
            Ok((es, printed, again)) => {
                st.ok_rows += 1;
                st.ok_unique.insert(src.clone());
                if again.as_ref().map(|a| a != &es).unwrap_or(true) {
                    st.roundtrip_fail.push(format!("{src}  ⇒  {printed}"));
                }
                for e in &es {
                    walk(e, &mut |n| {
                        if let Expr::Call { callee, .. } = n {
                            match &**callee {
                                Expr::Ident(name) => *funcs.entry(name.clone()).or_default() += 1,
                                Expr::Member { name, .. } => *methods.entry(name.clone()).or_default() += 1,
                                _ => {}
                            }
                        }
                    });
                }
            }
            Err(e) => {
                let ent = st.errors.entry(e.kind.name()).or_default();
                ent.0 += 1;
                if ent.1.len() < 4 && !ent.1.iter().any(|(s, _)| s == &src) {
                    ent.1.push((src.clone(), path.to_string()));
                }
            }
        }
    }

    let (mut rows, mut ok) = (0, 0);
    for (kind, st) in &stats {
        println!("== {kind}: {} dòng ({} khác nhau); parse được {} dòng ({} khác nhau); round-trip lệch {}",
            st.rows, st.unique.len(), st.ok_rows, st.ok_unique.len(), st.roundtrip_fail.len());
        for (name, (n, ex)) in &st.errors {
            println!("   lỗi {name}: {n}");
            for (src, path) in ex {
                println!("      {:?}   [{}]", &src[..src.len().min(110)], path);
            }
        }
        for f in st.roundtrip_fail.iter().take(5) {
            println!("   ROUNDTRIP: {}", &f[..f.len().min(200)]);
        }
        rows += st.rows;
        ok += st.ok_rows;
    }
    println!("== TỔNG: {ok}/{rows} dòng parse được ({:.2}%)", 100.0 * ok as f64 / rows.max(1) as f64);
    let top = |m: &BTreeMap<String, usize>| {
        let mut v: Vec<_> = m.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        v.into_iter().take(25).map(|(k, n)| format!("{k}:{n}")).collect::<Vec<_>>().join(" ")
    };
    println!("hàm tự do: {}", top(&funcs));
    println!("method: {}", top(&methods));
}

/// So IR với pipeline PHP: `oracle.tsv` (tools/oracle_expr.php) có nguồn và JS cuối cùng của PHP.
/// Parse cả hai bằng parser IR, chuẩn hoá tiền tố helper rồi so chuỗi in chuẩn.
fn expr_diff(file: &str) {
    use laravel_rust_compiler::expr::*;
    use std::collections::BTreeMap;

    /// Bỏ phần PHP/JS thêm vào mà IR coi là chi tiết của emitter: `App.Helper.f(..)` → `f(..)`, `__loop` → `loop`.
    fn norm(e: Expr) -> Expr {
        let b = |x: Box<Expr>| Box::new(norm(*x));
        match e {
            Expr::Ident(n) if n == "__loop" => Expr::Ident("loop".into()),
            Expr::Call { callee, args, optional } => {
                let callee = match *callee {
                    Expr::Member { obj, name, .. }
                        if matches!(&*obj, Expr::Member { obj: o, name: h, .. }
                            if matches!(&**o, Expr::Ident(a) if a == "App") && (h == "Helper" || h == "View")) =>
                    {
                        Box::new(Expr::Ident(name))
                    }
                    other => b(Box::new(other)),
                };
                Expr::Call { callee, args: args.into_iter().map(norm).collect(), optional }
            }
            Expr::Member { obj, name, optional } => Expr::Member { obj: b(obj), name, optional },
            Expr::Index { obj, key, optional } => Expr::Index { obj: b(obj), key: b(key), optional },
            Expr::Unary { op, expr } => Expr::Unary { op, expr: b(expr) },
            Expr::Binary { op, left, right } => Expr::Binary { op, left: b(left), right: b(right) },
            Expr::Logical { op, left, right } => Expr::Logical { op, left: b(left), right: b(right) },
            Expr::Ternary { cond, then, otherwise } => Expr::Ternary { cond: b(cond), then: b(then), otherwise: b(otherwise) },
            Expr::Array(xs) => Expr::Array(xs.into_iter().map(norm).collect()),
            Expr::Object(es) => Expr::Object(
                es.into_iter()
                    .map(|en| match en {
                        ObjectEntry::Flag(x) => ObjectEntry::Flag(norm(x)),
                        ObjectEntry::Pair(k, v) => {
                            // `{'slug': x}` và `{slug: x}` là cùng một thứ: chỉ khác kiểu viết khoá.
                            let k = match k {
                                ObjectKey::Str(s) if !s.is_empty()
                                    && s.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
                                    && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$') => ObjectKey::Ident(s),
                                other => other,
                            };
                            ObjectEntry::Pair(k, norm(v))
                        }
                    })
                    .collect(),
            ),
            Expr::Arrow { params, body } => Expr::Arrow { params, body: b(body) },
            Expr::Cast { expr, ty } => Expr::Cast { expr: b(expr), ty },
            Expr::Assign { target, value } => Expr::Assign { target: b(target), value: b(value) },
            other => other,
        }
    }
    /// Các phép viết lại HỆ THỐNG mà pipeline PHP làm (và emitter IR-1 sẽ phải tái hiện hoặc bỏ có chủ đích).
    /// Trả biểu thức đã viết lại và cờ những phép đã áp dụng.
    fn php_rewrites(e: Expr, used: &mut std::collections::BTreeSet<&'static str>) -> Expr {
        let r = |x: Box<Expr>, used: &mut std::collections::BTreeSet<&'static str>| Box::new(php_rewrites(*x, used));
        match e {
            Expr::Ident(n) if n == "$event" => {
                used.insert("$event→event");
                Expr::Ident("event".into())
            }
            Expr::Member { obj, name, optional } if name == "length" && !optional => {
                used.insert(".length→count()");
                Expr::Call { callee: Box::new(Expr::Ident("count".into())), args: vec![php_rewrites(*obj, used)], optional: false }
            }
            Expr::Object(es) if es.is_empty() => {
                used.insert("{}→[] (ĐỔI NGỮ NGHĨA)");
                Expr::Array(vec![])
            }
            Expr::Call { callee, args, optional } if matches!(&*callee, Expr::Member { name, optional: false, .. }
                if matches!(name.as_str(), "includes" | "join" | "startsWith" | "endsWith" | "trim")) =>
            {
                let Expr::Member { obj, name, .. } = *callee else { unreachable!() };
                let obj = php_rewrites(*obj, used);
                let mut args: Vec<Expr> = args.into_iter().map(|a| php_rewrites(a, used)).collect();
                let (func, ordered): (&str, Vec<Expr>) = match name.as_str() {
                    "includes" => ("in_array", { args.push(obj); args }),
                    "join" => ("implode", { if args.is_empty() { args.push(Expr::Str(",".into())); } args.push(obj); args }),
                    "startsWith" => ("str_starts_with", { args.insert(0, obj); args }),
                    "endsWith" => ("str_ends_with", { args.insert(0, obj); args }),
                    _ => ("trim", vec![obj]),
                };
                used.insert(match name.as_str() {
                    "includes" => ".includes→in_array",
                    "join" => ".join→implode",
                    "startsWith" => ".startsWith→str_starts_with",
                    "endsWith" => ".endsWith→str_ends_with",
                    _ => ".trim→trim()",
                });
                Expr::Call { callee: Box::new(Expr::Ident(func.into())), args: ordered, optional }
            }
            Expr::Call { callee, args, optional } => {
                let args: Vec<Expr> = args.into_iter().map(|a| php_rewrites(a, used)).collect();
                let callee = match *callee {
                    Expr::Ident(n) if n == "__" || n == "trans" => {
                        used.insert("__/trans→text");
                        Box::new(Expr::Ident("text".into()))
                    }
                    Expr::Ident(n) if n == "route" => {
                        used.insert("route→App.Router.getURL");
                        Box::new(Expr::Member {
                            obj: Box::new(Expr::Member { obj: Box::new(Expr::Ident("App".into())), name: "Router".into(), optional: false }),
                            name: "getURL".into(),
                            optional: false,
                        })
                    }
                    other => r(Box::new(other), used),
                };
                Expr::Call { callee, args, optional }
            }
            Expr::Member { obj, name, optional } => Expr::Member { obj: r(obj, used), name, optional },
            Expr::Index { obj, key, optional } => Expr::Index { obj: r(obj, used), key: r(key, used), optional },
            Expr::Unary { op, expr } => Expr::Unary { op, expr: r(expr, used) },
            Expr::Binary { op, left, right } => Expr::Binary { op, left: r(left, used), right: r(right, used) },
            Expr::Logical { op, left, right } => Expr::Logical { op, left: r(left, used), right: r(right, used) },
            Expr::Ternary { cond, then, otherwise } => Expr::Ternary { cond: r(cond, used), then: r(then, used), otherwise: r(otherwise, used) },
            Expr::Array(xs) => Expr::Array(xs.into_iter().map(|x| php_rewrites(x, used)).collect()),
            Expr::Object(es) => Expr::Object(
                es.into_iter()
                    .map(|en| match en {
                        ObjectEntry::Flag(x) => ObjectEntry::Flag(php_rewrites(x, used)),
                        ObjectEntry::Pair(k, v) => ObjectEntry::Pair(k, php_rewrites(v, used)),
                    })
                    .collect(),
            ),
            Expr::Arrow { params, body } => Expr::Arrow { params, body: r(body, used) },
            Expr::Cast { expr, ty } => Expr::Cast { expr: r(expr, used), ty },
            Expr::Assign { target, value } => Expr::Assign { target: r(target, used), value: r(value, used) },
            other => other,
        }
    }
    let rewritten = |kind: &str, src: &str| -> Option<(String, std::collections::BTreeSet<&'static str>)> {
        let mut used = std::collections::BTreeSet::new();
        let es = if kind == "handler" { parse_handler(src).ok()? } else { vec![parse_expr(src).ok()?] };
        let printed = es.into_iter().map(|e| print(&norm(php_rewrites(e, &mut used)))).collect::<Vec<_>>().join("; ");
        Some((printed, used))
    };
    let parse_any = |kind: &str, src: &str| -> Result<String, ParseError> {
        if kind == "handler" {
            parse_handler(src).map(|es| es.into_iter().map(|e| print(&norm(e))).collect::<Vec<_>>().join("; "))
        } else {
            parse_expr(src).map(|e| print(&norm(e)))
        }
    };

    let (mut total, mut equal, mut src_fail, mut js_fail, mut explained) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut rule_sets: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_kind: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut diffs: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut js_fails: BTreeMap<String, usize> = BTreeMap::new();
    for line in std::fs::read_to_string(file).expect("đọc oracle").lines() {
        let f: Vec<&str> = line.splitn(4, '\t').collect();
        if f.len() < 4 {
            continue;
        }
        let src: String = serde_json::from_str(f[2]).unwrap();
        let js: String = serde_json::from_str(f[3]).unwrap();
        total += 1;
        let ent = by_kind.entry(f[0].to_string()).or_default();
        ent.0 += 1;
        let a = match parse_any(f[0], &src) {
            Ok(a) => a,
            Err(_) => {
                src_fail += 1;
                continue;
            }
        };
        let b = match parse_any(f[0], &js) {
            Ok(b) => b,
            Err(e) => {
                js_fail += 1;
                *js_fails.entry(format!("{} :: {js}", e.kind.name())).or_default() += 1;
                continue;
            }
        };
        if a == b {
            equal += 1;
            ent.1 += 1;
        } else if let Some((ra, used)) = rewritten(f[0], &src).filter(|(ra, _)| *ra == b) {
            let _ = ra;
            explained += 1;
            *rule_sets.entry(used.iter().cloned().collect::<Vec<_>>().join(" + ")).or_default() += 1;
        } else {
            *diffs.entry((a, b)).or_default() += 1;
        }
    }
    println!(
        "tổng {total}; nguồn parse lỗi {src_fail}; JS của PHP parse lỗi {js_fail}; GIỐNG {equal}; GIẢI THÍCH ĐƯỢC bằng phép viết lại {explained}; CHƯA GIẢI THÍCH {}",
        diffs.values().sum::<usize>()
    );
    let mut rs: Vec<_> = rule_sets.iter().collect();
    rs.sort_by(|a, b| b.1.cmp(a.1));
    for (r, n) in rs {
        println!("   {n:5}x  {r}");
    }
    for (k, (n, ok)) in &by_kind {
        println!("  {k}: {ok}/{n} giống");
    }
    let mut v: Vec<_> = diffs.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    println!("--- {} cặp khác nhau (nhiều nhất trước)", v.len());
    for ((a, b), n) in v.iter().take(40) {
        println!("{n:5}x  IR : {}\n        PHP: {}", &a[..a.len().min(140)], &b[..b.len().min(140)]);
    }
    let mut j: Vec<_> = js_fails.into_iter().collect();
    j.sort_by(|a, b| b.1.cmp(&a.1));
    println!("--- JS của PHP không parse được: {} loại", j.len());
    for (m, n) in j.iter().take(12) {
        println!("{n:5}x {}", &m[..m.len().min(170)]);
    }
}
