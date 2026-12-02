//! Lượt 1 của preprocessor: quét khai báo để dựng bảng ký hiệu. Port của `SymbolCollector.php`.
//!
//! Bảng này cho các tầng sau biết định danh nào là biến người dùng khai báo và định danh nào là
//! hàm có sẵn: không có nó `count(items)` sẽ thành `$count($items)`.

use super::{Symbol, SymbolTable, SymbolType};
use crate::rx;
use crate::support::{extract_parens, find_assignment, php, split_top_level};

#[derive(Default)]
pub struct SymbolCollector {
    table: SymbolTable,
}

impl SymbolCollector {
    pub fn table(&self) -> &SymbolTable {
        &self.table
    }

    pub fn collect(&mut self, content: &str) -> &SymbolTable {
        self.table.reset();
        self.collect_states(content);
        self.collect_vars(content);
        self.collect_lets(content);
        self.collect_consts(content);
        self.collect_assets(content);
        &self.table
    }

    /// `@state(count = 0)` / `@states({ count: 0 })` / `@useState($count, 0)`.
    /// Mỗi state sinh thêm setter `setTênState`.
    fn collect_states(&mut self, content: &str) {
        for inner in directive_bodies(content, rx!(r"(?-u)@states?\s*\(")) {
            let mut parse = php::trim(&inner).to_string();
            if parse.starts_with('{') && parse.ends_with('}') {
                parse = php::trim(php::substr_cut(&parse, 1, 1)).to_string();
            }
            for part in split_top_level(&parse, ",") {
                let colon = part.find(':');
                let eq = find_assignment(&part);
                let mut name = String::new();
                if let Some(c) = colon.filter(|&c| eq.is_none_or(|e| c < e)) {
                    name = strip_quotes(php::trim(&part[..c]));
                } else if let Some(e) = eq {
                    name = strip_dollar(php::trim(&part[..e]));
                }
                if !name.is_empty() {
                    self.add_state_with_setter(&name, "@states");
                }
            }
        }
        // Cú pháp cũ: @useState($name, value)
        for inner in directive_bodies(content, rx!(r"(?-u)@useState\s*\(")) {
            let parts = split_top_level(&inner, ",");
            if let Some(first) = parts.first() {
                self.add_state_with_setter(&strip_dollar(php::trim(first)), "@useState");
            }
        }
    }

    fn add_state_with_setter(&mut self, name: &str, source: &str) {
        self.table.add(name, Symbol::new(SymbolType::State, source));
        let setter = format!("set{}", php::ucfirst(name));
        let mut sym = Symbol::new(SymbolType::Setter, source);
        sym.state_of = Some(name.to_string());
        self.table.add(&setter, sym);
    }

    /// `@vars(a, b)` hoặc `@props({ title: '' })` / `@props(['title' => ''])`.
    fn collect_vars(&mut self, content: &str) {
        let key_re = rx!(r#"(?-u)\A['"]?(\w+)['"]?\s*(?:=>|:|=)\s*"#);
        let word_re = rx!(r"(?-u)\A\w+\z");
        for inner in directive_bodies(content, rx!(r"(?-u)@(?:vars|props)\s*\(")) {
            let trimmed = php::trim(&inner);
            if trimmed.starts_with('[') || trimmed.starts_with('{') {
                let body = php::trim(php::substr_cut(trimmed, 1, 1));
                for part in split_top_level(body, ",") {
                    let p = php::trim(&part);
                    if let Some(m) = key_re.captures(p.as_bytes()) {
                        let name = php::to_string(m.get(1).unwrap().as_bytes());
                        self.table.add(&name, Symbol::new(SymbolType::Var, "@vars"));
                    } else if word_re.is_match(p.as_bytes()) {
                        self.table.add(p, Symbol::new(SymbolType::Var, "@vars"));
                    }
                }
                continue;
            }
            for part in split_top_level(&inner, ",") {
                let mut name = strip_dollar(php::trim(&part));
                // `@vars(a = 1)` là dạng ĐANG DÙNG THẬT: bỏ sót thì tên trùng NO_PREFIX (`event`, `Date`…)
                // mất `$` khi sang PHP.
                if let Some(eq) = name.find('=') {
                    name = php::trim(&name[..eq]).to_string();
                }
                if !name.is_empty() && word_re.is_match(name.as_bytes()) {
                    self.table.add(&name, Symbol::new(SymbolType::Var, "@vars"));
                }
            }
        }
    }

    /// `@let(total = price * 2)`. Dùng `strpos('=')` THÔ (không phải findAssignment) như bản JS:
    /// `@let(a == b)` cắt ở dấu `=` đầu tiên. Giữ nguyên hành vi.
    fn collect_lets(&mut self, content: &str) {
        for inner in directive_bodies(content, rx!(r"(?-u)@(?:let|computed)\s*\(")) {
            let Some(eq) = inner.find('=') else { continue };
            self.add_assignment(php::trim(&inner[..eq]), php::trim(&inner[eq + 1..]), "@let", SymbolType::Local);
        }
    }

    /// `@const(API = '/api')` hoặc `@const([count, setCount] = useState(0))`.
    fn collect_consts(&mut self, content: &str) {
        for inner in directive_bodies(content, rx!(r"(?-u)@const\s*\(")) {
            let Some(eq) = find_assignment(&inner) else { continue };
            self.add_assignment(php::trim(&inner[..eq]), php::trim(&inner[eq + 1..]), "@const", SymbolType::Constant);
        }
    }

    fn add_assignment(&mut self, lhs: &str, rhs: &str, source: &str, plain: SymbolType) {
        if lhs.starts_with('[') || lhs.starts_with('{') {
            self.collect_destructured(lhs, rhs, source);
            return;
        }
        let ty = if is_function_expression(rhs) { SymbolType::Func } else { plain };
        self.table.add(&strip_dollar(lhs), Symbol::new(ty, source));
    }

    /// `@asset(logo = 'images/logo.png')` / `@assets({ logo: 'images/logo.png' })`.
    /// Không sinh biến runtime: chỗ dùng được bung thẳng thành `asset('<prefix>/<path>')`.
    fn collect_assets(&mut self, content: &str) {
        let word_re = rx!(r"(?-u)\A\w+\z");
        for inner in directive_bodies(content, rx!(r"(?-u)@assets?\s*\(")) {
            let mut parse = php::trim(&inner).to_string();
            if parse.starts_with('{') && parse.ends_with('}') {
                parse = php::trim(php::substr_cut(&parse, 1, 1)).to_string();
            }
            for part in split_top_level(&parse, ",") {
                let p = php::trim(&part);
                if p.is_empty() {
                    continue;
                }
                let colon = p.find(':');
                let eq = find_assignment(p);
                let (name, raw) = if let Some(e) = eq.filter(|&e| colon.is_none_or(|c| e < c)) {
                    (&p[..e], &p[e + 1..])
                } else if let Some(c) = colon {
                    (&p[..c], &p[c + 1..])
                } else {
                    continue;
                };
                let name = strip_dollar(&strip_quotes(php::trim(name)));
                let asset_path = strip_quotes(php::trim(raw));
                if !name.is_empty() && word_re.is_match(name.as_bytes()) && !asset_path.is_empty() {
                    let mut sym = Symbol::new(SymbolType::Asset, "@asset");
                    sym.asset_path = Some(asset_path);
                    self.table.add(&name, sym);
                }
            }
        }
    }

    /// `[a, setA] = useState()` hoặc `{host, port} = config`. Với `useState(...)`, tên khớp `^set[A-Z]`
    /// là setter, còn lại là state (quy ước cặp đôi của React).
    fn collect_destructured(&mut self, lhs: &str, rhs: &str, source: &str) {
        let inner = php::substr_cut(lhs, 1, 1);
        let is_use_state = rx!(r"(?-u)\buseState\s*\(").is_match(rhs.as_bytes());
        let word_re = rx!(r"(?-u)\A\w+\z");
        let set_re = rx!(r"(?-u)\Aset[A-Z]");
        for raw in split_top_level(inner, ",") {
            let name = strip_dollar(php::trim(&raw));
            if name.is_empty() || !word_re.is_match(name.as_bytes()) {
                continue;
            }
            let ty = if !is_use_state {
                SymbolType::Local
            } else if set_re.is_match(name.as_bytes()) {
                SymbolType::Setter
            } else {
                SymbolType::State
            };
            let mut sym = Symbol::new(ty, source);
            sym.pattern = Some("destructured".into());
            self.table.add(&name, sym);
        }
    }
}

/// Nội dung trong ngoặc của mọi lần directive xuất hiện.
fn directive_bodies(content: &str, re: &regex::bytes::Regex) -> Vec<String> {
    let bytes = content.as_bytes();
    let mut bodies = Vec::new();
    let mut offset = 0;
    while offset < bytes.len() {
        let Some(m) = re.find(&bytes[offset..]) else { break };
        let match_end = offset + m.end();
        if let Some(inner) = extract_parens(content, match_end - 1) {
            bodies.push(inner);
        }
        offset = match_end;
    }
    bodies
}

fn is_function_expression(value: &str) -> bool {
    let v = php::trim(value);
    if v.is_empty() {
        return false;
    }
    v.starts_with("function")
        || rx!(r"(?-u)\A\(.*\)\s*=>").is_match(v.as_bytes())
        || rx!(r"(?-u)\A\w+\s*=>").is_match(v.as_bytes())
}

/// `preg_replace('/^[\'"]|[\'"]$/', '', $v)`: bỏ một dấu nháy đầu và một dấu nháy cuối.
fn strip_quotes(v: &str) -> String {
    let is_q = |c: char| c == '\'' || c == '"';
    let rest = v.strip_prefix(is_q).unwrap_or(v);
    rest.strip_suffix(is_q).unwrap_or(rest).to_string()
}

fn strip_dollar(v: &str) -> String {
    v.strip_prefix('$').unwrap_or(v).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(src: &str) -> SymbolTable {
        let mut c = SymbolCollector::default();
        c.collect(src);
        c.table().clone()
    }

    #[test]
    fn states_get_setters() {
        let t = table("@state(count: number = 0) @states({ open: false })");
        assert_eq!(t.get("count").unwrap().ty, SymbolType::State);
        let s = t.get("setCount").unwrap();
        assert_eq!((s.ty, s.state_of.as_deref()), (SymbolType::Setter, Some("count")));
        assert!(t.has("setOpen"));
    }

    #[test]
    fn vars_both_forms_and_defaults() {
        let t = table("@vars(a, b = 1) @props({ title: '', 'sub' => 2 })");
        for n in ["a", "b", "title", "sub"] {
            assert_eq!(t.get(n).unwrap().ty, SymbolType::Var, "{n}");
        }
    }

    #[test]
    fn let_const_function_and_destructuring() {
        let t = table("@let(f = (x) => x) @const(API = '/api') @const([n, setN] = useState(0)) @let({a, b} = obj)");
        assert_eq!(t.get("f").unwrap().ty, SymbolType::Func);
        assert_eq!(t.get("API").unwrap().ty, SymbolType::Constant);
        assert_eq!(t.get("n").unwrap().ty, SymbolType::State);
        assert_eq!(t.get("setN").unwrap().ty, SymbolType::Setter);
        assert_eq!(t.get("a").unwrap().pattern.as_deref(), Some("destructured"));
    }

    #[test]
    fn assets_carry_path() {
        let t = table("@asset(logo = 'images/logo.png') @assets({ hero: \"h.jpg\" })");
        assert_eq!(t.get("logo").unwrap().asset_path.as_deref(), Some("images/logo.png"));
        assert_eq!(t.get("hero").unwrap().asset_path.as_deref(), Some("h.jpg"));
    }

    #[test]
    fn root_is_consulted_before_scopes() {
        // Hành vi THẬT của PHP: `get()` tra `$this->symbols` trước `$scopeStack`, trái với chú thích
        // của chính nó ("biến vòng lặp che khuất ký hiệu gốc"). Giữ nguyên; xem docs.
        let mut t = SymbolTable::default();
        t.add("x", Symbol::new(SymbolType::Var, "@vars"));
        t.push_scope();
        t.add_scoped("x", Symbol::new(SymbolType::LoopVar, "@foreach"));
        t.add_scoped("item", Symbol::new(SymbolType::LoopVar, "@foreach"));
        assert_eq!(t.get("x").unwrap().ty, SymbolType::Var);
        assert_eq!(t.get("item").unwrap().ty, SymbolType::LoopVar);
        t.pop_scope();
        assert!(!t.has("item"));
    }
}
