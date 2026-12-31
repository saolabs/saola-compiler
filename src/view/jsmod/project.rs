//! Phân giải module của một dự án (tsconfig `paths`, đuôi tệp, cặp `.native.ts`) và dịch cả đồ thị phụ thuộc.
use super::*;
use std::cell::RefCell;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Project {
    pub root: PathBuf,
    /// Đặt thì module được dịch sang Kotlin trong gói này; mặc định Swift.
    pub kotlin: Option<String>,
    /// (tiền tố trước dấu `*`, các thư mục thay thế đã nối với root); xếp dài trước.
    paths: Vec<(String, Vec<PathBuf>)>,
}

#[derive(Debug, Default)]
pub struct Graph {
    /// đường dẫn tệp (chuẩn hoá) → kết quả
    pub modules: BTreeMap<PathBuf, (String, ModuleOut)>,
    /// lỗi không cứu được (không đọc/parse được một tệp)
    pub errors: Vec<String>,
}

fn strip_json_comments(s: &str) -> String {
    let b: Vec<char> = s.chars().collect();
    let mut o = String::new();
    let (mut i, mut in_str) = (0, false);
    while i < b.len() {
        let c = b[i];
        if in_str {
            o.push(c);
            if c == '\\' && i + 1 < b.len() {
                o.push(b[i + 1]);
                i += 1;
            } else if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
            o.push(c);
        } else if c == '/' && b.get(i + 1) == Some(&'/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
            continue;
        } else if c == '/' && b.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            continue;
        } else {
            o.push(c);
        }
        i += 1;
    }
    o
}

impl Project {
    pub fn new(root: &Path) -> Project {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let mut paths: Vec<(String, Vec<PathBuf>)> = Vec::new();
        if let Ok(text) = std::fs::read_to_string(root.join("tsconfig.json")) {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&strip_json_comments(&text)) {
                let base = v["compilerOptions"]["baseUrl"].as_str().unwrap_or(".").to_string();
                if let Some(map) = v["compilerOptions"]["paths"].as_object() {
                    for (k, arr) in map {
                        let prefix = k.trim_end_matches('*').to_string();
                        let dirs: Vec<PathBuf> = arr.as_array().into_iter().flatten().filter_map(|x| x.as_str()).map(|t| root.join(&base).join(t.trim_end_matches('*'))).collect();
                        paths.push((prefix, dirs));
                    }
                }
            }
        }
        // Tên cố định của Saola như trong builder: dự án không phải khai lại; đã khai thì bản của dự án được dùng.
        let saola = root.join("resources/saola");
        if saola.is_dir() {
            let common = saola.join(if saola.join("_common").is_dir() || !saola.join("_app").is_dir() { "_common" } else { "_app" });
            let mut names = vec![("@sao/".to_string(), saola.clone()), ("@common/".to_string(), common.clone())];
            names.extend(std::fs::read_dir(&saola).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).filter_map(|e| {
                let name = e.file_name().into_string().ok()?;
                name.starts_with(|c: char| c.is_ascii_lowercase()).then(|| (format!("@{name}/"), e.path()))
            }));
            names.push(("@app/".to_string(), common)); // chỉ khi không có context `app`
            for (prefix, dir) in names {
                if !paths.iter().any(|(p, _)| *p == prefix) {
                    paths.push((prefix, vec![dir]));
                }
            }
        }
        paths.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        Project { root, paths, kotlin: None }
    }

    /// Tệp thật ứng với một đường dẫn không đuôi: thử `.native.ts` trước (cặp dành cho native), rồi `.ts/.tsx/.js/.mjs`, rồi `/index.*`.
    fn probe(base: &Path) -> Option<PathBuf> {
        let s = base.to_string_lossy().to_string();
        let exts = ["ts", "tsx", "js", "mjs"];
        let strip = |s: &str| -> String {
            for e in [".ts", ".tsx", ".js", ".mjs"] {
                if let Some(t) = s.strip_suffix(e) {
                    return t.to_string();
                }
            }
            s.to_string()
        };
        let stem = strip(&s);
        for cand in [stem.clone(), format!("{stem}/index")] {
            for e in exts {
                let n = PathBuf::from(format!("{cand}.native.{e}"));
                if n.is_file() {
                    return Some(n);
                }
            }
            for e in exts {
                let n = PathBuf::from(format!("{cand}.{e}"));
                if n.is_file() {
                    return Some(n);
                }
            }
        }
        None
    }

    pub fn resolve(&self, from: &Path, spec: &str) -> Import {
        if spec == "@saolabs/client" || spec.starts_with("@saolabs/client/") {
            return Import::Client;
        }
        let file = if spec.starts_with("./") || spec.starts_with("../") {
            let base = from.parent().unwrap_or(Path::new("."));
            Self::probe(&base.join(spec))
        } else {
            let mut hit = None;
            for (prefix, dirs) in &self.paths {
                if let Some(rest) = spec.strip_prefix(prefix.as_str()) {
                    if prefix.is_empty() && !spec.is_empty() {
                        continue;
                    }
                    for d in dirs {
                        if let Some(f) = Self::probe(&d.join(rest)) {
                            hit = Some(f);
                            break;
                        }
                    }
                    if hit.is_some() {
                        break;
                    }
                }
            }
            hit
        };
        match file {
            Some(f) => {
                let f = f.canonicalize().unwrap_or(f);
                Import::Module { ident: self.ident(&f), exports: vec![] }
            }
            None if spec.starts_with('.') || self.paths.iter().any(|(p, _)| spec.starts_with(p.as_str()) && !p.is_empty()) => Import::Missing(format!("không tìm thấy tệp cho `{spec}`")),
            None => {
                // gói npm: chỉ CSS/asset/kiểu thì bỏ qua, còn lại chưa có bản native
                if spec.ends_with(".css") || spec.ends_with(".scss") || spec.ends_with(".svg") || spec.ends_with(".png") {
                    Import::Ignore
                } else {
                    Import::Missing(format!("gói `{spec}` chưa có bản native (cần phương án riêng)"))
                }
            }
        }
    }

    /// `JSM_<đường dẫn tương đối không đuôi>`.
    pub fn ident(&self, file: &Path) -> String {
        let rel = file.strip_prefix(&self.root).unwrap_or(file).to_string_lossy().to_string();
        let mut stem = rel.as_str();
        for e in [".native.ts", ".native.tsx", ".native.js", ".ts", ".tsx", ".js", ".mjs"] {
            if let Some(t) = stem.strip_suffix(e) {
                stem = t;
                break;
            }
        }
        format!("JSM_{}", swift_ident(stem))
    }

    /// Dịch `entry` cùng mọi module nó nạp (đệ quy, theo thứ tự phụ thuộc trước).
    pub fn translate_graph(&self, entries: &[PathBuf], graph: &mut Graph) {
        let stack = RefCell::new(Vec::<PathBuf>::new());
        for e in entries {
            let e = e.canonicalize().unwrap_or_else(|_| e.clone());
            self.visit(&e, graph, &stack);
        }
    }

    fn visit(&self, file: &Path, graph: &mut Graph, stack: &RefCell<Vec<PathBuf>>) {
        if graph.modules.contains_key(file) || stack.borrow().iter().any(|p| p == file) {
            return;
        }
        stack.borrow_mut().push(file.to_path_buf());
        let src = match std::fs::read_to_string(file) {
            Ok(s) => s,
            Err(e) => {
                graph.errors.push(format!("{}: {e}", file.display()));
                stack.borrow_mut().pop();
                return;
            }
        };
        // phụ thuộc trước, để biết export của chúng (cho `export *`)
        let specs = scan_specs(&src);
        let mut resolved: HashMap<String, Import> = HashMap::new();
        for sp in specs {
            let mut imp = self.resolve(file, &sp);
            if let Import::Module { ident, .. } = &imp {
                let target = self.module_path(file, &sp);
                if let Some(t) = target {
                    self.visit(&t, graph, stack);
                    let exports = graph.modules.get(&t).map(|(_, m)| m.exports.clone()).unwrap_or_default();
                    imp = Import::Module { ident: ident.clone(), exports };
                }
            }
            resolved.insert(sp, imp);
        }
        let ident = self.ident(file);
        let name = file.strip_prefix(&self.root).unwrap_or(file).to_string_lossy().to_string();
        let lookup = |s: &str| resolved.get(s).cloned().unwrap_or_else(|| Import::Missing(format!("`{s}` không phân giải được")));
        let translated = match &self.kotlin {
            Some(package) => translate_kotlin(&src, &name, &ident, &lookup, package),
            None => translate(&src, &name, &ident, &lookup),
        };
        match translated {
            Ok(m) => {
                graph.modules.insert(file.to_path_buf(), (ident, m));
            }
            Err(e) => graph.errors.push(e),
        }
        stack.borrow_mut().pop();
    }

    /// Dịch một đoạn mã (không phải tệp trên đĩa, vd `<script setup>` của view) với các module đã có trong `graph`.
    /// `from` là tệp mà đường dẫn tương đối `./x` tính từ đó.
    pub fn translate_text(&self, from: &Path, graph: &Graph, src: &str, label: &str, ident: &str, scope: &[String]) -> Result<ModuleOut, String> {
        let mut resolved: HashMap<String, Import> = HashMap::new();
        for sp in scan_specs(src) {
            let mut imp = self.resolve(from, &sp);
            if let Import::Module { ident: mid, .. } = &imp {
                let target = self.module_path(from, &sp);
                match target.as_ref().and_then(|t| graph.modules.get(t)) {
                    Some((_, m)) => imp = Import::Module { ident: mid.clone(), exports: m.exports.clone() },
                    None => imp = Import::Missing(format!("module `{sp}` chưa được dịch")),
                }
            }
            resolved.insert(sp, imp);
        }
        super::translate_to(src, label, ident, &|s| resolved.get(s).cloned().unwrap_or_else(|| Import::Missing(format!("`{s}` không phân giải được"))), scope, self.kotlin.as_deref())
    }

    pub fn module_file(&self, from: &Path, spec: &str) -> Option<PathBuf> {
        self.module_path(from, spec)
    }

    fn module_path(&self, from: &Path, spec: &str) -> Option<PathBuf> {
        // tính lại tệp đích (resolve trả ident, không trả đường dẫn)
        let probe_rel = |base: PathBuf| Self::probe(&base);
        let f = if spec.starts_with("./") || spec.starts_with("../") {
            probe_rel(from.parent().unwrap_or(Path::new(".")).join(spec))
        } else {
            self.paths.iter().find_map(|(prefix, dirs)| {
                let rest = spec.strip_prefix(prefix.as_str())?;
                dirs.iter().find_map(|d| Self::probe(&d.join(rest)))
            })
        };
        f.map(|f| f.canonicalize().unwrap_or(f))
    }
}

/// Mọi `from '…'`/`import '…'` của một tệp, thô nhưng đủ để dựng đồ thị (parse thật làm ở `translate`).
fn scan_specs(src: &str) -> Vec<String> {
    let allocator = Allocator::default();
    let ret = Parser::new(&allocator, src, SourceType::ts()).parse();
    let mut out: Vec<String> = Vec::new();
    for st in &ret.program.body {
        let s = match st {
            js::Statement::ImportDeclaration(i) if !i.import_kind.is_type() => Some(i.source.value.display().to_string()),
            js::Statement::ExportAllDeclaration(e) => Some(e.source.value.display().to_string()),
            js::Statement::ExportFromDeclaration(e) if !e.export_kind.is_type() => Some(e.source.value.display().to_string()),
            _ => None,
        };
        if let Some(s) = s {
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
    for s in dynamic_specs(src) {
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}
