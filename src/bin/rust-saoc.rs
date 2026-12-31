//! CLI của rust-compiler: `gate <tên>` (cổng golden PHP), `view-*` (công cụ đối chiếu) và `compile` (hợp đồng của `saoc` PHP
//! mà `@saolabs/builder` gọi: `compile <tệp|-> --json ...` → `{js, blade, ...}`).
use saola_compiler::hydration::{hash, HydrateIdGenerator, IdMode};
use saola_compiler::support as sup;
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

fn main() {
    // `--ui-lib=tên=thư_mục` (lặp được, ở bất kỳ vị trí nào): thư viện component cho `@use tên::…`
    let (libs, args): (Vec<String>, Vec<String>) = std::env::args().skip(1).partition(|a| a.starts_with("--ui-lib="));
    for l in &libs {
        if let Err(e) = saola_compiler::view::uilib::register_flag(&l["--ui-lib=".len()..]) {
            eprintln!("lỗi: {e}");
            std::process::exit(2);
        }
    }
    match args.as_slice() {
        // saola-kit in tên/phiên bản compiler đang dùng, để bản cũ trên PATH không lọt qua im lặng
        [flag] if flag == "--version" || flag == "-V" => println!("rust-saoc {}", env!("CARGO_PKG_VERSION")),
        [cmd, gate] if cmd == "gate" => run_gate(gate),
        [cmd, rest @ ..] if cmd == "lint" => lint_cmd(rest),
        [cmd, file] if cmd == "expr-census" => expr_census(file),
        [cmd, file, rest @ ..] if cmd == "view-render" => view_render(file, rest, false),
        [cmd, file, rest @ ..] if cmd == "view-html" => view_render(file, rest, true),
        [cmd, file] if cmd == "view-script" => view_script(file),
        [cmd, file] if cmd == "view-meta" => view_meta(file),
        // `view-file <tệp.sao> [--view-format=class|descriptor] [--view-path=<khoá view>]`
        // Không có `--view-path` thì đường dẫn view là `parity.view` (công cụ so khớp); bản build thật phải truyền khoá view
        // (vd `web.modules.home.about`) để mỗi view có định danh riêng — client dùng nó làm khoá bộ nhớ đệm/chuỗi layout.
        [cmd, file, flags @ ..] if cmd == "view-file" => {
            let mut format = saola_compiler::view::ViewFormat::Class;
            let mut view_path: Option<&str> = None;
            for flag in flags {
                if let Some(v) = flag.strip_prefix("--view-format=") {
                    match saola_compiler::view::ViewFormat::parse(v) {
                        Some(f) => format = f,
                        None => {
                            eprintln!("--view-format phải là class hoặc descriptor");
                            std::process::exit(2);
                        }
                    }
                } else if let Some(v) = flag.strip_prefix("--view-path=") {
                    view_path = Some(v);
                } else {
                    eprintln!("tuỳ chọn lạ: {flag}");
                    std::process::exit(2);
                }
            }
            view_file(file, format, view_path.unwrap_or("parity.view"))
        }
        [cmd, file] if cmd == "view-ssr" => view_ssr(file),
        // `view-swiftui <tệp.sao> [--name=<Struct>] [--layouts=<thư mục>]`: mã SwiftUI của view (N1). Có `--layouts` thì giải `@extends` từ
        // `<thư mục>/<tên>.sao`; không có thì nội dung các `@block` đi vào NativeShell.
        [cmd, root, files @ ..] if cmd == "ts-swift" => ts_native(root, files, false),
        [cmd, root, files @ ..] if cmd == "ts-kotlin" => ts_native(root, files, true),
        [cmd, file, flags @ ..] if cmd == "view-swiftui" => view_swiftui(file, flags),
        [cmd, file, flags @ ..] if cmd == "native-routes" => native_routes(file, flags),
        [cmd, dir, flags @ ..] if cmd == "native-build" => native_build(dir, flags),
        [cmd, file, flags @ ..] if cmd == "compile" => compile_cmd(file, flags),
        [cmd, file] if cmd == "handler-diff" => handler_diff(file),
        [cmd] if cmd == "normalize-js" => {
            let mut s = String::new();
            io::Read::read_to_string(&mut io::stdin(), &mut s).unwrap();
            print!("{}", norm_js(&s));
        }
        // `js-same <rust.js> <php.js>`: thoát 0 nếu giống nhau sau chuẩn hoá hình thức, hoặc chỉ khác ở khoá phản ứng mà Rust ⊆ PHP
        [cmd, rust, php] if cmd == "js-same" => {
            let (r, p) = (std::fs::read_to_string(rust).unwrap(), std::fs::read_to_string(php).unwrap());
            std::process::exit(if norm_js(&r) == norm_js(&p) || keys_subset(&r, &p) { 0 } else { 1 });
        }
        // `jinja-js`: mỗi dòng stdin là một biểu thức Jinja → in biểu thức JS đã hạ (mỗi dòng một kết quả, `ERROR: …` nếu bị từ chối)
        [cmd] if cmd == "jinja-js" => {
            use saola_compiler::expr::{jinja_dialect, lower, parse_expr, print, LowerCtx};
            use saola_compiler::preprocessor::SymbolTable;
            let mut input = String::new();
            io::Read::read_to_string(&mut io::stdin(), &mut input).unwrap();
            let (table, methods) = (SymbolTable::default(), std::collections::HashSet::new());
            let cx = LowerCtx { symbols: &table, user_methods: &methods, event: false, asset_prefix: "" };
            let _g = jinja_dialect(true);
            for line in input.lines() {
                match parse_expr(line) {
                    Ok(e) => println!("{}", print(&lower(&e, &cx))),
                    Err(err) => println!("ERROR: {err}"),
                }
            }
        }
        [cmd, rust, php] if cmd == "policy-same" => {
            let (r, p) = (std::fs::read_to_string(rust).unwrap(), std::fs::read_to_string(php).unwrap());
            let (r, p) = normalize_bare_modifiers(&r, &p);
            if std::env::var("DEBUG_POLICY").is_ok() {
                let pp = spurious_output_to_text(&in_array_to_includes(&p));
                let (a, b) = (norm_js(&r.replace("{}", "[]")), norm_js(&pp));
                let at = a.chars().zip(b.chars()).position(|(x, y)| x != y).unwrap_or(0);
                eprintln!("lệch tại {at}:\n R: {}\n P: {}", &a[at.saturating_sub(60)..(at + 80).min(a.len())], &b[at.saturating_sub(60)..(at + 80).min(b.len())]);
            }
            let p = drop_extra_exports(&r, &p);
            if std::env::var("DEBUG_POLICY").is_ok() {
                let (rl, pl): (Vec<&str>, Vec<&str>) = (r.split('\n').collect(), p.split('\n').collect());
                eprintln!("render dòng R={:?} P={:?}", rl.iter().position(|l| l.contains("render: function () {")), pl.iter().position(|l| l.contains("render: function () {")));
                if let Some(i) = rl.iter().zip(&pl).position(|(a, b)| a != b) { eprintln!("dòng đầu lệch {i}:\n R {}\n P {}", rl[i].chars().take(160).collect::<String>(), pl[i].chars().take(160).collect::<String>()); }
            }
            std::process::exit(if file_policy(&r, &p) { 0 } else { 1 });
        }
        [cmd, files @ ..] if cmd == "css-facts" => css_facts(files),
        [cmd, file, root] if cmd == "expr-diff" => expr_diff(&[file.clone(), root.clone()]),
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
    use saola_compiler::source::SourceSplitter;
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
    use saola_compiler::preprocessor::SymbolCollector;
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
    use saola_compiler::expr::*;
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
            Expr::Cast { expr, .. } | Expr::Paren(expr) => walk(expr, f),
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

/// So emitter IR-1 với pipeline PHP: `oracle.tsv` (tools/oracle_expr.php) có nguồn, JS cuối cùng của PHP và
/// method của view. Với mỗi dòng: parse nguồn → hạ xuống JS (`lower`) → in; so với JS của PHP đã parse+in lại.
/// Khác biệt CÓ CHỦ ĐÍCH (giữ phương thức JS gốc, giữ `{}`) được áp lên IR trước khi hạ để chứng minh phần còn lại khớp.
fn expr_diff(args: &[String]) {
    use saola_compiler::expr::*;
    use saola_compiler::preprocessor::SymbolCollector;
    use saola_compiler::source::SourceSplitter;
    use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

    let (file, root) = (&args[0], std::path::Path::new(&args[1]));

    /// `{'slug': x}` và `{slug: x}` chỉ khác kiểu viết khoá.
    fn norm_keys(e: Expr) -> Expr {
        let b = |x: Box<Expr>| Box::new(norm_keys(*x));
        match e {
            Expr::Member { obj, name, optional } => Expr::Member { obj: b(obj), name, optional },
            Expr::Index { obj, key, optional } => Expr::Index { obj: b(obj), key: b(key), optional },
            Expr::Call { callee, args, optional } => Expr::Call { callee: b(callee), args: args.into_iter().map(norm_keys).collect(), optional },
            Expr::Unary { op, expr } => Expr::Unary { op, expr: b(expr) },
            Expr::Binary { op, left, right } => Expr::Binary { op, left: b(left), right: b(right) },
            Expr::Logical { op, left, right } => Expr::Logical { op, left: b(left), right: b(right) },
            Expr::Ternary { cond, then, otherwise } => Expr::Ternary { cond: b(cond), then: b(then), otherwise: b(otherwise) },
            Expr::Array(xs) => Expr::Array(xs.into_iter().map(norm_keys).collect()),
            Expr::Object(es) => Expr::Object(
                es.into_iter()
                    .map(|en| match en {
                        ObjectEntry::Flag(x) => ObjectEntry::Flag(norm_keys(x)),
                        ObjectEntry::Pair(k, v) => {
                            let k = match k {
                                ObjectKey::Str(s) if !s.is_empty()
                                    && s.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_' || c == '$')
                                    && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$') => ObjectKey::Ident(s),
                                other => other,
                            };
                            ObjectEntry::Pair(k, norm_keys(v))
                        }
                    })
                    .collect(),
            ),
            Expr::Arrow { params, body } => Expr::Arrow { params, body: b(body) },
            Expr::Cast { expr, ty } => Expr::Cast { expr: b(expr), ty },
            Expr::Paren(expr) => Expr::Paren(b(expr)),
            Expr::Assign { target, value } => Expr::Assign { target: b(target), value: b(value) },
            Expr::Template(ps) => Expr::Template(ps.into_iter().map(|p| match p { TemplatePart::Expr(x) => TemplatePart::Expr(norm_keys(x)), t => t }).collect()),
            other => other,
        }
    }

    /// Các phép viết lại CỦA PHP mà IR cố ý KHÔNG làm. Áp chúng lên IR để mô phỏng PHP.
    fn php_policy(e: Expr, used: &mut BTreeSet<&'static str>) -> Expr {
        let r = |x: Box<Expr>, u: &mut BTreeSet<&'static str>| Box::new(php_policy(*x, u));
        match e {
            Expr::Object(es) if es.is_empty() => {
                used.insert("{}→[] (đổi ngữ nghĩa)");
                Expr::Array(vec![])
            }
            Expr::Member { obj, name, optional: false } if name == "length" => {
                used.insert(".length→count()");
                Expr::Call { callee: Box::new(Expr::Ident("count".into())), args: vec![php_policy(*obj, used)], optional: false }
            }
            Expr::Call { callee, args, optional } if matches!(&*callee, Expr::Member { name, optional: false, .. }
                if matches!(name.as_str(), "includes" | "join" | "startsWith" | "endsWith" | "trim")) =>
            {
                let Expr::Member { obj, name, .. } = *callee else { unreachable!() };
                let obj = php_policy(*obj, used);
                let mut args: Vec<Expr> = args.into_iter().map(|a| php_policy(a, used)).collect();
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
            Expr::Member { obj, name, optional } => Expr::Member { obj: r(obj, used), name, optional },
            Expr::Index { obj, key, optional } => Expr::Index { obj: r(obj, used), key: r(key, used), optional },
            Expr::Call { callee, args, optional } => Expr::Call { callee: r(callee, used), args: args.into_iter().map(|a| php_policy(a, used)).collect(), optional },
            Expr::Unary { op, expr } => Expr::Unary { op, expr: r(expr, used) },
            Expr::Binary { op, left, right } => Expr::Binary { op, left: r(left, used), right: r(right, used) },
            Expr::Logical { op, left, right } => Expr::Logical { op, left: r(left, used), right: r(right, used) },
            Expr::Ternary { cond, then, otherwise } => Expr::Ternary { cond: r(cond, used), then: r(then, used), otherwise: r(otherwise, used) },
            Expr::Array(xs) => Expr::Array(xs.into_iter().map(|x| php_policy(x, used)).collect()),
            Expr::Object(es) => Expr::Object(
                es.into_iter()
                    .map(|en| match en {
                        ObjectEntry::Flag(x) => ObjectEntry::Flag(php_policy(x, used)),
                        ObjectEntry::Pair(k, v) => ObjectEntry::Pair(k, php_policy(v, used)),
                    })
                    .collect(),
            ),
            Expr::Arrow { params, body } => Expr::Arrow { params, body: r(body, used) },
            Expr::Cast { expr, ty } => Expr::Cast { expr: r(expr, used), ty },
            Expr::Paren(expr) => Expr::Paren(r(expr, used)),
            Expr::Assign { target, value } => Expr::Assign { target: r(target, used), value: r(value, used) },
            Expr::Template(ps) => Expr::Template(ps.into_iter().map(|p| match p { TemplatePart::Expr(x) => TemplatePart::Expr(php_policy(x, used)), t => t }).collect()),
            other => other,
        }
    }

    // Bảng ký hiệu theo tệp (SymbolCollector + SourceSplitter của Rust), dùng lại cho mọi biểu thức cùng tệp.
    let mut tables: HashMap<String, saola_compiler::preprocessor::SymbolTable> = HashMap::new();
    let splitter = SourceSplitter::default();

    let (mut total, mut exact, mut policy, mut src_fail, mut js_fail) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut rule_sets: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_kind: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut diffs: BTreeMap<(String, String), usize> = BTreeMap::new();

    for line in std::fs::read_to_string(file).expect("đọc oracle").lines() {
        let f: Vec<&str> = line.splitn(5, '\t').collect();
        if f.len() < 5 {
            continue;
        }
        let kind = f[0];
        let src: String = serde_json::from_str(f[2]).unwrap();
        let php_js: String = serde_json::from_str(f[3]).unwrap();
        let methods: HashSet<String> = serde_json::from_str::<Vec<String>>(f[4]).unwrap_or_default().into_iter().collect();
        total += 1;
        let ent = by_kind.entry(kind.to_string()).or_default();
        ent.0 += 1;

        let table = tables.entry(f[1].to_string()).or_insert_with(|| {
            let text = std::fs::read_to_string(root.join(f[1])).unwrap_or_default();
            let parts = splitter.split(&text).expect("tách được");
            let full = [parts.declarations.join("\n"), parts.blade.clone(), parts.blade_with_ssr.clone()].join("\n");
            let mut c = SymbolCollector::default();
            c.collect(&full).clone()
        });
        let cx = LowerCtx { symbols: table, user_methods: &methods, event: kind == "handler", asset_prefix: "static/saola/web/assets/" };

        let parse = |s: &str| -> Result<Vec<Expr>, ParseError> {
            if kind == "handler" { parse_handler(s) } else { parse_expr(s).map(|e| vec![e]) }
        };
        let show = |es: &[Expr]| es.iter().map(|e| print(&norm_keys(e.clone()))).collect::<Vec<_>>().join("; ");

        let Ok(a) = parse(&src) else {
            src_fail += 1;
            continue;
        };
        let Ok(b) = parse(&php_js) else {
            js_fail += 1;
            continue;
        };
        let b_s = show(&b);
        let lowered = |es: Vec<Expr>| es.iter().map(|e| lower(e, &cx)).collect::<Vec<_>>();
        if show(&lowered(a.clone())) == b_s {
            exact += 1;
            ent.1 += 1;
            continue;
        }
        let mut used = BTreeSet::new();
        let policed: Vec<Expr> = a.iter().map(|e| php_policy(e.clone(), &mut used)).collect();
        if !used.is_empty() && show(&lowered(policed.clone())) == b_s {
            policy += 1;
            ent.1 += 1;
            *rule_sets.entry(used.iter().cloned().collect::<Vec<_>>().join(" + ")).or_default() += 1;
        } else {
            *diffs.entry((show(&lowered(policed)), b_s)).or_default() += 1;
        }
    }
    println!(
        "tổng {total}; nguồn parse lỗi {src_fail}; JS của PHP parse lỗi {js_fail}; GIỐNG HỆT {exact}; KHÁC DO CHÍNH SÁCH (includes/join/length/{{}} gốc) {policy}; CHƯA GIẢI THÍCH {}",
        diffs.values().sum::<usize>()
    );
    for (k, (n, ok)) in &by_kind {
        println!("  {k}: {ok}/{n}");
    }
    let mut rs: Vec<_> = rule_sets.iter().collect();
    rs.sort_by(|a, b| b.1.cmp(a.1));
    for (r, n) in rs {
        println!("   {n:5}x  chính sách: {r}");
    }
    let mut v: Vec<_> = diffs.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    println!("--- {} cặp chưa giải thích", v.len());
    for ((a, b), n) in v.iter().take(25) {
        println!("{n:5}x  IR : {}\n        PHP: {}", &a[..a.len().min(150)], &b[..b.len().min(150)]);
    }
}

/// `view-render <tệp.sao>`: in thân `render()` (dạng cuối) do emitter IR view sinh, hoặc `UNSUPPORTED: lý do` (thoát 3).
fn view_render(file: &str, flags: &[String], html_out: bool) {
    use saola_compiler::source::SourceSplitter;
    use saola_compiler::view::{compile_render_legacy, compile_render_with, CssFacts, Whitespace};
    let (mut html_ws, mut css_files, mut branch, mut assume_no_css, mut legacy) = (false, Vec::new(), 0usize, false, false);
    let mut it = flags.iter();
    while let Some(f) = it.next() {
        match f.as_str() {
            "--html-whitespace" => html_ws = true,
            "--css" => css_files.push(it.next().expect("--css cần đường dẫn").clone()),
            "--assume-no-css" => assume_no_css = true,
            "--legacy-access-params" => legacy = true,
            "--branch" => branch = it.next().expect("--branch cần số").parse().expect("số nhánh"),
            other => {
                eprintln!("cờ lạ: {other}");
                std::process::exit(2);
            }
        }
    }
    let text = std::fs::read_to_string(file).expect("đọc được tệp");
    let parts = SourceSplitter::default().split(&text).expect("tách được");
    let ws = if html_ws {
        let css: Vec<String> = css_files.iter().map(|f| std::fs::read_to_string(f).expect("đọc được CSS")).collect();
        let refs: Vec<&str> = css.iter().map(String::as_str).collect();
        // `--assume-no-css` chỉ để kiểm chứng ngược (cho thấy chuẩn hoá mù CSS làm hỏng bố cục); không dùng cho sản phẩm.
        let facts = if assume_no_css && refs.is_empty() { CssFacts::assume_no_css() } else { CssFacts::from_sources(&refs) };
        if let Some(why) = facts.blocks_condensing() {
            eprintln!("⚠ chuẩn hoá khoảng trắng bị TẮT: {why}");
        }
        Whitespace::Html(facts)
    } else {
        Whitespace::Php
    };
    if html_out {
        match saola_compiler::view::view_html(&parts, ws, branch) {
            Ok(h) => println!("{h}"),
            Err(e) => {
                println!("UNSUPPORTED: {e}");
                std::process::exit(3);
            }
        }
        return;
    }
    let result = if legacy { compile_render_legacy(&parts, "static/saola/web/assets/", ws) } else { compile_render_with(&parts, "static/saola/web/assets/", ws) };
    match result {
        Ok(body) => println!("{body}"),
        Err(e) => {
            println!("UNSUPPORTED: {e}");
            std::process::exit(3);
        }
    }
}

/// `css-facts <css…>`: tóm tắt những gì bộ quét CSS biết, và có cho phép chuẩn hoá khoảng trắng không.
fn css_facts(files: &[String]) {
    use saola_compiler::view::CssFacts;
    let css: Vec<String> = files.iter().filter_map(|f| std::fs::read_to_string(f).ok()).collect();
    let refs: Vec<&str> = css.iter().map(String::as_str).collect();
    let f = CssFacts::from_sources(&refs);
    let mut tags: Vec<_> = f.inline_tags.iter().cloned().collect();
    tags.sort();
    let mut ptags: Vec<_> = f.pre_tags.iter().cloned().collect();
    ptags.sort();
    println!(
        "{} tệp, {} quy tắc; lớp inline={} thẻ inline={:?}; lớp pre={} thẻ pre={:?}; chưa phân tích được: inline={} pre={}; toàn cục pre={}",
        css.len(), f.rules, f.inline_classes.len(), tags, f.pre_classes.len(), ptags, f.unresolved_inline, f.unresolved_pre, f.global_pre
    );
    for ex in &f.unresolved_examples {
        println!("   không phân tích được: {ex}");
    }
    match f.blocks_condensing() {
        Some(why) => println!("=> chuẩn hoá khoảng trắng BỊ TẮT: {why}"),
        None => println!("=> chuẩn hoá khoảng trắng ĐƯỢC PHÉP (các phần tử bị ảnh hưởng sẽ được giữ nguyên khoảng trắng)"),
    }
}

/// `handler-diff <oracle.tsv>` (tools/oracle_handler.php): so thân render() của view nhỏ chứa MỘT handler thật giữa PHP và Rust.
/// Phân loại: khớp / Rust từ chối (nêu lý do) / khác PHP (in ví dụ).
fn handler_diff(file: &str) {
    use saola_compiler::source::SourceSplitter;
    use saola_compiler::view::{compile_render, compile_render_legacy, Whitespace};
    use std::collections::BTreeMap;
    let (mut total, mut same, mut same_fmt, mut php_err, mut policy, mut lazy_access, mut policy_keys) = (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
    let mut rejected: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut differ: Vec<(String, String, String)> = Vec::new();
    for line in std::fs::read_to_string(file).expect("đọc oracle").lines() {
        let f: Vec<&str> = line.splitn(4, '\t').collect();
        if f.len() < 4 {
            continue;
        }
        let handler: String = serde_json::from_str(f[1]).unwrap();
        let src: String = serde_json::from_str(f[2]).unwrap();
        let php: String = serde_json::from_str(f[3]).unwrap();
        total += 1;
        if php == "<<ERROR>>" {
            php_err += 1;
            continue;
        }
        let parts = SourceSplitter::default().split(&src).expect("tách được");
        // đo độ khớp với PHP ở chế độ tương thích (tham số truy cập tính lúc gắn); chế độ mặc định (tính lúc bấm) được đo riêng ở `lazy_access`
        if let (Ok(d), Ok(l)) = (compile_render(&parts, "static/saola/web/assets/"), compile_render_legacy(&parts, "static/saola/web/assets/", Whitespace::Php)) {
            if d != l {
                lazy_access += 1;
            }
        }
        match compile_render_legacy(&parts, "static/saola/web/assets/", Whitespace::Php) {
            Ok(body) if body == php => same += 1,
            Ok(body) if norm_js(&body) == norm_js(&php) => same_fmt += 1,
            // chính sách đã chốt: PHP đổi object rỗng `{}` thành mảng `[]`, Rust giữ `{}`
            Ok(body) if body.contains("{}") && norm_js(&body.replace("{}", "[]")) == norm_js(&php) => policy += 1,
            // chính sách: PHP quét stateKeys bằng regex nên đếm cả chữ trong chuỗi/tên thuộc tính; Rust chỉ liệt kê biến thật (tập con)
            Ok(body) if keys_subset(&body, &php) => policy_keys += 1,
            // chính sách: `.includes`/`.length`/`.join`/`{}` giữ nguyên thay vì App.Helper.in_array/count/implode và `[]`; có thể đi kèm khoá PHP rộng hơn
            Ok(body) if composed_policy(&body, &php) => policy += 1,
            // lệch vì PHP phát SAI (chế độ nghiêm từ chối đúng dạng đó): Rust đúng hơn, không tính là chưa giải thích
            Ok(_) if {
                // SAFETY: chương trình một luồng; chỉ bật cờ trong lúc biên dịch lại
                unsafe { std::env::set_var("SAOC_STRICT_PHP", "1") };
                let strict_rejects = compile_render_legacy(&parts, "static/saola/web/assets/", Whitespace::Php).is_err();
                unsafe { std::env::remove_var("SAOC_STRICT_PHP") };
                strict_rejects
            } => policy += 1,
            Ok(body) => {
                if let Ok(dir) = std::env::var("HANDLER_DUMP") {
                    let n = differ.len();
                    let _ = std::fs::write(format!("{dir}/hd_{n}.php.js"), &php);
                    let _ = std::fs::write(format!("{dir}/hd_{n}.rs.js"), &body);
                }
                differ.push((handler, php, body))
            }
            Err(e) => {
                let why = e.to_string();
                let key: String = why.chars().take(90).collect();
                let ent = rejected.entry(key).or_insert((0, handler.clone()));
                ent.0 += 1;
            }
        }
    }
    let rej: usize = rejected.values().map(|v| v.0).sum();
    println!("handler thật (khác nhau theo tệp): {total}; PHP lỗi: {php_err}; KHỚP từng byte: {same}; KHỚP khi bỏ khác biệt hình thức (khoảng cách/kiểu nháy): {same_fmt}; Rust từ chối: {rej}; KHÁC DO CHÍNH SÁCH ({{}} và .includes giữ nguyên): {policy}; stateKeys PHP rộng hơn (đếm cả chuỗi): {policy_keys}; CHƯA GIẢI THÍCH: {}; (mặc định tính lúc bấm khác chế độ PHP ở {lazy_access} handler)", differ.len());
    let mut r: Vec<_> = rejected.into_iter().collect();
    r.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    println!("--- lý do từ chối");
    for (why, (n, ex)) in r.iter().take(12) {
        println!("{n:5}x {why}\n        ví dụ: {}", &ex[..ex.len().min(90)]);
    }
    // gom các khác biệt theo "chữ ký" (định danh → w, chuỗi → s, số → n) để thấy nhóm nào lớn
    let mut sig: BTreeMap<String, (usize, String, String, String)> = BTreeMap::new();
    for (h, php, rust) in &differ {
        let pl: Vec<&str> = php.lines().collect();
        let rl: Vec<&str> = rust.lines().collect();
        let (a, b) = pl.iter().zip(rl.iter()).find(|(a, b)| norm_js(a) != norm_js(b)).map(|(a, b)| (a.trim().to_string(), b.trim().to_string())).unwrap_or((String::new(), String::new()));
        let abs = |x: &str| {
            let n = norm_js(x);
            let mut o = String::new();
            let mut it = n.chars().peekable();
            while let Some(c) = it.next() {
                if c == '"' {
                    for d in it.by_ref() {
                        if d == '"' { break; }
                    }
                    o.push('s');
                } else if c.is_alphabetic() || c == '_' || c == '$' {
                    while it.peek().is_some_and(|d| d.is_alphanumeric() || *d == '_' || *d == '$') { it.next(); }
                    o.push('w');
                } else if c.is_ascii_digit() {
                    while it.peek().is_some_and(|d| d.is_ascii_digit()) { it.next(); }
                    o.push('n');
                } else {
                    o.push(c);
                }
            }
            o
        };
        let key = format!("PHP {}  ≠  RUST {}", abs(&a), abs(&b));
        let ent = sig.entry(key).or_insert((0, h.clone(), a, b));
        ent.0 += 1;
    }
    let mut sv: Vec<_> = sig.into_iter().collect();
    sv.sort_by(|a, b| b.1 .0.cmp(&a.1 .0));
    println!("--- nhóm khác biệt theo chữ ký ({} nhóm)", sv.len());
    for (k, (n, h, a, b)) in sv.iter().take(14) {
        println!("{n:5}x {}\n        ví dụ `{}`\n          PHP : {}\n          Rust: {}", &k[..k.len().min(150)], &h[..h.len().min(70)], &a[..a.len().min(2000)], &b[..b.len().min(2000)]);
    }
    println!("--- khác PHP ({} mẫu đầu)", differ.len().min(0));
    for (h, php, rust) in differ.iter().take(0) {
        let pl: Vec<&str> = php.lines().collect();
        let rl: Vec<&str> = rust.lines().collect();
        let (a, b) = pl.iter().zip(rl.iter()).find(|(a, b)| a != b).map(|(a, b)| (a.trim(), b.trim())).unwrap_or(("(số dòng khác)", "(số dòng khác)"));
        println!("  {h}\n     PHP : {}\n     Rust: {}", &a[..a.len().min(150)], &b[..b.len().min(150)]);
    }
}

/// `@sự_kiện.modifier` trần (không handler): PHP tạo thuộc tính tĩnh vô dụng `"tên.modifier": { type: 'static', value: true }`; Rust tạo sự kiện `tên: []` kèm
/// `eventModifiers`. Cả hai cùng bị bỏ khỏi cấu hình phần tử trước khi so để phần còn lại vẫn được đối chiếu đầy đủ (xem fixtures/view-file-correct/).
fn normalize_bare_modifiers(rust: &str, php: &str) -> (String, String) {
    let attr = regex::Regex::new(r#""\w+\.(?:prevent|stop|self|once)[\w.]*": \{ type: 'static', value: true \}"#).unwrap();
    let event = regex::Regex::new(r"(?:events: \{ |, )(\w+): \[\](?:,| \})").unwrap();
    let tidy = |t: String| -> String {
        let t = t.replace("{  }", "{ }");
        let t = regex::Regex::new(r", (?:attrs|events|eventModifiers): \{ \}").unwrap().replace_all(&t, "").into_owned();
        let t = regex::Regex::new(r"(?:attrs|events|eventModifiers): \{ \}, ").unwrap().replace_all(&t, "").into_owned();
        let t = regex::Regex::new(r"\{ (?:attrs|events|eventModifiers): \{ \} \}").unwrap().replace_all(&t, "{}").into_owned();
        t
    };
    let php_out: Vec<String> = php
        .split('\n')
        .map(|l| {
            if !attr.is_match(l) {
                return l.to_string();
            }
            let l = regex::Regex::new(&format!(r#"(?:, )?{}(?:, )?"#, attr.as_str())).unwrap().replace_all(l, |c: &regex::Captures| if c[0].starts_with(", ") && c[0].ends_with(", ") { ", ".to_string() } else { String::new() }).into_owned();
            tidy(l)
        })
        .collect();
    let rust_out: Vec<String> = rust
        .split('\n')
        .map(|l| {
            let Some(mods) = l.find("eventModifiers: {") else { return l.to_string() };
            let names: Vec<String> = event.captures_iter(&l[..mods]).map(|c| c[1].to_string()).filter(|n| l[mods..].contains(&format!("{n}: [\""))).collect();
            if names.is_empty() {
                return l.to_string();
            }
            let mut l = l.to_string();
            for n in &names {
                l = regex::Regex::new(&format!(r"(?:, )?\b{n}: \[\](?:, )?")).unwrap().replace(&l, |c: &regex::Captures| if c[0].starts_with(", ") && c[0].ends_with(", ") { ", ".to_string() } else { String::new() }).into_owned();
                l = regex::Regex::new(&format!(r#"(?:, )?\b{n}: \["[a-z", ]*"\](?:, )?"#)).unwrap().replace(&l, |c: &regex::Captures| if c[0].starts_with(", ") && c[0].ends_with(", ") { ", ".to_string() } else { String::new() }).into_owned();
            }
            tidy(l)
        })
        .collect();
    // PHP gọi hàm của view qua `this.view.tên(…)` ở một số handler; hàm nằm sẵn trong phạm vi constructor nên Rust gọi `tên(…)` — cùng nghĩa
    (rust_out.join("\n").replace("this.view.", ""), php_out.join("\n").replace("this.view.", ""))
}

/// `{}` → `[]` NGOÀI chuỗi nháy: PHP chỉ đổi `{}` của biểu thức, còn chuỗi `'{}'` (vd `x || '{}'`) giữ nguyên.
fn empty_obj_to_array(l: &str) -> String {
    let (mut out, mut quote) = (String::with_capacity(l.len()), None::<char>);
    let c: Vec<char> = l.chars().collect();
    let mut i = 0;
    while i < c.len() {
        match quote {
            Some(q) => {
                out.push(c[i]);
                if c[i] == '\\' && i + 1 < c.len() {
                    i += 1;
                    out.push(c[i]);
                } else if c[i] == q {
                    quote = None;
                }
            }
            None if matches!(c[i], '\'' | '"' | '`') => {
                quote = Some(c[i]);
                out.push(c[i]);
            }
            None if c[i] == '{' && c.get(i + 1) == Some(&'}') => {
                out.push_str("[]");
                i += 1;
            }
            None => out.push(c[i]),
        }
        i += 1;
    }
    out
}

/// PHP xuất vào `setUserDefinedConfig` cả hàm mà template chỉ gọi lồng trong đối số (hoặc trùng tên thuộc tính HTML như `value`); Rust chỉ xuất hàm
/// thật sự được tham chiếu. Hàm vẫn nằm trong phạm vi của constructor nên lệch này vô hại: bỏ các tên PHP thừa (có `function tên` trong đầu ra Rust) trước khi so.
fn drop_extra_exports(rust: &str, php: &str) -> String {
    const OPEN: &str = "this.__ctrl__.setUserDefinedConfig({";
    let block = |t: &str| -> Option<(usize, usize)> {
        let a = t.find(OPEN)? + OPEN.len();
        Some((a, a + t[a..].find("\n        });")?))
    };
    let (Some((ra, rb)), Some((pa, pb))) = (block(rust), block(php)) else { return php.to_string() };
    let names = |t: &str| -> Vec<String> { t.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect() };
    let rust_names = names(&rust[ra..rb]);
    let kept: Vec<String> = names(&php[pa..pb]).into_iter().filter(|n| rust_names.contains(n) || !rust.contains(&format!("function {n}("))).collect();
    if kept.len() == names(&php[pa..pb]).len() {
        return php.to_string();
    }
    let body = if kept.is_empty() { String::new() } else { format!("\n            {}", kept.join(",\n            ")) };
    format!("{}{}{}", &php[..pa], body, &php[pb..])
}

/// So hai văn bản: nếu là TỆP JS đầy đủ (có dòng `render: function () {` ở cả hai) thì phần khung và khai báo (trước dòng đó) được so TỪNG DÒNG
/// (hai tệp luôn thẳng hàng 1:1 ở đó; so cả khối làm lệch trạng thái nháy của bộ chuẩn hoá khi gặp tệp lớn), phần từ `render:` trở đi so như văn bản
/// thường. Văn bản không có dòng đó (chỉ thân `render()`) so nguyên khối.
fn file_policy(rust: &str, php: &str) -> bool {
    const MARK: &str = "render: function () {";
    let (rl, pl): (Vec<&str>, Vec<&str>) = (rust.split('\n').collect(), php.split('\n').collect());
    let (Some(ri), Some(pi)) = (rl.iter().position(|l| l.contains(MARK)), pl.iter().position(|l| l.contains(MARK))) else {
        return composed_policy(rust, php);
    };
    if ri != pi {
        return false;
    }
    let head_ok = rl[..ri].iter().zip(&pl[..pi]).all(|(a, b)| a == b || composed_policy(a, b));
    if std::env::var("DEBUG_POLICY").is_ok() {
        eprintln!("head_ok={head_ok}");
    }
    head_ok && composed_policy(&rl[ri..].join("\n"), &pl[pi..].join("\n"))
}

/// So Rust với PHP sau khi áp MỌI chính sách đã chốt cùng lúc (rewrite helper, `{}`, khoá phản ứng rộng hơn, `output` thừa do khoá sai).
fn composed_policy(rust: &str, php: &str) -> bool {
    let (rust, php) = normalize_bare_modifiers(rust, php);
    let (rust, php) = (rust.as_str(), php.as_str());
    // PHP cấp id cho `output` giả (xem `spurious_output_to_text`) nên các id `o<N>` sau đó trong cùng phần tử lệch; đánh số lại cả hai phía
    // theo thứ tự xuất hiện (không đổi gì khi không có `output` giả vì số đã liên tục)
    let php = renumber_outputs(&spurious_foreach_to_spread(&spurious_output_to_text(&in_array_to_includes(php))));
    let rust = renumber_outputs(rust);
    let rust = rust.as_str();
    // PHP đếm tên state nằm trong chuỗi (`trans('y360.profile.x')` → khoá `profile`) nên đánh dấu section `reactive` oan; so tiêu đề section
    // không kể `type`/`stateKeys` (fixture `view-extends/` vẫn khoá chúng từng byte khi không dính lỗi đó)
    let php = section_headers_loose(&php);
    let rust = section_headers_loose(rust);
    let (php, rust) = (php.as_str(), rust.as_str());
    // PHP đổi `{}` rỗng thành `[]` trong biểu thức, nhưng giữ `{}` của tham số config phần tử (`parentElement, {}`)
    // các phép viết lại được áp ở CẢ HAI phía: ở chế độ tương thích Rust có thể đã phát `App.Helper.count(…)` giống PHP
    let rust = &in_array_to_includes(rust);
    // `{}` của cấu hình phần tử (`this.html(id, "x", parentElement, {}`) được bảo vệ trước; mảng khoá rỗng `parentElement, [], (parentReactive` vốn đã là `[]`
    // PHP chỉ đổi `{}` → `[]` trong BIỂU THỨC của thân `render()`, không đụng hằng của khung (`"script":{}`) hay giá trị mặc định `let {a = {}} = __data__`
    let rust_arr = {
        // đầu vào chỉ là thân `render()` (cổng view-render) thì toàn bộ là biểu thức
        let mut in_render = !rust.contains("render: function () {");
        rust.split('\n')
            .map(|l| {
                in_render |= l.contains("render: function () {");
                // thân `render()` kết thúc ở dòng `            }` ngay trước `        });` của `setup`; phần sau (hàm factory…) là khung.
                // Cũng là biểu thức: giá trị đầu của state, `computed`, và các lệnh `update$x(…)`
                let t = l.trim_start();
                let expr_line = t.starts_with("let ") && t.contains(" = ") && !t.contains("= __data__") || t.starts_with("update$") || t.contains(".computed(") || t.starts_with("if (data.hasOwnProperty");
                let replace = in_render || expr_line;
                if in_render && l == "        });" {
                    in_render = false;
                }
                // `let x = {};` (giá trị đầu đúng bằng `{}`) PHP giữ nguyên; `{}` lồng trong biểu thức mới bị đổi thành `[]`
                let pure_empty = t.starts_with("let ") && t.ends_with(" = {};");
                if replace && !pure_empty && l != "        });" {
                    empty_obj_to_array(&l.replace("parentElement, {}", "\u{1}CFG\u{1}").replace("=> ({})", "\u{1}INC\u{1}").replace("this.superViewPath, {})", "\u{1}SUP\u{1}")).replace("\u{1}CFG\u{1}", "parentElement, {}").replace("\u{1}INC\u{1}", "=> ({})").replace("\u{1}SUP\u{1}", "this.superViewPath, {})")
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let same = |a: &str, b: &str| norm_js(a) == norm_js(b) || keys_subset(a, b);
    // DEBUG_DUMP=<thư mục>: ghi hai văn bản đã chuẩn hoá (Rust sau chính sách, PHP) để `diff` tìm chỗ lệch đầu tiên
    if let Ok(dir) = std::env::var("DEBUG_DUMP") {
        std::fs::write(format!("{dir}/pol_rust.txt"), norm_js(&rust_arr).replace(';', ";\n")).ok();
        std::fs::write(format!("{dir}/pol_php.txt"), norm_js(&php).replace(';', ";\n")).ok();
    }
    same(rust, &php) || same(&rust_arr, &php)
}

/// `this.section('x', { type: 'reactive', contentType: 'text', stateKeys: ["a"] }, …` → `this.section('x', { contentType: 'text' }, …`.
fn section_headers_loose(s: &str) -> String {
    let re = regex::Regex::new(r"(this\.section\('[^']*', )\{ type: '(?:static|reactive)', (contentType: '[a-z]+'), stateKeys: \[[^\]]*\] \}").unwrap();
    re.replace_all(s, "$1{ $2 }").into_owned()
}

/// Đánh số lại hậu tố `o<N>` của id `this.output(…)` theo thứ tự xuất hiện, riêng cho từng tiền tố phần tử.
fn renumber_outputs(s: &str) -> String {
    let re = regex::Regex::new(r"this\.output\(`([^`]*?)o([0-9]+)((?:-\$\{[^`]*?\})*)`").unwrap();
    let mut next: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    re.replace_all(s, |c: &regex::Captures| {
        let n = next.entry(c[1].to_string()).or_insert(0);
        *n += 1;
        format!("this.output(`{}o{}{}`", &c[1], n, &c[3])
    })
    .into_owned()
}

/// Như trên, cho `@foreach`: khoá sai (`g['sets']` trùng tên state `sets`) làm PHP bọc vòng lặp trong `reactive`; Rust phát dạng spread `...this.__foreach(`.
fn spurious_foreach_to_spread(s: &str) -> String {
    let head = regex::Regex::new(r#"^(\s*)this\.reactive\(`[^`]*`, "foreach", parentReactive, parentElement, \[([^\]]*)\], \(parentReactive(?:: any)?, parentElement(?:: any)?\) => \{$"#).unwrap();
    let ret = regex::Regex::new(r"^\s*return this\.__foreach\((.*)$").unwrap();
    let src_end = regex::Regex::new(r"^(.*?), \(\w+(?:: any)?, __loopKey").unwrap();
    let strs = regex::Regex::new(r#"'(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*""#).unwrap();
    let lines: Vec<&str> = s.split('\n').collect();
    let mut out: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if let (Some(h), Some(r)) = (head.captures(lines[i]), lines.get(i + 1).and_then(|l| ret.captures(l))) {
            let source = src_end.captures(&r[1]).map(|c| c[1].to_string()).unwrap_or_default();
            let bare = strs.replace_all(&source, "''");
            let real = h[2].split(',').map(|k| k.trim().trim_matches('"')).filter(|k| !k.is_empty()).any(|k| regex::Regex::new(&format!(r"\b{}\b", regex::escape(k))).unwrap().is_match(&bare));
            let close = format!("{}}})", &h[1]);
            if !real {
                if let Some(j) = (i + 2..lines.len()).find(|&j| lines[j] == close || lines[j] == format!("{close},")) {
                    out.push(format!("{}...this.__foreach({}", &h[1], &r[1]));
                    out.extend(lines[i + 2..j].iter().map(|l| l.to_string()));
                    if lines[j].ends_with(',') {
                        if let Some(last) = out.last_mut() {
                            last.push(',');
                        }
                    }
                    i = j + 1;
                    continue;
                }
            }
        }
        out.push(lines[i].to_string());
        i += 1;
    }
    out.join("\n")
}

/// PHP đếm tên state nằm trong chuỗi/tên thuộc tính làm khoá, khiến `{{ text('…loading') }}` thành `output` (có id) dù không đọc state nào.
/// Rust phát `this.text(…)`. Chỉ đổi khi không khoá nào là định danh thật trong biểu thức (bỏ chuỗi trước khi tìm).
fn spurious_output_to_text(s: &str) -> String {
    let re = regex::Regex::new(r#"this\.output\(`[^`$]*`, parentElement, true, \[((?:"[^"]*"(?:, ?"[^"]*")*)?)\], \(parentElement(?:: any)?\) => ((?:[^()]|\((?:[^()]|\([^()]*\))*\))*)\)"#).unwrap();
    let strs = regex::Regex::new(r#"'(?:[^'\\]|\\.)*'|"(?:[^"\\]|\\.)*""#).unwrap();
    re.replace_all(s, |c: &regex::Captures| {
        let expr = &c[2];
        let bare = strs.replace_all(expr, "''");
        let real = c[1].split(',').map(|k| k.trim().trim_matches('"')).filter(|k| !k.is_empty()).any(|k| regex::Regex::new(&format!(r"\b{}\b", regex::escape(k))).unwrap().is_match(&bare));
        if real { c[0].to_string() } else { format!("this.text(String({expr} ?? ''))") }
    })
    .into_owned()
}

/// PHP ánh xạ `a.startsWith(b)` / `a.endsWith(b)` thành `App.Helper.str_starts_with(a, b)` / `str_ends_with`; Rust giữ phương thức JS gốc.
fn str_prefix_helpers(s: &str) -> String {
    let re = regex::Regex::new(r#"App\.Helper\.str_(starts|ends)_with\(((?:[^()]|\((?:[^()]|\([^()]*\))*\))*?), ('[^']*'|"[^"]*")\)"#).unwrap();
    re.replace_all(s, |c: &regex::Captures| format!("{}.{}With({})", &c[2], &c[1], &c[3])).into_owned()
}

fn in_array_to_includes(s: &str) -> String {
    let s = str_prefix_helpers(s);
    // `.slice(a, b)` → `App.Helper.array_slice(x, a, b)` ở PHP
    let sl = regex::Regex::new(r"App\.Helper\.array_slice\(((?:[^,()]|\([^()]*\))+), ([^()]*)\)").unwrap();
    let s = sl.replace_all(&s, "$1.slice($2)").into_owned();
    let s = s.as_str();
    let re = regex::Regex::new(r"App\.Helper\.in_array\(((?:[^,()]|\([^()]*\))+), ((?:[^()]|\((?:[^()]|\([^()]*\))*\))+)\)").unwrap();
    let s = re.replace_all(s, "$2.includes($1)").into_owned();
    // `.length` giữ nguyên thay vì App.Helper.count(…)
    let cnt = regex::Regex::new(r"App\.Helper\.count\(((?:[^()]|\((?:[^()]|\([^()]*\))*\))*)\)").unwrap();
    let s = cnt.replace_all(&s, "$1.length").into_owned();
    // `.join` giữ nguyên thay vì App.Helper.implode(sep, mảng)
    let trm = regex::Regex::new(r"App\.Helper\.trim\(([A-Za-z_$][\w$]*(?:\.[\w$]+|\['[^']*'\])*)\)").unwrap();
    let s = trm.replace_all(&s, "$1.trim()").into_owned();
    let imp = regex::Regex::new(r#"App\.Helper\.implode\(('[^']*'|"[^"]*"), ((?:[^()]|\((?:[^()]|\([^()]*\))*\))*)\)"#).unwrap();
    imp.replace_all(&s, "$2.join($1)").into_owned()
}

/// Hai đầu ra giống hệt nhau ngoài các mảng khoá `["a", "b"]` (stateKeys), và mảng của Rust luôn là tập con của PHP.
fn keys_subset(rust: &str, php: &str) -> bool {
    // chỉ mảng ở vị trí khoá phản ứng (sau `stateKeys: ` hoặc tham số liền trước của callback), không đụng mảng dữ liệu
    let re = regex::Regex::new(r#"(?:stateKeys: |parentElement, |true, |false, )(\[(?:"[^"]*"(?:, ?"[^"]*")*)?\])"#).unwrap();
    let skel = |s: &str| re.replace_all(s, |c: &regex::Captures| c[0].replace(&c[1], "[]")).into_owned();
    if norm_js(&skel(rust)) != norm_js(&skel(php)) {
        if std::env::var("DEBUG_POLICY").is_ok() {
            let (a, b) = (norm_js(&skel(rust)), norm_js(&skel(php)));
            let at = a.chars().zip(b.chars()).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
            eprintln!("keys_subset lệch tại {at} (dài {} vs {}):\n R: {}\n P: {}", a.len(), b.len(), &a[at.saturating_sub(80)..(at + 100).min(a.len())], &b[at.saturating_sub(80)..(at + 100).min(b.len())]);
        }
        return false;
    }
    let (a, b): (Vec<_>, Vec<_>) = (re.captures_iter(rust).map(|c| c.get(1).unwrap().as_str()).collect(), re.captures_iter(php).map(|c| c.get(1).unwrap().as_str()).collect());
    a.len() == b.len() && a.iter().zip(&b).all(|(r, p)| {
        let items = |x: &str| x.trim_matches(|c| c == '[' || c == ']').split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect::<Vec<_>>();
        let pk = items(p);
        items(r).iter().all(|k| pk.contains(k))
    })
}

/// Chuẩn hoá hình thức của JS để so ngữ nghĩa cấu trúc: bỏ khoảng trắng ngoài chuỗi, thống nhất nháy chuỗi (nội dung giữ nguyên).
/// Dùng khi so với PHP vì PHP giữ nguyên cách viết của tác giả (khoảng cách, kiểu nháy) còn IR in dạng chuẩn.
fn norm_js(s: &str) -> String {
    let mut out = String::new();
    let b: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == '\'' || c == '"' {
            let q = c;
            let mut lit = String::new();
            i += 1;
            while i < b.len() && b[i] != q {
                if b[i] == '\\' && i + 1 < b.len() {
                    // bỏ thoát thừa của nháy kia: \' trong "…" hay \" trong '…'
                    if (b[i + 1] == '\'' || b[i + 1] == '"') && b[i + 1] != q {
                        lit.push(b[i + 1]);
                    } else {
                        lit.push(b[i]);
                        lit.push(b[i + 1]);
                    }
                    i += 2;
                    continue;
                }
                lit.push(b[i]);
                i += 1;
            }
            i += 1;
            out.push('"');
            out.push_str(&lit.replace('"', "\\\""));
            out.push('"');
        } else if c == '`' {
            let mut lit = String::from("`");
            i += 1;
            // chữ của template giữ nguyên; phần trong `${…}` là biểu thức nên bỏ khoảng trắng thừa như ngoài chuỗi
            let mut depth = 0usize;
            let mut quote: Option<char> = None;
            while i < b.len() && !(b[i] == '`' && depth == 0) {
                let ch = b[i];
                if depth == 0 {
                    if ch == '$' && b.get(i + 1) == Some(&'{') {
                        depth = 1;
                        lit.push_str("${");
                        i += 2;
                        continue;
                    }
                    lit.push(ch);
                } else if let Some(q) = quote {
                    lit.push(ch);
                    if ch == q { quote = None; }
                } else if ch == '\'' || ch == '"' {
                    quote = Some(ch);
                    lit.push(ch);
                } else if ch == '{' {
                    depth += 1;
                    lit.push(ch);
                } else if ch == '}' {
                    depth -= 1;
                    lit.push(ch);
                } else if !ch.is_whitespace() {
                    lit.push(ch);
                }
                i += 1;
            }
            lit.push('`');
            i += 1;
            out.push_str(&lit);
        } else if c.is_whitespace() {
            i += 1;
        } else {
            out.push(c);
            i += 1;
        }
    }
    // khoá object: PHP viết `{"k": v}`, IR in `{k: v}` — thống nhất về dạng không nháy khi khoá là định danh
    let b: Vec<char> = out.chars().collect();
    let mut res = String::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == '"' && matches!(res.chars().last(), Some('{') | Some(',')) {
            if let Some(end) = b[i + 1..].iter().position(|&c| c == '"') {
                let key: String = b[i + 1..i + 1 + end].iter().collect();
                let after = b.get(i + 1 + end + 1);
                if after == Some(&':') && !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$') {
                    res.push_str(&key);
                    i += end + 2;
                    continue;
                }
            }
        }
        res.push(b[i]);
        i += 1;
    }
    res
}

/// Ba mảnh sinh từ `<script setup>` (bỏ dòng chỉ có khoảng trắng): cùng khuôn với `tools/php_script_frags.php`.
fn view_script(file: &str) {
    use saola_compiler::source::SourceSplitter;
    use saola_compiler::view::{compile_view, Whitespace};
    let text = std::fs::read_to_string(file).expect("đọc được tệp");
    let parts = SourceSplitter::default().split(&text).expect("tách được");
    match compile_view(&parts, "static/saola/web/assets/", Whitespace::Php, true) {
        Ok(o) => {
            let keep = |s: &str| s.split('\n').filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join("\n");
            println!("---IMPORTS---\n{}\n---BODY---\n{}\n---USER---\n{}", keep(&o.script.imports), keep(&o.script.body), keep(&o.script.user_defined));
        }
        Err(e) => {
            println!("UNSUPPORTED: {e}");
            std::process::exit(3);
        }
    }
}

/// Cấu hình (`__VIEW_CONFIG__`, `superView`) và `prerender()`; cùng khuôn với `tools/php_view_meta.php` (bỏ thụt lề và dòng trống).
fn view_meta(file: &str) {
    use saola_compiler::source::SourceSplitter;
    use saola_compiler::view::{compile_view, Whitespace};
    let text = std::fs::read_to_string(file).expect("đọc được tệp");
    let parts = SourceSplitter::default().split(&text).expect("tách được");
    match compile_view(&parts, "static/saola/web/assets/", Whitespace::Php, true) {
        Ok(o) => {
            println!("---CONFIG---");
            for l in o.meta.config_lines() {
                println!("{l}");
            }
            println!("superView: {}\n---PRERENDER---", o.meta.super_view);
            for l in o.meta.prerender.split('\n').map(str::trim).filter(|l| !l.is_empty()) {
                println!("{l}");
            }
        }
        Err(e) => {
            println!("UNSUPPORTED: {e}");
            std::process::exit(3);
        }
    }
}

/// Tệp JS đầy đủ của view (cùng tuỳ chọn với `tools/php_file_js.php`: đường dẫn `parity.view`, hàm `View`/`ViewFactory`).
fn view_file(file: &str, format: saola_compiler::view::ViewFormat, view_path: &str) {
    use saola_compiler::source::SourceSplitter;
    use saola_compiler::view::{compile_file, FileNames, Whitespace};
    saola_compiler::view::uilib::mark_source(Some(std::path::Path::new(file)), Some(view_path));
    let text = std::fs::read_to_string(file).expect("đọc được tệp");
    // build cả dự án: lỗi cú pháp in đủ, cảnh báo portable chỉ một dòng mỗi tệp (chi tiết qua `rust-saoc lint`)
    let findings = saola_compiler::view::script_lint::lint(file, &text);
    if let Some(broken) = findings.iter().find(|f| f.syntax) {
        eprintln!("{}", saola_compiler::view::script_lint::format(file, broken, false));
        std::process::exit(3);
    }
    if let Some(first) = findings.first() {
        eprintln!("{} (+{} cảnh báo; xem hết: rust-saoc lint {file})", saola_compiler::view::script_lint::format(file, first, false), findings.len() - 1);
    }
    let parts = SourceSplitter::default().split(&text).expect("tách được");
    let names = FileNames { view_path, component: "View", factory: "ViewFactory", format };
    match compile_file(&parts, "static/saola/web/assets/", Whitespace::Php, true, &names) {
        Ok(js) => print!("{js}"),
        Err(e) => {
            println!("UNSUPPORTED: {e}");
            eprintln!("{file}: lỗi: {e}");
            std::process::exit(3);
        }
    }
}

/// In phát hiện của `script_lint` và lỗi thuộc tính component ra stderr; `true` nếu có phát hiện làm hỏng build.
/// Tệp có phần riêng theo nền tảng thì mỗi bản được kiểm như một tệp.
fn script_lint_report(file: &str, text: &str, strict: bool) -> bool {
    use saola_compiler::source::platform::{variants, Platform};
    use saola_compiler::view::script_lint;
    let view = file.ends_with(".sao");
    let versions = match if view { variants(text) } else { Ok(vec![(Platform::ALL.to_vec(), text.into())]) } {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{file}:{}:1: lỗi: {}", e.source_line.unwrap_or(1), e.message);
            return true;
        }
    };
    let (mut failed, mut seen) = (false, std::collections::HashSet::new());
    let mut say = |line: String| {
        if seen.insert(line.clone()) {
            eprintln!("{line}");
        }
    };
    for (platforms, text) in &versions {
        for finding in script_lint::lint(file, text) {
            // script chỉ dành cho web được dùng API của trình duyệt
            if !finding.syntax && platforms == &[Platform::Web] {
                continue;
            }
            say(script_lint::format(file, &finding, strict));
            failed |= finding.syntax || strict;
        }
        if view {
            for (at, message) in saola_compiler::view::component_lint(text) {
                let (line, column) = script_lint::position(text, at);
                say(format!("{file}:{line}:{column}: lỗi: {message}"));
                failed = true;
            }
        }
    }
    failed
}

/// `lint [--strict-portable] <tệp.sao|tệp.ts|thư mục>…`: cú pháp, API chỉ có trên web và thuộc tính của component thư viện, kèm `tệp:dòng:cột`.
fn lint_cmd(args: &[String]) {
    fn walk(path: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        if path.is_dir() {
            let mut entries: Vec<_> = std::fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path()).collect();
            entries.sort();
            for e in entries {
                if e.file_name().is_some_and(|n| n != "node_modules") {
                    walk(&e, out);
                }
            }
        } else if path.extension().is_some_and(|x| x == "sao" || x == "ts") {
            out.push(path.to_path_buf());
        }
    }
    let strict = args.iter().any(|a| a == "--strict-portable");
    let mut files = Vec::new();
    for a in args.iter().filter(|a| !a.starts_with("--")) {
        if !std::path::Path::new(a).exists() {
            fail(2, &format!("không có {a}"));
        }
        walk(std::path::Path::new(a), &mut files);
    }
    // `saola check` chạy ở gốc dự án: thư viện component lấy theo danh sách mà lần biên dịch gần nhất ghi
    let registry = std::path::Path::new("storage/saola/ui-libraries.json");
    let from_env = std::env::var_os("SAOLA_UI_LIBS").is_some_and(|v| !v.is_empty());
    let listed = from_env || registry.is_file();
    let loaded = if from_env || !listed { Ok(()) } else { saola_compiler::view::uilib::register_file(registry) };
    if let Err(e) = loaded {
        eprintln!("cảnh báo: chưa kiểm thuộc tính component, {e}; chạy `saola compile` để ghi lại danh sách");
    }
    let (mut failed, mut unlisted) = (0usize, false);
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap_or_else(|e| fail(1, &format!("đọc {}: {e}", f.display())));
        unlisted |= !listed && f.extension().is_some_and(|x| x == "sao") && text.lines().any(|l| l.trim_start().starts_with("@use") && l.contains("::"));
        failed += usize::from(script_lint_report(&f.display().to_string(), &text, strict));
    }
    if unlisted {
        eprintln!("cảnh báo: chưa kiểm thuộc tính component thư viện vì chưa có {}; chạy `saola compile` một lần rồi kiểm lại", registry.display());
    }
    eprintln!("lint: {} tệp, {failed} tệp lỗi", files.len());
    if failed > 0 {
        std::process::exit(3);
    }
}

/// `native-build <thư mục view> --out=<platforms/apple/generated> [--runtime=<dist-runtime.json>] [--context=web] [--css=<tệp>]… [--css-dir=<thư mục>]`
fn native_build(dir: &str, flags: &[String]) {
    use saola_compiler::view::native_build::{build_swiftui, css_in, Options};
    use std::path::{Path, PathBuf};
    let (mut out, mut runtime, mut context) = (None, None, "web".to_string());
    let (mut compose, mut package) = (false, "dev.saola.generated".to_string());
    let (mut desktop, mut title) = (false, "Saola".to_string());
    let mut css: Vec<PathBuf> = Vec::new();
    for f in flags {
        if let Some(v) = f.strip_prefix("--out=") {
            out = Some(v.to_string());
        } else if let Some(v) = f.strip_prefix("--runtime=") {
            runtime = Some(v.to_string());
        } else if let Some(v) = f.strip_prefix("--context=") {
            context = v.to_string();
        } else if let Some(v) = f.strip_prefix("--emit=") {
            match v {
                "swiftui" => compose = false,
                "rust" => desktop = true,
                "compose" => compose = true,
                other => {
                    eprintln!("--emit nhận swiftui|compose|rust, không phải `{other}`");
                    std::process::exit(2);
                }
            }
        } else if let Some(v) = f.strip_prefix("--title=") {
            title = v.to_string();
        } else if let Some(v) = f.strip_prefix("--package=") {
            package = v.to_string();
        } else if let Some(v) = f.strip_prefix("--css=") {
            css.push(v.into());
        } else if let Some(v) = f.strip_prefix("--css-dir=") {
            css.extend(css_in(Path::new(v)).unwrap_or_else(|e| panic!("{v}: {e}")));
        } else {
            eprintln!("tuỳ chọn lạ: {f}");
            std::process::exit(2);
        }
    }
    let Some(out) = out else {
        eprintln!("thiếu --out=<thư mục>");
        std::process::exit(2);
    };
    let json = runtime.map(|r| std::fs::read_to_string(&r).unwrap_or_else(|e| panic!("đọc {r}: {e}")));
    let opts = Options { views: Path::new(dir), out: Path::new(&out), css_files: &css, runtime: json.as_deref().map(|j| (j, context.as_str())), compose_package: compose.then_some(package.as_str()), desktop: desktop.then_some((package.as_str(), title.as_str())) };
    match build_swiftui(&opts) {
        Ok(r) => {
            for (v, w) in &r.warnings {
                eprintln!("cảnh báo [{v}]: {w}");
            }
            for f in &r.removed {
                eprintln!("xoá {f} (view không còn)");
            }
            for (v, e) in &r.failed {
                eprintln!("UNSUPPORTED [{v}]: {e}");
            }
            eprintln!("đã ghi {} tệp vào {out}; {} view chưa hỗ trợ", r.written.len(), r.failed.len());
            if !r.failed.is_empty() {
                std::process::exit(3);
            }
        }
        Err(e) => {
            eprintln!("lỗi: {e}");
            std::process::exit(1);
        }
    }
}

/// `native-routes <dist-runtime.json> [--context=web]`: in `SaolaGenerated.swift` (bảng route + màn hình).
fn native_routes(file: &str, flags: &[String]) {
    let mut context = "web".to_string();
    let (mut compose, mut package) = (false, "dev.saola.generated".to_string());
    for f in flags {
        if let Some(v) = f.strip_prefix("--context=") {
            context = v.to_string();
        } else if f == "--emit=compose" {
            compose = true;
        } else if let Some(v) = f.strip_prefix("--package=") {
            package = v.to_string();
        } else {
            eprintln!("tuỳ chọn lạ: {f}");
            std::process::exit(2);
        }
    }
    let json = std::fs::read_to_string(file).expect("đọc được tệp");
    let routes = if compose { saola_compiler::view::swift::routes_kotlin(&json, &context, file, &package) } else { saola_compiler::view::swift::routes_swift(&json, &context, file) };
    match routes {
        Ok(code) => print!("{code}"),
        Err(e) => {
            eprintln!("lỗi: {e}");
            std::process::exit(3);
        }
    }
}

/// `view-ssr <tệp.sao>`: in template Jinja (đích SSR) của view; thoát 3 nếu chưa hỗ trợ.
fn view_swiftui(file: &str, flags: &[String]) {
    use saola_compiler::source::{Platform, SourceSplitter};
    use saola_compiler::view::{parse_view, swift::{compile_compose_css, compile_swiftui_css}};
    let mut name = None;
    let (mut compose, mut package) = (false, "dev.saola.generated".to_string());
    let mut layouts = None;
    let mut css_files: Vec<String> = Vec::new();
    for f in flags {
        if let Some(v) = f.strip_prefix("--name=") {
            name = Some(v.to_string());
        } else if let Some(v) = f.strip_prefix("--layouts=") {
            layouts = Some(v.to_string());
        } else if f == "--emit=compose" {
            compose = true;
        } else if let Some(v) = f.strip_prefix("--package=") {
            package = v.to_string();
        } else if let Some(v) = f.strip_prefix("--css=") {
            css_files.push(v.to_string());
        } else {
            eprintln!("tuỳ chọn lạ: {f}");
            std::process::exit(2);
        }
    }
    let css_texts: Vec<String> = css_files.iter().map(|f| std::fs::read_to_string(f).unwrap_or_else(|e| panic!("đọc {f}: {e}"))).collect();
    let css_refs: Vec<&str> = css_texts.iter().map(String::as_str).collect();
    let stem = std::path::Path::new(file).file_stem().and_then(|s| s.to_str()).unwrap_or("View");
    let name = name.unwrap_or_else(|| format!("{}Screen", stem.chars().next().map(|c| c.to_ascii_uppercase().to_string() + &stem[1..]).unwrap_or_default()));
    let text = std::fs::read_to_string(file).expect("đọc được tệp");
    let platform = if compose { Platform::Android } else { Platform::Ios };
    let parts = SourceSplitter::on(platform).split(&text).expect("tách được");
    let load = layouts.map(|dir| {
        move |n: &str| {
            let t = std::fs::read_to_string(format!("{dir}/{}.sao", n.trim_start_matches("layouts."))).ok()?;
            let p = SourceSplitter::on(platform).split(&t).ok()?;
            parse_view(&p.blade).ok()
        }
    });
    let loader = load.as_ref().map(|f| f as &dyn Fn(&str) -> Option<saola_compiler::view::View>);
    let compiled = if compose { compile_compose_css(&parts, &name, file, &package, loader, &css_refs) } else { compile_swiftui_css(&parts, &name, file, loader, &css_refs) };
    match compiled {
        Ok(o) => {
            for w in &o.warnings {
                eprintln!("cảnh báo: {w}");
            }
            print!("{}", o.code);
        }
        Err(e) => {
            eprintln!("UNSUPPORTED: {e}");
            std::process::exit(3);
        }
    }
}

fn view_ssr(file: &str) {
    use saola_compiler::source::SourceSplitter;
    use saola_compiler::view::{compile_ssr_for, Whitespace};
    saola_compiler::view::uilib::mark_source(Some(std::path::Path::new(file)), None);
    let text = std::fs::read_to_string(file).expect("đọc được tệp");
    let parts = SourceSplitter::default().split(&text).expect("tách được");
    match compile_ssr_for(&parts, Whitespace::Php, Some(file)) {
        Ok(j) => print!("{j}"),
        Err(e) => {
            println!("UNSUPPORTED: {e}");
            std::process::exit(3);
        }
    }
}

/// `compile <tệp.sao|-> --json [--view-path=] [--fn=] [--factory=] [--view-format=class|descriptor] [--asset-prefix=] [--emit=js|blade|both]`
/// `[--platform=web|ios|android|macos|linux|windows]`
///
/// `--platform` (mặc định `web`): giữ phần dành cho nền tảng đó (`<script ios setup>`, `@only('ios')`, `<ios>`…). Bản đóng gói chạy chung
/// trên nhiều nền tảng thì ghi đủ (`--platform=ios,android`); view có phần khác nhau giữa chúng bị từ chối, không chọn bừa một bên.
///
/// Cùng hợp đồng với `php bin/saoc compile` để `@saolabs/builder` (`SAOLA_PHP_COMPILER`) dùng được compiler Rust. In một dòng JSON:
/// `{js, blade, css, imports, markers, warnings, lang}`. `blade` là template Jinja (đích SSR của Laravel for Rust); khoá giữ tên cũ
/// vì builder đọc tên đó. Không dùng `--emit=blade` thì lỗi SSR chỉ thành cảnh báo (bản SPA không cần SSR); dùng thì là lỗi.
///
/// Cờ nhận nhưng bỏ qua (compiler Rust tự quyết, đầu ra vẫn đúng): `--namespace`, `--lang`, `--id-mode`, `--fuse-rows`,
/// `--client-helpers`. Cờ làm đổi nghĩa mà chưa hỗ trợ nên bị từ chối (thoát 2): `--sandbox`, `--directives`.
fn compile_cmd(file: &str, flags: &[String]) {
    use saola_compiler::source::platform::{names, variants, Platform};
    use saola_compiler::source::SourceSplitter;
    use saola_compiler::view::{compile_file, compile_ssr_for, is_typescript, FileNames, ViewFormat, Whitespace};
    let (mut view_path, mut component, mut factory) = ("parity.view".to_string(), "View".to_string(), "ViewFactory".to_string());
    let (mut format, mut asset_prefix, mut emit) = (ViewFormat::Class, "static/saola/web/assets/".to_string(), "both".to_string());
    let (mut strict_urls, mut platforms) = (false, vec![Platform::Web]);
    for flag in flags {
        let (name, value) = flag.split_once('=').unwrap_or((flag.as_str(), ""));
        match name {
            "--json" => {}
            "--strict-urls" => strict_urls = true,
            "--view-path" => view_path = value.into(),
            "--fn" => component = value.into(),
            "--factory" => factory = value.into(),
            "--asset-prefix" => asset_prefix = value.into(),
            "--platform" => match Platform::parse_list(value) {
                Ok(list) if !list.is_empty() => platforms = list,
                Ok(_) => fail(2, &format!("--platform cần tên nền tảng ({})", names(&Platform::ALL))),
                Err(e) => fail(2, &format!("--platform: {e}")),
            },
            "--emit" if matches!(value, "js" | "blade" | "both") => emit = value.into(),
            "--emit" => fail(2, "--emit phải là js, blade hoặc both"),
            "--view-format" => match ViewFormat::parse(value) {
                Some(f) => format = f,
                None => fail(2, "--view-format phải là class hoặc descriptor"),
            },
            "--namespace" | "--lang" | "--id-mode" | "--fuse-rows" | "--client-helpers" => {}
            "--sandbox" | "--directives" => fail(2, &format!("{name}: compiler Rust chưa hỗ trợ (directive người dùng và chế độ sandbox)")),
            _ => fail(2, &format!("tuỳ chọn lạ: {flag}")),
        }
    }
    let text = if file == "-" {
        let mut s = String::new();
        io::Read::read_to_string(&mut io::stdin(), &mut s).unwrap_or_else(|e| fail(1, &format!("đọc stdin: {e}")));
        s
    } else {
        std::fs::read_to_string(file).unwrap_or_else(|e| fail(1, &format!("đọc {file}: {e}")))
    };
    saola_compiler::view::uilib::mark_source((file != "-").then(|| std::path::Path::new(file)), Some(&view_path));
    let mut warnings: Vec<String> = Vec::new();
    let versions = variants(&text).unwrap_or_else(|e| fail(1, &format!("{e}")));
    let Some((on, own)) = versions.iter().find(|(on, _)| platforms.iter().all(|p| on.contains(p))) else {
        fail(3, &format!("view có phần khác nhau giữa {}, mà bản build này chạy chung cho các nền tảng đó; build riêng từng nền tảng", names(&platforms)));
    };
    let mut findings = saola_compiler::view::script_lint::lint(file, own);
    // script chỉ dành cho web được dùng API của trình duyệt; script dùng chung thì bản của nền tảng khác cũng thấy phát hiện đó
    if on == &[Platform::Web] {
        let shared: Vec<_> = versions.iter().filter(|v| v.0 != *on).flat_map(|v| saola_compiler::view::script_lint::lint(file, &v.1)).collect();
        findings.retain(|f| f.syntax || shared.contains(f));
    }
    for finding in findings {
        if finding.syntax {
            fail(3, &saola_compiler::view::script_lint::format(file, &finding, false));
        }
        warnings.push(saola_compiler::view::script_lint::format(file, &finding, false));
    }
    let parts = SourceSplitter::on(platforms[0]).split(&text).unwrap_or_else(|e| fail(1, &format!("{e}")));
    // luật URL: cảnh báo mặc định (app cũ còn đường dẫn viết cứng), `--strict-urls` thì từ chối biên dịch
    if let Some(msg) = saola_compiler::view::url_lint::report(&saola_compiler::view::url_lint::lint_source(&text)) {
        if strict_urls {
            fail(3, &msg);
        }
        warnings.push(msg);
    }
    // luật khai báo: tên trùng hoặc đè tên dành riêng làm view hỏng, nên từ chối biên dịch
    if let Some(msg) = saola_compiler::view::decl_lint::report(&saola_compiler::view::decl_lint::lint(&parts)) {
        fail(3, &msg);
    }
    let js = if emit == "blade" {
        String::new()
    } else {
        let names = FileNames { view_path: &view_path, component: &component, factory: &factory, format };
        compile_file(&parts, &asset_prefix, Whitespace::Php, true, &names).unwrap_or_else(|e| fail(3, &format!("{e}")))
    };
    let blade = if emit == "js" {
        String::new()
    } else {
        let ssr_path = if view_path != "parity.view" {
            Some(view_path.as_str())
        } else if file != "-" {
            Some(file)
        } else {
            None
        };
        match compile_ssr_for(&parts, Whitespace::Php, ssr_path) {
            Ok(j) => j,
            Err(e) if emit == "both" => {
                warnings.push(format!("ssr: {e}"));
                String::new()
            }
            Err(e) => fail(3, &format!("{e}")),
        }
    };
    let lang = if is_typescript(&parts.declarations) { "ts" } else { "js" };
    println!("{}", json!({ "js": js, "blade": blade, "css": [], "imports": [], "markers": [], "warnings": warnings, "lang": lang }));
}

fn fail(code: i32, message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(code)
}

/// `ts-swift|ts-kotlin <gốc dự án> <tệp.ts>…`: dịch các module TS (và mọi thứ chúng nạp) sang Swift/Kotlin, in ra thư mục `--out`
/// nếu có. Kotlin nhận thêm `--package <gói>`.
fn ts_native(root: &str, files: &[String], kotlin: bool) {
    use saola_compiler::view::jsmod::project::{Graph, Project};
    let mut out_dir: Option<String> = None;
    let mut entries: Vec<std::path::PathBuf> = Vec::new();
    let mut package = "app.saola".to_string();
    let mut it = files.iter();
    while let Some(f) = it.next() {
        if f == "--out" {
            out_dir = it.next().cloned();
        } else if f == "--package" {
            package = it.next().cloned().unwrap_or(package);
        } else {
            entries.push(std::path::PathBuf::from(f));
        }
    }
    let mut proj = Project::new(std::path::Path::new(root));
    proj.kotlin = kotlin.then_some(package);
    let mut g = Graph::default();
    proj.translate_graph(&entries, &mut g);
    for e in &g.errors {
        eprintln!("LỖI {e}");
    }
    for (path, (ident, m)) in &g.modules {
        for w in &m.warnings {
            eprintln!("cảnh báo {w}");
        }
        for (k, why) in &m.unsupported {
            eprintln!("không dịch được [{k}] {why}");
        }
        match &out_dir {
            Some(d) => {
                std::fs::create_dir_all(d).unwrap();
                let ext = if kotlin { "kt" } else { "swift" };
                std::fs::write(format!("{d}/{ident}.{ext}"), &m.code).unwrap();
            }
            None => {
                println!("// ===== {} ({ident}) =====\n{}", path.display(), m.code);
            }
        }
    }
    if !g.errors.is_empty() {
        std::process::exit(1);
    }
}
