//! Bộ CSS cho đích native (N3 của `docs/NATIVE_CODEGEN_PLAN_2026-12-09.md`): đọc stylesheet, khớp selector với phần tử của view,
//! chạy cascade (độ ưu tiên, `!important`, kế thừa, `var()`), rồi đánh giá giá trị (đơn vị, `calc/clamp/min/max`, màu, `color-mix`).
//!
//! Chỉ phân tích tĩnh nên phần phụ thuộc dữ liệu (thuộc tính ràng buộc `aria-pressed="{{ … }}"`, `@disabled(e)`, vị trí dòng của `#foreach`)
//! thành ĐIỀU KIỆN mã Swift đi kèm từng lớp (`Layer::conds`); `swift_style.rs` biến chúng thành biểu thức `cond ? a : b`.
//! Không có trên native và bị bỏ có cảnh báo: `:hover/:focus/:active`, `@keyframes`, `position: relative` có dời chỗ, `transform`, `grid`, `float`, ảnh nền.
//! Viewport giả định: iPhone dọc 390×844pt (dùng cho `vw/vh`, `clamp()`). `@media` theo chiều rộng được tính lại cho từng khoảng
//! giữa các mốc (`Sheet::breaks`): mỗi khoảng ra một bố cục, app chọn theo bề ngang cửa sổ lúc chạy.
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

pub const VIEW_W: f64 = 390.0;
pub const VIEW_H: f64 = 844.0;

// ───────────── cấu trúc ─────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Media {
    Always,
    Dark,
    Light,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Decl {
    pub name: String,
    pub value: String,
    pub important: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Comb {
    Desc,
    Child,
    Adj,
    Sibling,
}

#[derive(Clone, Debug, PartialEq)]
pub enum AttrOp {
    Eq,
    Prefix,
    Suffix,
    Contains,
    Word,
    Dash,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AttrSel {
    pub name: String,
    pub op: Option<(AttrOp, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pseudo {
    FirstChild,
    LastChild,
    OnlyChild,
    /// `an+b`
    Nth(i32, i32),
    NthLast(i32, i32),
    Empty,
    Disabled,
    Enabled,
    Root,
    Not(Vec<Compound>),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compound {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub attrs: Vec<AttrSel>,
    pub pseudos: Vec<Pseudo>,
    /// chứa pseudo không có trên native (`:hover`…): không bao giờ khớp
    pub never: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Selector {
    /// `parts[i].0` nối phần i với phần i-1 (phần 0 bỏ qua)
    pub parts: Vec<(Comb, Compound)>,
    pub pseudo_el: Option<String>,
    pub spec: (u32, u32, u32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rule {
    pub selectors: Vec<Selector>,
    pub decls: Vec<Decl>,
    pub media: Media,
    pub order: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Sheet {
    pub rules: Vec<Rule>,
    /// Bề rộng (px) nơi một `@media (min/max-width)` bắt đầu hoặc thôi áp dụng.
    pub breaks: BTreeSet<u32>,
}

/// Cảnh báo (không trùng) gom trong lúc dịch.
#[derive(Default)]
pub struct Warns(RefCell<BTreeSet<String>>);

impl Warns {
    pub fn add(&self, m: impl Into<String>) {
        self.0.borrow_mut().insert(m.into());
    }
    pub fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.borrow_mut()).into_iter().collect()
    }
}

// ───────────── đọc stylesheet ─────────────

fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let b = css.as_bytes();
    let (mut i, mut quote) = (0, 0u8);
    while i < b.len() {
        if quote != 0 {
            out.push(b[i] as char);
            if b[i] == b'\\' && i + 1 < b.len() {
                i += 1;
                out.push(b[i] as char);
            } else if b[i] == quote {
                quote = 0;
            }
            i += 1;
        } else if b[i] == b'"' || b[i] == b'\'' {
            quote = b[i];
            out.push(b[i] as char);
            i += 1;
        } else if b[i] == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i += 2;
        } else {
            out.push(b[i] as char);
            i += 1;
        }
    }
    // ký tự đa byte: dựng lại theo chars để không vỡ UTF-8
    if css.is_ascii() { out } else { strip_comments_unicode(css) }
}

fn strip_comments_unicode(css: &str) -> String {
    let c: Vec<char> = css.chars().collect();
    let mut out = String::new();
    let (mut i, mut quote) = (0, None::<char>);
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
                i += 1;
            }
            None if c[i] == '"' || c[i] == '\'' => {
                quote = Some(c[i]);
                out.push(c[i]);
                i += 1;
            }
            None if c[i] == '/' && c.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < c.len() && !(c[i] == '*' && c[i + 1] == '/') {
                    i += 1;
                }
                i += 2;
            }
            None => {
                out.push(c[i]);
                i += 1;
            }
        }
    }
    out
}

/// Tìm `target` ở mức ngoài cùng (không trong nháy/ngoặc), trả vị trí byte.
fn find_top(s: &str, target: char) -> Option<usize> {
    let (mut depth, mut quote) = (0i32, None::<char>);
    for (i, ch) in s.char_indices() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                c if c == target && depth == 0 => return Some(i),
                _ => {}
            },
        }
    }
    None
}

fn split_top(s: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(i) = find_top(rest, sep) {
        out.push(rest[..i].to_string());
        rest = &rest[i + sep.len_utf8()..];
    }
    out.push(rest.to_string());
    out
}

/// Khối `{ … }` bắt đầu ở `s[open]`; trả (nội dung, vị trí sau `}`).
fn block(s: &str, open: usize) -> (&str, usize) {
    let (mut depth, mut quote) = (0i32, None::<char>);
    for (i, ch) in s[open..].char_indices() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return (&s[open + 1..open + i], open + i + 1);
                    }
                }
                _ => {}
            },
        }
    }
    (&s[open + 1..], s.len())
}

pub fn parse_decls(body: &str) -> Vec<Decl> {
    let mut out = Vec::new();
    for item in split_top(body, ';') {
        let Some(c) = find_top(&item, ':') else { continue };
        let name = item[..c].trim().to_string();
        let mut value = item[c + 1..].trim().to_string();
        if name.is_empty() || value.is_empty() {
            continue;
        }
        let mut important = false;
        if let Some(p) = value.to_ascii_lowercase().rfind("!important") {
            value = value[..p].trim().to_string();
            important = true;
        }
        let name = if name.starts_with("--") { name } else { name.to_ascii_lowercase() };
        out.push(Decl { name, value, important });
    }
    out
}

fn media_of(query: &str, width: f64, breaks: &mut BTreeSet<u32>, warns: &Warns) -> Option<Media> {
    let q = query.trim().to_ascii_lowercase();
    if q.contains("prefers-color-scheme") {
        return Some(if q.contains("dark") { Media::Dark } else { Media::Light });
    }
    // `(saola-native)`: trình duyệt không biết điều kiện này nên bỏ cả khối, chỉ native áp
    if q == "all" || q == "screen" || q == "(saola-native)" || q.is_empty() {
        return Some(Media::Always);
    }
    // app native chạy trên thiết bị cảm ứng: không có hover, con trỏ thô
    if matches!(q.as_str(), "(hover: none)" | "(hover:none)" | "(pointer: coarse)" | "(pointer:coarse)" | "(any-hover: none)" | "(any-hover:none)") {
        return Some(Media::Always);
    }
    if q.contains("print") || q.contains("prefers-reduced-motion") || q.contains("hover: hover") || q.contains("hover:hover") || q.contains("pointer: fine") {
        return None;
    }
    // chiều rộng/cao: đánh giá với viewport giả định
    let mut ok = true;
    let mut known = false;
    for cond in q.split("and") {
        let cond = cond.trim().trim_start_matches("screen").trim().trim_matches(|c| c == '(' || c == ')');
        let Some((k, v)) = cond.split_once(':') else { continue };
        let Some(px) = len_px(v.trim(), 16.0) else { continue };
        let (k, v) = (k.trim(), px);
        match k {
            "min-width" => {
                breaks.insert(v.round() as u32);
                (ok, known) = (ok && width >= v, true)
            }
            "max-width" => {
                breaks.insert(v.round() as u32 + 1);
                (ok, known) = (ok && width <= v, true)
            }
            "min-height" => (ok, known) = (ok && VIEW_H >= v, true),
            "max-height" => (ok, known) = (ok && VIEW_H <= v, true),
            _ => {}
        }
    }
    if known {
        return ok.then_some(Media::Always);
    }
    warns.add(format!("@media ({q}) không đánh giá được: bỏ cả khối"));
    None
}

/// `@import '@saolaui/saola-ui.css'`: CSS web của một thư viện component. Native gọi thẳng component của thư viện
/// (vẽ theo token của nó), nên bỏ qua tệp này là đúng, không phải thiếu sót cần báo.
fn imports_ui_library(rule: &str) -> bool {
    let target = rule.trim_start_matches("@import").trim().trim_start_matches("url(").trim_matches(|c| c == '"' || c == '\'' || c == ')' || c == ' ');
    target.strip_prefix('@').and_then(|t| t.split('/').next()).is_some_and(|name| super::uilib::library(name).is_some())
}

impl Sheet {
    pub fn parse(css: &str, warns: &Warns) -> Sheet {
        Sheet::parse_at(css, VIEW_W, warns)
    }

    /// Như `parse` cho cửa sổ rộng `width` px.
    pub fn parse_at(css: &str, width: f64, warns: &Warns) -> Sheet {
        let mut sheet = Sheet::default();
        sheet.add(&strip_comments(css), Media::Always, width, warns);
        sheet
    }

    fn add(&mut self, css: &str, media: Media, width: f64, warns: &Warns) {
        let mut rest = css.trim_start();
        while !rest.is_empty() {
            let Some(open) = find_top_brace(rest) else {
                // at-rule không có khối (`@import …;`, `@charset`)
                if let Some(semi) = rest.find(';') {
                    if rest.starts_with("@import") && !imports_ui_library(&rest[..semi]) {
                        warns.add("@import trong CSS không được nạp: gộp tệp vào danh sách CSS của dự án");
                    }
                    rest = rest[semi + 1..].trim_start();
                    continue;
                }
                break;
            };
            let head = rest[..open].trim();
            let (inner, end) = block(rest, open);
            if let Some(at) = head.strip_prefix('@') {
                let end_kw = at.find(|c: char| c.is_whitespace() || c == '(').unwrap_or(at.len());
                let (kw, params) = (&at[..end_kw], &at[end_kw..]);
                let params = params.trim();
                match kw.to_ascii_lowercase().as_str() {
                    "media" => {
                        if let Some(m) = media_of(params, width, &mut self.breaks, warns) {
                            // chỉ lồng được một mức scheme; Always trong khối Dark vẫn là Dark
                            self.add(inner, if media == Media::Always { m } else { media }, width, warns);
                        }
                    }
                    "supports" | "layer" => self.add(inner, media, width, warns),
                    "keyframes" | "-webkit-keyframes" => warns.add("@keyframes: hoạt hình không có trên native, bỏ"),
                    "font-face" => warns.add("@font-face: font tuỳ chỉnh chưa được nạp (dùng font hệ thống)"),
                    _ => {}
                }
            } else {
                let decls = parse_decls(inner);
                let mut selectors = Vec::new();
                for text in split_top(head, ',') {
                    match Selector::parse(text.trim(), warns) {
                        Some(s) => selectors.push(s),
                        None => warns.add(format!("selector `{}` không phân tích được: bỏ", text.trim())),
                    }
                }
                if !selectors.is_empty() && !decls.is_empty() {
                    let order = self.rules.len();
                    self.rules.push(Rule { selectors, decls, media, order });
                }
            }
            rest = rest[end..].trim_start();
        }
    }
}

fn find_top_brace(s: &str) -> Option<usize> {
    let (mut depth, mut quote) = (0i32, None::<char>);
    for (i, ch) in s.char_indices() {
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                '{' if depth == 0 => return Some(i),
                ';' if depth == 0 => return None,
                _ => {}
            },
        }
    }
    None
}

// ───────────── selector ─────────────

impl Selector {
    pub fn parse(text: &str, warns: &Warns) -> Option<Selector> {
        let chars: Vec<char> = text.chars().collect();
        let mut i = 0;
        let mut parts: Vec<(Comb, Compound)> = Vec::new();
        let mut pending = Comb::Desc;
        let mut pseudo_el = None;
        let mut spec = (0u32, 0u32, 0u32);
        while i < chars.len() {
            let ws_start = i;
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            if i >= chars.len() {
                break;
            }
            if matches!(chars[i], '>' | '+' | '~') {
                pending = match chars[i] {
                    '>' => Comb::Child,
                    '+' => Comb::Adj,
                    _ => Comb::Sibling,
                };
                i += 1;
                continue;
            }
            if i > ws_start && !parts.is_empty() && matches!(pending, Comb::Desc) {
                pending = Comb::Desc;
            }
            let (c, next, pe) = parse_compound(&chars, i, warns, &mut spec)?;
            i = next;
            if pe.is_some() {
                pseudo_el = pe;
            }
            parts.push((std::mem::replace(&mut pending, Comb::Desc), c));
        }
        if parts.is_empty() {
            return None;
        }
        Some(Selector { parts, pseudo_el, spec })
    }
}

fn ident_end(c: &[char], mut i: usize) -> usize {
    while i < c.len() && (c[i].is_alphanumeric() || matches!(c[i], '-' | '_') || c[i] > '\u{7f}') {
        i += 1;
    }
    i
}

fn parse_compound(c: &[char], mut i: usize, warns: &Warns, spec: &mut (u32, u32, u32)) -> Option<(Compound, usize, Option<String>)> {
    let mut out = Compound::default();
    let mut pseudo_el = None;
    let start = i;
    // thẻ hoặc *
    if i < c.len() && c[i] == '*' {
        i += 1;
    } else if i < c.len() && (c[i].is_alphabetic() || c[i] == '-' || c[i] == '_') {
        let e = ident_end(c, i);
        out.tag = Some(c[i..e].iter().collect::<String>().to_ascii_lowercase());
        spec.2 += 1;
        i = e;
    }
    while i < c.len() && !c[i].is_whitespace() && !matches!(c[i], '>' | '+' | '~' | ',') {
        match c[i] {
            '#' => {
                let e = ident_end(c, i + 1);
                out.id = Some(c[i + 1..e].iter().collect());
                spec.0 += 1;
                i = e;
            }
            '.' => {
                let e = ident_end(c, i + 1);
                out.classes.push(c[i + 1..e].iter().collect());
                spec.1 += 1;
                i = e;
            }
            '[' => {
                let close = c[i..].iter().position(|&x| x == ']')? + i;
                let body: String = c[i + 1..close].iter().collect();
                out.attrs.push(parse_attr(&body)?);
                spec.1 += 1;
                i = close + 1;
            }
            ':' => {
                let double = c.get(i + 1) == Some(&':');
                let s = if double { i + 2 } else { i + 1 };
                let e = ident_end(c, s);
                let name: String = c[s..e].iter().collect::<String>().to_ascii_lowercase();
                i = e;
                let mut arg = None;
                if i < c.len() && c[i] == '(' {
                    let mut depth = 0;
                    let mut j = i;
                    while j < c.len() {
                        if c[j] == '(' {
                            depth += 1;
                        } else if c[j] == ')' {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        j += 1;
                    }
                    arg = Some(c[i + 1..j].iter().collect::<String>());
                    i = j + 1;
                }
                if double || matches!(name.as_str(), "before" | "after" | "placeholder" | "first-line" | "first-letter" | "selection" | "marker") && arg.is_none() && !double {
                    pseudo_el = Some(name);
                    continue;
                }
                match (name.as_str(), arg) {
                    ("first-child", None) => out.pseudos.push(Pseudo::FirstChild),
                    ("last-child", None) => out.pseudos.push(Pseudo::LastChild),
                    ("only-child", None) => out.pseudos.push(Pseudo::OnlyChild),
                    ("empty", None) => out.pseudos.push(Pseudo::Empty),
                    ("disabled", None) => out.pseudos.push(Pseudo::Disabled),
                    ("enabled", None) => out.pseudos.push(Pseudo::Enabled),
                    ("root", None) => out.pseudos.push(Pseudo::Root),
                    ("nth-child", Some(a)) | ("nth-last-child", Some(a)) => {
                        let (x, y) = parse_nth(&a)?;
                        out.pseudos.push(if name == "nth-child" { Pseudo::Nth(x, y) } else { Pseudo::NthLast(x, y) });
                    }
                    ("not", Some(a)) => {
                        let mut inner = Vec::new();
                        for part in a.split(',') {
                            let cs: Vec<char> = part.trim().chars().collect();
                            let mut sp = (0, 0, 0);
                            let (cmp, _, _) = parse_compound(&cs, 0, warns, &mut sp)?;
                            spec.0 += sp.0;
                            spec.1 += sp.1;
                            spec.2 += sp.2;
                            inner.push(cmp);
                        }
                        out.pseudos.push(Pseudo::Not(inner));
                    }
                    ("is" | "where", Some(a)) => {
                        // chỉ nhận dạng một compound đơn giản: nối tiếp vào chính compound này
                        let cs: Vec<char> = a.trim().chars().collect();
                        let mut sp = (0, 0, 0);
                        let (cmp, _, _) = parse_compound(&cs, 0, warns, &mut sp)?;
                        if name == "is" {
                            spec.0 += sp.0;
                            spec.1 += sp.1;
                            spec.2 += sp.2;
                        }
                        if out.tag.is_none() {
                            out.tag = cmp.tag;
                        }
                        out.classes.extend(cmp.classes);
                        out.attrs.extend(cmp.attrs);
                        out.pseudos.extend(cmp.pseudos);
                        out.never |= cmp.never;
                    }
                    (
                        "hover" | "focus" | "focus-visible" | "focus-within" | "active" | "visited" | "link" | "target" | "checked" | "indeterminate" | "valid" | "invalid" | "required"
                        | "read-only" | "placeholder-shown" | "autofill",
                        _,
                    ) => {
                        out.never = true;
                        spec.1 += 1;
                        if matches!(name.as_str(), "hover" | "focus" | "focus-visible" | "focus-within" | "active") {
                            warns.add(format!(":{name}: không có trên native (cảm ứng), bỏ các quy tắc dùng nó"));
                        }
                    }
                    (other, _) => {
                        out.never = true;
                        warns.add(format!(":{other}: chưa hỗ trợ, bỏ các quy tắc dùng nó"));
                    }
                }
                spec.1 += 1;
            }
            _ => return None,
        }
    }
    if i == start {
        return None;
    }
    Some((out, i, pseudo_el))
}

fn parse_attr(body: &str) -> Option<AttrSel> {
    let ops = [("~=", AttrOp::Word), ("|=", AttrOp::Dash), ("^=", AttrOp::Prefix), ("$=", AttrOp::Suffix), ("*=", AttrOp::Contains), ("=", AttrOp::Eq)];
    for (sym, op) in ops {
        if let Some(p) = body.find(sym) {
            let name = body[..p].trim().to_ascii_lowercase();
            let value = body[p + sym.len()..].trim().trim_end_matches(" i").trim().trim_matches(|c| c == '"' || c == '\'').to_string();
            return Some(AttrSel { name, op: Some((op, value)) });
        }
    }
    Some(AttrSel { name: body.trim().to_ascii_lowercase(), op: None })
}

fn parse_nth(a: &str) -> Option<(i32, i32)> {
    let a = a.trim().to_ascii_lowercase().replace(' ', "");
    Some(match a.as_str() {
        "odd" => (2, 1),
        "even" => (2, 0),
        _ => match a.split_once('n') {
            Some((x, y)) => (
                match x {
                    "" | "+" => 1,
                    "-" => -1,
                    v => v.parse().ok()?,
                },
                if y.is_empty() { 0 } else { y.trim_start_matches('+').parse().ok()? },
            ),
            None => (0, a.parse().ok()?),
        },
    })
}

// ───────────── phần tử và khớp selector ─────────────

#[derive(Clone, Debug, PartialEq)]
pub enum AttrVal {
    Static(String),
    /// biểu thức Swift kiểu String
    Dyn(String),
}

/// Phần tử trong cây view, đủ để khớp selector. Thông tin phụ thuộc dữ liệu là mã Swift Bool/String.
#[derive(Clone, Debug, Default)]
pub struct ElemInfo {
    pub tag: String,
    pub id: Option<String>,
    /// (class, điều kiện Swift nếu class bật theo `@class({…})`)
    pub classes: Vec<(String, Option<String>)>,
    pub attrs: Vec<(String, AttrVal)>,
    /// vị trí trong các phần tử anh em (tính từ 0) và tổng
    pub idx: usize,
    pub total: usize,
    /// phần tử lặp của `#foreach`: (mã chỉ số, mã số dòng); khi có, `idx/total` chỉ có nghĩa tương đối
    pub repeat: Option<(String, String)>,
    /// điều kiện Swift khi `@disabled(e)`
    pub disabled: Option<String>,
    /// phần tử rỗng: `Some(true)` chắc chắn, `Some(false)` chắc chắn có con, hoặc điều kiện Swift (foreach rỗng)
    pub empty: Option<EmptyState>,
    pub prev: Option<Rc<ElemInfo>>,
    pub is_root: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum EmptyState {
    Yes,
    No,
    When(String),
}

type Conds = Vec<String>;

fn and(mut a: Conds, b: Conds) -> Conds {
    for c in b {
        if !a.contains(&c) {
            a.push(c);
        }
    }
    a
}

fn swift_lit(s: &str) -> String {
    let esc = s.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{}\"", if super::swift::kt() { esc.replace('$', "\\$") } else { esc })
}

fn match_compound(c: &Compound, n: &ElemInfo) -> Option<Conds> {
    if c.never {
        return None;
    }
    if let Some(t) = &c.tag {
        if *t != n.tag {
            return None;
        }
    }
    if let Some(id) = &c.id {
        if n.id.as_deref() != Some(id) {
            return None;
        }
    }
    let mut conds = Conds::new();
    for cls in &c.classes {
        match n.classes.iter().find(|(k, _)| k == cls) {
            None => return None,
            Some((_, Some(cond))) => conds = and(conds, vec![cond.clone()]),
            Some((_, None)) => {}
        }
    }
    for a in &c.attrs {
        let Some((_, val)) = n.attrs.iter().find(|(k, _)| *k == a.name) else { return None };
        let Some((op, want)) = &a.op else { continue };
        match val {
            AttrVal::Static(v) => {
                let ok = match op {
                    AttrOp::Eq => v == want,
                    AttrOp::Prefix => v.starts_with(want.as_str()),
                    AttrOp::Suffix => v.ends_with(want.as_str()),
                    AttrOp::Contains => v.contains(want.as_str()),
                    AttrOp::Word => v.split_whitespace().any(|w| w == want),
                    AttrOp::Dash => v == want || v.starts_with(&format!("{want}-")),
                };
                if !ok {
                    return None;
                }
            }
            AttrVal::Dyn(code) => {
                let w = swift_lit(want);
                conds = and(
                    conds,
                    vec![match op {
                        AttrOp::Eq => format!("{code} == {w}"),
                        AttrOp::Prefix if super::swift::kt() => format!("{code}.startsWith({w})"),
                        AttrOp::Suffix if super::swift::kt() => format!("{code}.endsWith({w})"),
                        AttrOp::Word if super::swift::kt() => format!("{code}.split(\" \").contains({w})"),
                        AttrOp::Dash if super::swift::kt() => format!("({code} == {w} || {code}.startsWith({}))", swift_lit(&format!("{want}-"))),
                        AttrOp::Prefix => format!("{code}.hasPrefix({w})"),
                        AttrOp::Suffix => format!("{code}.hasSuffix({w})"),
                        AttrOp::Contains => format!("{code}.contains({w})"),
                        AttrOp::Word => format!("{code}.split(separator: \" \").contains({w}[...])"),
                        AttrOp::Dash => format!("({code} == {w} || {code}.hasPrefix({}))", swift_lit(&format!("{want}-"))),
                    }],
                );
            }
        }
    }
    for p in &c.pseudos {
        conds = and(conds, pseudo(p, n)?);
    }
    Some(conds)
}

fn nth_match(a: i32, b: i32, pos1: i64) -> bool {
    // pos1 tính từ 1: tồn tại n ≥ 0 sao cho a*n + b = pos1
    if a == 0 {
        return pos1 == b as i64;
    }
    let d = pos1 - b as i64;
    d % a as i64 == 0 && d / a as i64 >= 0
}

fn pseudo(p: &Pseudo, n: &ElemInfo) -> Option<Conds> {
    let repeat_cond = |idx_is: String| -> Option<Conds> { Some(vec![idx_is]) };
    match p {
        Pseudo::Root => n.is_root.then(Vec::new),
        Pseudo::FirstChild => match &n.repeat {
            Some((i, _)) => repeat_cond(format!("{i} == 0")),
            None => (n.idx == 0).then(Vec::new),
        },
        Pseudo::LastChild => match &n.repeat {
            Some((i, count)) => repeat_cond(format!("{i} == {count} - 1")),
            None => (n.idx + 1 == n.total).then(Vec::new),
        },
        Pseudo::OnlyChild => match &n.repeat {
            Some((_, count)) => repeat_cond(format!("{count} == 1")),
            None => (n.total == 1).then(Vec::new),
        },
        Pseudo::Nth(a, b) | Pseudo::NthLast(a, b) => {
            let last = matches!(p, Pseudo::NthLast(..));
            match &n.repeat {
                Some((i, count)) => {
                    let pos = if last { format!("({count} - {i})") } else { format!("({i} + 1)") };
                    Some(vec![if *a == 0 { format!("{pos} == {b}") } else { format!("({pos} - {b}) % {a} == 0 && ({pos} - {b}) / {a} >= 0") }])
                }
                None => {
                    let pos1 = if last { (n.total - n.idx) as i64 } else { n.idx as i64 + 1 };
                    nth_match(*a, *b, pos1).then(Vec::new)
                }
            }
        }
        Pseudo::Empty => match &n.empty {
            Some(EmptyState::Yes) => Some(vec![]),
            Some(EmptyState::When(c)) => Some(vec![c.clone()]),
            _ => None,
        },
        Pseudo::Disabled => n.disabled.as_ref().map(|c| vec![c.clone()]),
        Pseudo::Enabled => match &n.disabled {
            Some(c) => Some(vec![format!("!({c})")]),
            None => matches!(n.tag.as_str(), "button" | "input" | "select" | "textarea").then(Vec::new),
        },
        Pseudo::Not(list) => {
            // :not(a, b) = không khớp a và không khớp b
            let mut conds = Conds::new();
            for c in list {
                match match_compound(c, n) {
                    None => {}
                    Some(cs) if cs.is_empty() => return None,
                    Some(cs) => conds.push(format!("!({})", cs.join(" && "))),
                }
            }
            Some(conds)
        }
    }
}

/// `chain`: tổ tiên từ gốc tới `node` (không gồm `node`); trả điều kiện nếu khớp.
fn match_from(parts: &[(Comb, Compound)], i: usize, node: &ElemInfo, chain: &[Rc<ElemInfo>]) -> Option<Conds> {
    let mut conds = match_compound(&parts[i].1, node)?;
    if i == 0 {
        return Some(conds);
    }
    match parts[i].0 {
        Comb::Child => {
            let parent = chain.last()?;
            conds = and(conds, match_from(parts, i - 1, parent, &chain[..chain.len() - 1])?);
        }
        Comb::Desc => {
            for k in (0..chain.len()).rev() {
                if let Some(c) = match_from(parts, i - 1, &chain[k], &chain[..k]) {
                    return Some(and(conds, c));
                }
            }
            return None;
        }
        Comb::Adj | Comb::Sibling => {
            if let Some((idx, _)) = &node.repeat {
                // anh em liền trước của một dòng lặp là chính phần tử đó ở dòng trước
                if let Some(c) = match_compound(&parts[i - 1].1, node) {
                    let mut c = and(c, vec![format!("{idx} > 0")]);
                    // các điều kiện theo dòng (vd chỉ số) của vế trước không xác định được: chấp nhận khi vế trước không có điều kiện riêng
                    if i - 1 > 0 {
                        c = and(c, match_from(parts, i - 2, node, chain).unwrap_or_default());
                    }
                    return Some(and(conds, c));
                }
            }
            let prev = node.prev.as_ref()?;
            conds = and(conds, match_from(parts, i - 1, prev, chain)?);
        }
    }
    Some(conds)
}

// ───────────── cascade ─────────────

#[derive(Clone, Debug)]
pub struct Layer {
    pub value: String,
    pub conds: Conds,
    pub media: Media,
    pub key: (bool, (u32, u32, u32), usize),
}

pub type Decls = BTreeMap<String, Vec<Layer>>;

/// Các thuộc tính CSS tự kế thừa.
pub fn inherited(prop: &str) -> bool {
    prop.starts_with("--")
        || matches!(
            prop,
            "color" | "font-size" | "font-weight" | "font-style" | "font-family" | "line-height" | "letter-spacing" | "text-align" | "text-transform" | "text-decoration-line"
                | "white-space" | "list-style-type" | "visibility" | "cursor" | "overflow-wrap" | "word-break" | "text-indent"
        )
}

fn split_values(v: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth, mut quote) = (Vec::new(), String::new(), 0i32, None::<char>);
    for ch in v.chars() {
        match quote {
            Some(q) => {
                cur.push(ch);
                if ch == q {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => {
                    quote = Some(ch);
                    cur.push(ch);
                }
                '(' => {
                    depth += 1;
                    cur.push(ch);
                }
                ')' => {
                    depth -= 1;
                    cur.push(ch);
                }
                c if c.is_whitespace() && depth == 0 => {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                }
                c => cur.push(c),
            },
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn sides(v: &str) -> Option<[String; 4]> {
    let p = split_values(v);
    Some(match p.len() {
        1 => [p[0].clone(), p[0].clone(), p[0].clone(), p[0].clone()],
        2 => [p[0].clone(), p[1].clone(), p[0].clone(), p[1].clone()],
        3 => [p[0].clone(), p[1].clone(), p[2].clone(), p[1].clone()],
        4 => [p[0].clone(), p[1].clone(), p[2].clone(), p[3].clone()],
        _ => return None,
    })
}

fn is_len_token(t: &str) -> bool {
    let t = t.trim();
    t.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '.' || c == '-' || c == '+') || t.starts_with("calc(") || t.starts_with("clamp(") || t.starts_with("min(") || t.starts_with("max(")
        || matches!(t, "thin" | "medium" | "thick")
}

const BORDER_STYLES: &[&str] = &["none", "hidden", "solid", "dashed", "dotted", "double", "groove", "ridge", "inset", "outset"];

/// Triển shorthand thành longhand; thuộc tính khác giữ nguyên.
pub fn expand(name: &str, value: &str) -> Vec<(String, String)> {
    let one = |n: &str, v: &str| vec![(n.to_string(), v.to_string())];
    let sh = |prefix: &str, suffix: &str, v: &str| -> Vec<(String, String)> {
        match sides(v) {
            Some([t, r, b, l]) => vec![(format!("{prefix}-top{suffix}"), t), (format!("{prefix}-right{suffix}"), r), (format!("{prefix}-bottom{suffix}"), b), (format!("{prefix}-left{suffix}"), l)],
            None => one(name, v),
        }
    };
    let lower = value.trim().to_ascii_lowercase();
    if matches!(lower.as_str(), "inherit" | "initial" | "unset" | "revert") && !name.starts_with("--") {
        // áp cho mọi longhand của shorthand: để đơn giản chỉ giữ nguyên tên
        return one(name, &lower);
    }
    match name {
        "inset" => match sides(value) {
            Some([t, r, b, l]) => vec![("top".into(), t), ("right".into(), r), ("bottom".into(), b), ("left".into(), l)],
            None => one(name, value),
        },
        "margin" => sh("margin", "", value),
        "padding" => sh("padding", "", value),
        "margin-inline" | "padding-inline" | "margin-block" | "padding-block" => {
            let base = &name[..name.find('-').unwrap()];
            let p = split_values(value);
            let (a, b) = match p.len() {
                1 => (p[0].clone(), p[0].clone()),
                2 => (p[0].clone(), p[1].clone()),
                _ => return one(name, value),
            };
            if name.ends_with("inline") {
                vec![(format!("{base}-left"), a), (format!("{base}-right"), b)]
            } else {
                vec![(format!("{base}-top"), a), (format!("{base}-bottom"), b)]
            }
        }
        "border-width" => sh("border", "-width", value),
        "border-style" => sh("border", "-style", value),
        "border-color" => sh("border", "-color", value),
        "border-radius" => {
            let first = value.split('/').next().unwrap_or(value);
            match sides(first) {
                Some([tl, tr, br, bl]) => vec![
                    ("border-top-left-radius".into(), tl),
                    ("border-top-right-radius".into(), tr),
                    ("border-bottom-right-radius".into(), br),
                    ("border-bottom-left-radius".into(), bl),
                ],
                None => one(name, value),
            }
        }
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let sidenames: Vec<&str> = if name == "border" { vec!["top", "right", "bottom", "left"] } else { vec![&name[7..]] };
            let (mut w, mut s, mut c) = ("medium".to_string(), "none".to_string(), "currentcolor".to_string());
            let toks = split_values(value);
            let mut explicit_style = false;
            for t in toks {
                if BORDER_STYLES.contains(&t.to_ascii_lowercase().as_str()) {
                    s = t.to_ascii_lowercase();
                    explicit_style = true;
                } else if is_len_token(&t) {
                    w = t;
                } else {
                    c = t;
                }
            }
            let _ = explicit_style;
            if matches!(lower.as_str(), "none" | "0") {
                s = "none".into();
            }
            let mut out = Vec::new();
            for side in sidenames {
                out.push((format!("border-{side}-width"), w.clone()));
                out.push((format!("border-{side}-style"), s.clone()));
                out.push((format!("border-{side}-color"), c.clone()));
            }
            out
        }
        "background" => {
            let mut out = Vec::new();
            let layers = split_values(value);
            // một dải màu đứng riêng là nền của hộp (native vẽ được); ảnh, nhiều lớp thì không
            let single = layers.len() == 1;
            for t in layers {
                if single && linear_gradient(&t).is_some() {
                    out.push(("background-color".to_string(), t));
                } else if t.starts_with("url(") || t.contains("gradient(") {
                    out.push(("background-image".to_string(), t));
                } else if t == "none" || matches!(t.as_str(), "no-repeat" | "repeat" | "center" | "cover" | "contain" | "fixed" | "scroll") || t.starts_with("center/") || t.ends_with('%') && t.contains('/') {
                    // vị trí/kích thước/lặp: không dùng
                } else {
                    out.push(("background-color".to_string(), t));
                }
            }
            if out.is_empty() { one("background-color", "transparent") } else { out }
        }
        "font" => {
            // [style] [weight] size[/line-height] family…
            let mut out = Vec::new();
            let toks = split_values(value);
            let mut i = 0;
            while i < toks.len() {
                let t = toks[i].as_str();
                if matches!(t, "italic" | "oblique") {
                    out.push(("font-style".to_string(), t.to_string()));
                } else if matches!(t, "bold" | "bolder" | "lighter") || (t.len() == 3 && t.parse::<u32>().is_ok_and(|n| n % 100 == 0)) {
                    out.push(("font-weight".to_string(), t.to_string()));
                } else if t == "normal" {
                } else if is_len_token(t) || t.contains('/') {
                    let (size, lh) = t.split_once('/').map(|(a, b)| (a, Some(b))).unwrap_or((t, None));
                    out.push(("font-size".to_string(), size.to_string()));
                    if let Some(lh) = lh {
                        out.push(("line-height".to_string(), lh.to_string()));
                    }
                    out.push(("font-family".to_string(), toks[i + 1..].join(" ")));
                    return out;
                }
                i += 1;
            }
            out
        }
        "flex" => {
            let t = split_values(value);
            let (g, s, b) = match t.as_slice() {
                [x] if x == "none" => ("0", "0", "auto".to_string()),
                [x] if x == "auto" => ("1", "1", "auto".to_string()),
                [x] if x.parse::<f64>().is_ok() => (x.as_str(), "1", "0".to_string()),
                [g, s] if g.parse::<f64>().is_ok() && s.parse::<f64>().is_ok() => (g.as_str(), s.as_str(), "0".to_string()),
                [g, s, b] => (g.as_str(), s.as_str(), b.clone()),
                [g, b] => (g.as_str(), "1", b.clone()),
                _ => return one(name, value),
            };
            vec![("flex-grow".into(), g.into()), ("flex-shrink".into(), s.into()), ("flex-basis".into(), b)]
        }
        "gap" => {
            let p = split_values(value);
            match p.as_slice() {
                [a] => vec![("row-gap".into(), a.clone()), ("column-gap".into(), a.clone())],
                [a, b] => vec![("row-gap".into(), a.clone()), ("column-gap".into(), b.clone())],
                _ => one(name, value),
            }
        }
        "text-decoration" => {
            let line: Vec<&str> = split_values(value).iter().filter_map(|t| matches!(t.as_str(), "underline" | "line-through" | "none" | "overline").then(|| match t.as_str() { "underline" => "underline", "line-through" => "line-through", "overline" => "overline", _ => "none" })).collect();
            vec![("text-decoration-line".into(), if line.is_empty() { "none".into() } else { line.join(" ") })]
        }
        "list-style" => {
            let t = split_values(value);
            let kind = t.iter().find(|x| !matches!(x.as_str(), "inside" | "outside") && !x.starts_with("url(")).cloned().unwrap_or_else(|| "disc".into());
            vec![("list-style-type".into(), kind)]
        }
        "place-items" => {
            let mut p = value.split_whitespace();
            let align = p.next().unwrap_or("");
            vec![("align-items".into(), align.into()), ("justify-items".into(), p.next().unwrap_or(align).into())]
        }
        "overflow" => {
            let p = split_values(value);
            let x = p.first().cloned().unwrap_or_default();
            vec![("overflow-y".into(), p.get(1).cloned().unwrap_or_else(|| x.clone())), ("overflow-x".into(), x)]
        }
        _ => one(name, value),
    }
}

/// Mọi khai báo áp dụng cho `node` (hoặc cho pseudo-element `pseudo_el`), đã triển shorthand và xếp theo cascade.
pub fn collect(sheet: &Sheet, chain: &[Rc<ElemInfo>], node: &ElemInfo, pseudo_el: Option<&str>) -> Decls {
    let mut out: Decls = BTreeMap::new();
    for rule in &sheet.rules {
        // mỗi selector khớp là một lớp riêng: `.a, .x .a` thì `.a` vẫn áp khi `.x` (class động) chưa bật
        for s in &rule.selectors {
            if s.pseudo_el.as_deref() != pseudo_el {
                continue;
            }
            let Some(conds) = match_from(&s.parts, s.parts.len() - 1, node, chain) else { continue };
            for d in &rule.decls {
                let longs = if d.name.starts_with("--") { vec![(d.name.clone(), d.value.clone())] } else { expand(&d.name, &d.value) };
                for (n, v) in longs {
                    out.entry(n).or_default().push(Layer { value: v, conds: conds.clone(), media: rule.media, key: (d.important, s.spec, rule.order) });
                }
            }
        }
    }
    for layers in out.values_mut() {
        layers.sort_by(|a, b| a.key.cmp(&b.key));
    }
    out
}

/// Style đã tính của một phần tử: khai báo riêng + liên kết tới cha (để kế thừa và `var()`).
pub struct Computed {
    pub own: Decls,
    pub parent: Option<Rc<Computed>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scheme {
    Light,
    Dark,
}

impl Computed {
    fn applies(l: &Layer, scheme: Scheme) -> bool {
        match l.media {
            Media::Always => true,
            Media::Dark => scheme == Scheme::Dark,
            Media::Light => scheme == Scheme::Light,
        }
    }

    /// Các lớp còn hiệu lực của `prop` theo thứ tự cascade: lớp không điều kiện xoá mọi lớp trước nó.
    /// Thuộc tính kế thừa mà không có lớp nền thì lấy lớp của cha làm nền.
    pub fn layers(&self, prop: &str, scheme: Scheme) -> Vec<(Conds, String)> {
        let mut out: Vec<(Conds, String)> = Vec::new();
        if let Some(own) = self.own.get(prop) {
            for l in own.iter().filter(|l| Self::applies(l, scheme)) {
                if l.conds.is_empty() {
                    out.clear();
                }
                out.push((l.conds.clone(), l.value.clone()));
            }
        }
        let inherit_base = out.first().is_some_and(|(c, v)| c.is_empty() && v == "inherit");
        let has_base = out.first().is_some_and(|(c, _)| c.is_empty()) && !inherit_base;
        let wants_parent = !has_base && (inherited(prop) || inherit_base);
        if let Some(parent) = &self.parent {
            if wants_parent {
                let mut base = parent.layers(prop, scheme);
                out.retain(|(_, v)| v != "inherit");
                base.extend(out);
                return base;
            }
        }
        out.retain(|(_, v)| v != "inherit" && v != "initial" && v != "unset");
        out
    }

    /// Giá trị không điều kiện (lớp nền) của `prop`.
    pub fn base(&self, prop: &str, scheme: Scheme) -> Option<String> {
        self.layers(prop, scheme).into_iter().find(|(c, _)| c.is_empty()).map(|(_, v)| v).or(None)
    }

    pub fn has_own(&self, prop: &str) -> bool {
        self.own.get(prop).is_some_and(|l| !l.is_empty())
    }

    /// Thay `var(--x, dự phòng)` bằng giá trị thuộc tính tuỳ biến (không điều kiện).
    pub fn resolve_vars(&self, raw: &str, scheme: Scheme) -> Option<String> {
        self.resolve_vars_d(raw, scheme, 0)
    }

    fn resolve_vars_d(&self, raw: &str, scheme: Scheme, depth: u32) -> Option<String> {
        if depth > 8 {
            return None;
        }
        let mut out = String::new();
        let mut rest = raw;
        while let Some(p) = rest.find("var(") {
            out.push_str(&rest[..p]);
            let open = p + 3;
            let mut d = 0;
            let mut end = None;
            for (i, ch) in rest[open..].char_indices() {
                if ch == '(' {
                    d += 1;
                } else if ch == ')' {
                    d -= 1;
                    if d == 0 {
                        end = Some(open + i);
                        break;
                    }
                }
            }
            let end = end?;
            let inner = &rest[open + 1..end];
            let (name, fallback) = match find_top(inner, ',') {
                Some(c) => (inner[..c].trim(), Some(inner[c + 1..].trim())),
                None => (inner.trim(), None),
            };
            let val = self.base(name, scheme).and_then(|v| self.resolve_vars_d(&v, scheme, depth + 1)).or_else(|| fallback.and_then(|f| self.resolve_vars_d(f, scheme, depth + 1)))?;
            out.push_str(&val);
            rest = &rest[end + 1..];
        }
        out.push_str(rest);
        Some(out)
    }
}

// ───────────── giá trị ─────────────

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgba {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

impl Rgba {
    pub fn swift(&self) -> String {
        let (r, g, b) = (self.r.round() as i32, self.g.round() as i32, self.b.round() as i32);
        let ctor = if super::swift::kt() { "sao" } else { "Color.sao" };
        if (self.a - 1.0).abs() < 1e-3 {
            return format!("{ctor}({r}, {g}, {b})");
        }
        let mut a = trim_f(self.a);
        // Kotlin không tự đổi Int sang Double
        if super::swift::kt() && !a.contains('.') {
            a.push_str(".0");
        }
        format!("{ctor}({r}, {g}, {b}, {a})")
    }
}

pub fn trim_f(v: f64) -> String {
    let s = format!("{:.3}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" { "0".into() } else { s.into() }
}

const NAMED: &[(&str, (u8, u8, u8))] = &[
    ("black", (0, 0, 0)),
    ("white", (255, 255, 255)),
    ("red", (255, 0, 0)),
    ("green", (0, 128, 0)),
    ("blue", (0, 0, 255)),
    ("gray", (128, 128, 128)),
    ("grey", (128, 128, 128)),
    ("silver", (192, 192, 192)),
    ("yellow", (255, 255, 0)),
    ("orange", (255, 165, 0)),
    ("purple", (128, 0, 128)),
    ("pink", (255, 192, 203)),
    ("navy", (0, 0, 128)),
    ("teal", (0, 128, 128)),
    ("maroon", (128, 0, 0)),
    ("lime", (0, 255, 0)),
    ("aqua", (0, 255, 255)),
    ("cyan", (0, 255, 255)),
    ("magenta", (255, 0, 255)),
    ("fuchsia", (255, 0, 255)),
    ("olive", (128, 128, 0)),
    ("brown", (165, 42, 42)),
    ("gold", (255, 215, 0)),
    ("crimson", (220, 20, 60)),
    ("tomato", (255, 99, 71)),
    ("coral", (255, 127, 80)),
    ("salmon", (250, 128, 114)),
    ("indigo", (75, 0, 130)),
    ("violet", (238, 130, 238)),
    ("lightgray", (211, 211, 211)),
    ("lightgrey", (211, 211, 211)),
    ("darkgray", (169, 169, 169)),
    ("darkgrey", (169, 169, 169)),
    ("whitesmoke", (245, 245, 245)),
    ("dimgray", (105, 105, 105)),
];

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (f64, f64, f64) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    ((r + m) * 255.0, (g + m) * 255.0, (b + m) * 255.0)
}

fn func_args(s: &str) -> Option<(&str, &str)> {
    let open = s.find('(')?;
    let close = s.rfind(')')?;
    (close > open).then(|| (s[..open].trim(), &s[open + 1..close]))
}

fn channel(t: &str, scale: f64) -> Option<f64> {
    let t = t.trim();
    match t.strip_suffix('%') {
        Some(p) => Some(p.trim().parse::<f64>().ok()? / 100.0 * scale),
        None => t.parse().ok(),
    }
}

/// `linear-gradient(135deg, a 0%, b 60%, c)` → (góc CSS theo độ, [(vị trí 0..1, màu)]). Chỉ hiểu góc `deg`/`to <cạnh>` và vị trí `%`.
pub fn linear_gradient(raw: &str) -> Option<(f64, Vec<(f64, Rgba)>)> {
    let inner = raw.trim().strip_prefix("linear-gradient(")?.strip_suffix(')')?;
    let mut parts = split_top(inner, ',');
    let first = parts.first()?.trim().to_string();
    let angle = match first.strip_suffix("deg") {
        Some(d) => Some(d.trim().parse().ok()?),
        None => match first.as_str() {
            "to top" => Some(0.0),
            "to right" => Some(90.0),
            "to bottom" => Some(180.0),
            "to left" => Some(270.0),
            _ => None,
        },
    };
    if angle.is_some() {
        parts.remove(0);
    }
    let n = parts.len();
    if n < 2 {
        return None;
    }
    let stops = parts.iter().enumerate().map(|(i, p)| {
        let p = p.trim();
        let (c, at) = match p.rsplit_once(' ').and_then(|(c, at)| Some((c, at.strip_suffix('%')?.parse::<f64>().ok()?))) {
            Some((c, at)) => (c, at / 100.0),
            None => (p, i as f64 / (n - 1) as f64),
        };
        Some((at, parse_color(c.trim())?))
    });
    Some((angle.unwrap_or(180.0), stops.collect::<Option<_>>()?))
}

/// `currentcolor` do nơi gọi xử lý (cần màu chữ của phần tử); ở đây trả `None`.
/// Màu đầu tiên của `linear-gradient(…)`: nền đặc thay thế khi native chưa vẽ được dải màu.
pub fn gradient_first_color(raw: &str) -> Option<Rgba> {
    let inner = raw.trim().strip_prefix("linear-gradient(")?.strip_suffix(')')?;
    split_top(inner, ',').iter().find_map(|part| parse_color(part.split_whitespace().next()?))
}

pub fn parse_color(raw: &str) -> Option<Rgba> {
    let t = raw.trim();
    let l = t.to_ascii_lowercase();
    if l == "transparent" {
        return Some(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 });
    }
    if let Some(h) = l.strip_prefix('#') {
        let d: Vec<u8> = h.chars().map(|c| c.to_digit(16).map(|v| v as u8)).collect::<Option<_>>()?;
        let (r, g, b, a) = match d.len() {
            3 => (d[0] * 17, d[1] * 17, d[2] * 17, 255),
            4 => (d[0] * 17, d[1] * 17, d[2] * 17, d[3] * 17),
            6 => (d[0] * 16 + d[1], d[2] * 16 + d[3], d[4] * 16 + d[5], 255),
            8 => (d[0] * 16 + d[1], d[2] * 16 + d[3], d[4] * 16 + d[5], d[6] * 16 + d[7]),
            _ => return None,
        };
        return Some(Rgba { r: r as f64, g: g as f64, b: b as f64, a: a as f64 / 255.0 });
    }
    if let Some((name, args)) = func_args(&l) {
        let norm = args.replace(',', " ").replace('/', " / ");
        let parts: Vec<&str> = norm.split_whitespace().collect();
        let (nums, alpha): (Vec<&str>, Option<&str>) = match parts.iter().position(|p| *p == "/") {
            Some(i) => (parts[..i].to_vec(), parts.get(i + 1).copied()),
            None if parts.len() == 4 => (parts[..3].to_vec(), Some(parts[3])),
            None => (parts.clone(), None),
        };
        let a = alpha.map(|a| channel(a, 1.0)).unwrap_or(Some(1.0))?;
        match name {
            "rgb" | "rgba" if nums.len() == 3 => {
                return Some(Rgba { r: channel(nums[0], 255.0)?, g: channel(nums[1], 255.0)?, b: channel(nums[2], 255.0)?, a });
            }
            "hsl" | "hsla" if nums.len() == 3 => {
                let h: f64 = nums[0].trim_end_matches("deg").parse().ok()?;
                let (r, g, b) = hsl_to_rgb(h, channel(nums[1], 1.0)?, channel(nums[2], 1.0)?);
                return Some(Rgba { r, g, b, a });
            }
            "color-mix" => return color_mix(args),
            _ => return None,
        }
    }
    NAMED.iter().find(|(n, _)| *n == l).map(|(_, (r, g, b))| Rgba { r: *r as f64, g: *g as f64, b: *b as f64, a: 1.0 })
}

/// `color-mix(in srgb, A p%, B q%)` (cả `in oklab/oklch/hsl` xấp xỉ như srgb).
fn color_mix(args: &str) -> Option<Rgba> {
    let parts = split_top(args, ',');
    let mut items = Vec::new();
    for p in parts.iter().skip(1) {
        let toks = split_values(p.trim());
        let (mut color, mut pct) = (None, None);
        for t in toks {
            if let Some(v) = t.strip_suffix('%') {
                pct = v.parse::<f64>().ok().map(|x| x / 100.0);
            } else {
                color = Some(t);
            }
        }
        items.push((parse_color(&color?)?, pct));
    }
    let [(a, pa), (b, pb)] = items[..] else { return None };
    let (pa, pb) = match (pa, pb) {
        (Some(x), Some(y)) => (x, y),
        (Some(x), None) => (x, 1.0 - x),
        (None, Some(y)) => (1.0 - y, y),
        (None, None) => (0.5, 0.5),
    };
    let total = pa + pb;
    let (pa, pb) = (pa / total, pb / total);
    let alpha = a.a * pa + b.a * pb;
    if alpha <= 0.0 {
        return Some(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 });
    }
    // trộn nhân alpha
    let mix = |x: f64, y: f64| (x * a.a * pa + y * b.a * pb) / alpha;
    Some(Rgba { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: alpha })
}

/// `min(<độ dài>, 100%)`: rộng hết chỗ, chặn trên ở độ dài đó. Trả độ dài.
pub fn capped_full(raw: &str, em: f64) -> Option<f64> {
    let inner = raw.trim().strip_prefix("min(")?.strip_suffix(')')?;
    let (a, b) = inner.split_once(',')?;
    match (a.trim(), b.trim()) {
        ("100%", len) | (len, "100%") => len_px(len, em),
        _ => None,
    }
}

/// Độ dài CSS thành điểm. `em` là cỡ chữ của phần tử (cho `em`); `%` không đánh giá được.
pub fn len_px(raw: &str, em: f64) -> Option<f64> {
    let mut p = Math { s: raw.trim().as_bytes(), i: 0, em };
    let v = p.sum()?;
    p.ws();
    (p.i == p.s.len() && !v.pct).then_some(v.n)
}

#[derive(Clone, Copy)]
struct Num {
    n: f64,
    pct: bool,
}

struct Math<'a> {
    s: &'a [u8],
    i: usize,
    em: f64,
}

impl Math<'_> {
    fn ws(&mut self) {
        while self.i < self.s.len() && self.s[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn sum(&mut self) -> Option<Num> {
        let mut acc = self.product()?;
        loop {
            self.ws();
            match self.s.get(self.i) {
                Some(b'+') => {
                    self.i += 1;
                    acc.n += self.product()?.n;
                }
                // `-` là phép trừ chỉ khi đứng riêng giữa hai toán hạng (calc yêu cầu khoảng trắng)
                Some(b'-') if self.s.get(self.i + 1).is_some_and(|c| c.is_ascii_whitespace()) => {
                    self.i += 1;
                    acc.n -= self.product()?.n;
                }
                _ => return Some(acc),
            }
        }
    }

    fn product(&mut self) -> Option<Num> {
        let mut acc = self.atom()?;
        loop {
            self.ws();
            match self.s.get(self.i) {
                Some(b'*') => {
                    self.i += 1;
                    acc.n *= self.atom()?.n;
                }
                Some(b'/') => {
                    self.i += 1;
                    let d = self.atom()?.n;
                    if d == 0.0 {
                        return None;
                    }
                    acc.n /= d;
                }
                _ => return Some(acc),
            }
        }
    }

    fn atom(&mut self) -> Option<Num> {
        self.ws();
        let c = *self.s.get(self.i)?;
        if c == b'(' {
            self.i += 1;
            let v = self.sum()?;
            self.ws();
            (self.s.get(self.i) == Some(&b')')).then(|| self.i += 1)?;
            return Some(v);
        }
        if c.is_ascii_alphabetic() {
            let st = self.i;
            while self.i < self.s.len() && (self.s[self.i].is_ascii_alphabetic() || self.s[self.i] == b'-') {
                self.i += 1;
            }
            let name = std::str::from_utf8(&self.s[st..self.i]).ok()?.to_ascii_lowercase();
            if self.s.get(self.i) != Some(&b'(') {
                return None;
            }
            self.i += 1;
            // `env(safe-area-inset-*, dự_phòng)`: SwiftUI/Compose đã đặt nội dung trong vùng an toàn nên phần lề này là 0
            if name == "env" {
                self.ws();
                let st = self.i;
                while self.i < self.s.len() && (self.s[self.i].is_ascii_alphanumeric() || self.s[self.i] == b'-') {
                    self.i += 1;
                }
                let var = std::str::from_utf8(&self.s[st..self.i]).ok()?.to_string();
                self.ws();
                let fallback = if self.s.get(self.i) == Some(&b',') {
                    self.i += 1;
                    Some(self.sum()?)
                } else {
                    None
                };
                self.ws();
                (self.s.get(self.i) == Some(&b')')).then(|| self.i += 1)?;
                return if var.starts_with("safe-area-inset-") { Some(Num { n: 0.0, pct: false }) } else { fallback };
            }
            let mut args = vec![self.sum()?];
            loop {
                self.ws();
                match self.s.get(self.i) {
                    Some(b',') => {
                        self.i += 1;
                        args.push(self.sum()?);
                    }
                    Some(b')') => {
                        self.i += 1;
                        break;
                    }
                    _ => return None,
                }
            }
            let ns: Vec<f64> = args.iter().map(|a| a.n).collect();
            let v = match (name.as_str(), ns.as_slice()) {
                ("calc", [x]) => *x,
                // % không so được với độ dài: đừng coi `100%` là 100pt
                _ if name != "calc" && args.iter().any(|a| a.pct) => return None,
                ("min", v) if !v.is_empty() => v.iter().cloned().fold(f64::INFINITY, f64::min),
                ("max", v) if !v.is_empty() => v.iter().cloned().fold(f64::NEG_INFINITY, f64::max),
                ("clamp", [lo, v, hi]) => v.min(*hi).max(*lo),
                _ => return None,
            };
            return Some(Num { n: v, pct: false });
        }
        let st = self.i;
        if matches!(c, b'+' | b'-') {
            self.i += 1;
        }
        while self.i < self.s.len() && (self.s[self.i].is_ascii_digit() || self.s[self.i] == b'.') {
            self.i += 1;
        }
        let n: f64 = std::str::from_utf8(&self.s[st..self.i]).ok()?.parse().ok()?;
        let us = self.i;
        while self.i < self.s.len() && (self.s[self.i].is_ascii_alphabetic() || self.s[self.i] == b'%') {
            self.i += 1;
        }
        let unit = std::str::from_utf8(&self.s[us..self.i]).ok()?.to_ascii_lowercase();
        let em = self.em;
        Some(match unit.as_str() {
            "" => Num { n, pct: false },
            "px" | "pt" => Num { n: if unit == "pt" { n * 4.0 / 3.0 } else { n }, pct: false },
            "rem" => Num { n: n * 16.0, pct: false },
            "em" => Num { n: n * em, pct: false },
            "vw" => Num { n: n * VIEW_W / 100.0, pct: false },
            "vh" | "dvh" | "svh" => Num { n: n * VIEW_H / 100.0, pct: false },
            "vmin" => Num { n: n * VIEW_W.min(VIEW_H) / 100.0, pct: false },
            "vmax" => Num { n: n * VIEW_W.max(VIEW_H) / 100.0, pct: false },
            "%" => Num { n, pct: true },
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sheet(css: &str) -> Sheet {
        Sheet::parse(css, &Warns::default())
    }

    fn el(tag: &str, classes: &[&str]) -> ElemInfo {
        ElemInfo { tag: tag.into(), classes: classes.iter().map(|c| (c.to_string(), None)).collect(), total: 1, ..Default::default() }
    }

    fn decls_for(css: &str, chain: &[ElemInfo], node: &ElemInfo) -> Decls {
        let chain: Vec<Rc<ElemInfo>> = chain.iter().cloned().map(Rc::new).collect();
        collect(&sheet(css), &chain, node, None)
    }

    #[test]
    fn importing_a_ui_library_css_is_not_a_missing_file() {
        crate::view::uilib::test_library();
        let w = Warns::default();
        Sheet::parse("@import '@saolaui/saola-ui.css';\n.a { color: red; }", &w);
        assert!(w.take().is_empty());
        Sheet::parse("@import './other.css';", &w);
        assert_eq!(w.take().len(), 1, "a project file is still reported");
    }

    #[test]
    fn units_and_math() {
        assert_eq!(len_px("1.5rem", 16.0), Some(24.0));
        assert_eq!(len_px(".5em", 20.0), Some(10.0));
        assert_eq!(len_px("calc(1rem + 4px)", 16.0), Some(20.0));
        // clamp(1.25rem, 6vw, 3.5rem) trên 390pt: 6vw = 23.4 nằm giữa 20 và 56
        assert!((len_px("clamp(1.25rem, 6vw, 3.5rem)", 16.0).unwrap() - 23.4).abs() < 1e-9);
        assert_eq!(len_px("min(10px, 2rem)", 16.0), Some(10.0));
        assert_eq!(len_px("min(480px, 100%)", 16.0), None);
        assert_eq!(capped_full("min(480px, 100%)", 16.0), Some(480.0));
        assert_eq!(capped_full("min(100%, 30rem)", 16.0), Some(480.0));
        assert_eq!(capped_full("min(10px, 2rem)", 16.0), None);
        assert_eq!(len_px("-4px", 16.0), Some(-4.0));
        assert_eq!(len_px("50%", 16.0), None);
        assert_eq!(len_px("auto", 16.0), None);
        assert_eq!(gradient_first_color("linear-gradient(135deg, #ff6e4a 0%, #e11d48 100%)"), parse_color("#ff6e4a"));
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#1f7a5a").unwrap().swift(), "Color.sao(31, 122, 90)");
        assert_eq!(parse_color("#fff").unwrap().swift(), "Color.sao(255, 255, 255)");
        assert_eq!(parse_color("rgb(0 0 0 / .04)").unwrap().swift(), "Color.sao(0, 0, 0, 0.04)");
        assert_eq!(parse_color("rgba(255, 0, 0, 0.5)").unwrap().a, 0.5);
        assert_eq!(parse_color("hsl(120 100% 50%)").unwrap().g.round(), 255.0);
        // 10% đỏ + 90% trắng
        let m = parse_color("color-mix(in srgb, #b3382c 10%, #fff)").unwrap();
        assert_eq!((m.r.round(), m.g.round(), m.b.round()), (247.0, 235.0, 234.0));
        assert_eq!(parse_color("color-mix(in srgb, red 10%, transparent)").unwrap().a, 0.1);
        assert!(parse_color("currentcolor").is_none());
    }

    #[test]
    fn selectors_specificity_and_order() {
        let css = ".a { color: red } p { color: blue } p.a { color: green } p { color: black }";
        let d = decls_for(css, &[], &el("p", &["a"]));
        let layers = &d["color"];
        assert_eq!(layers.last().unwrap().value, "green");
        // theo độ ưu tiên tăng dần rồi thứ tự nguồn: p, p (đứng sau), .a, p.a
        assert_eq!(layers.iter().map(|l| l.value.as_str()).collect::<Vec<_>>(), vec!["blue", "black", "red", "green"]);
    }

    #[test]
    fn important_beats_specificity() {
        let d = decls_for("p { color: red !important } p.a { color: green }", &[], &el("p", &["a"]));
        assert_eq!(d["color"].last().unwrap().value, "red");
    }

    #[test]
    fn combinators() {
        let css = "ul > li { margin: 1px } ul li b { color: red } li + li { border-top: 1px solid red }";
        let ul = el("ul", &[]);
        let li = ElemInfo { idx: 1, total: 2, prev: Some(Rc::new(el("li", &[]))), ..el("li", &[]) };
        let d = decls_for(css, &[ul.clone()], &li);
        assert!(d.contains_key("margin-top"));
        assert!(d.contains_key("border-top-width"), "li + li");
        let first = el("li", &[]);
        assert!(!decls_for(css, &[ul.clone()], &first).contains_key("border-top-width"));
        let b = el("b", &[]);
        assert!(decls_for(css, &[ul, li], &b).contains_key("color"), "descendant");
    }

    #[test]
    fn repeated_rows_make_sibling_rules_conditional() {
        let li = ElemInfo { repeat: Some(("row.index".into(), "rows.count".into())), ..el("li", &[]) };
        let d = decls_for("li + li { border-top: 1px solid red } li:first-child { padding: 0 }", &[el("ul", &[])], &li);
        assert_eq!(d["border-top-width"][0].conds, vec!["row.index > 0".to_string()]);
        assert_eq!(d["padding-top"][0].conds, vec!["row.index == 0".to_string()]);
    }

    #[test]
    fn dynamic_attribute_becomes_a_condition() {
        let mut b = el("button", &[]);
        b.attrs.push(("aria-pressed".into(), AttrVal::Dyn("saolaText(item.done)".into())));
        let d = decls_for("[aria-pressed=true] { color: grey }", &[], &b);
        assert_eq!(d["color"][0].conds, vec!["saolaText(item.done) == \"true\"".to_string()]);
        // thuộc tính tĩnh khác giá trị thì không khớp
        let mut c = el("button", &[]);
        c.attrs.push(("aria-pressed".into(), AttrVal::Static("false".into())));
        assert!(decls_for("[aria-pressed=true] { color: grey }", &[], &c).is_empty());
    }

    #[test]
    fn hover_and_focus_rules_never_match() {
        let d = decls_for("button:hover { color: red } button { color: blue } input:focus { color: red }", &[], &el("button", &[]));
        assert_eq!(d["color"].len(), 1);
        assert_eq!(d["color"][0].value, "blue");
    }

    #[test]
    fn disabled_pseudo_uses_the_disabled_condition() {
        let mut b = el("button", &[]);
        b.disabled = Some("saolaTruthy(busy)".into());
        let d = decls_for("button:disabled { opacity: .5 } button:not(:disabled) { cursor: pointer }", &[], &b);
        assert_eq!(d["opacity"][0].conds, vec!["saolaTruthy(busy)".to_string()]);
        assert_eq!(d["cursor"][0].conds, vec!["!(saolaTruthy(busy))".to_string()]);
    }

    #[test]
    fn shorthands_expand() {
        let m: BTreeMap<_, _> = expand("margin", "1px 2px").into_iter().collect();
        assert_eq!((m["margin-top"].as_str(), m["margin-right"].as_str(), m["margin-bottom"].as_str(), m["margin-left"].as_str()), ("1px", "2px", "1px", "2px"));
        let b: BTreeMap<_, _> = expand("border", "1px solid var(--line)").into_iter().collect();
        assert_eq!((b["border-top-width"].as_str(), b["border-left-style"].as_str(), b["border-bottom-color"].as_str()), ("1px", "solid", "var(--line)"));
        let f: BTreeMap<_, _> = expand("font", "16px/1.5 system-ui, sans-serif").into_iter().collect();
        assert_eq!((f["font-size"].as_str(), f["line-height"].as_str()), ("16px", "1.5"));
        let w: BTreeMap<_, _> = expand("font", "bold 12px Arial").into_iter().collect();
        assert_eq!((w["font-weight"].as_str(), w["font-size"].as_str()), ("bold", "12px"));
        let fl: BTreeMap<_, _> = expand("flex", "1").into_iter().collect();
        assert_eq!(fl["flex-grow"], "1");
        assert_eq!(expand("border-radius", ".7rem").len(), 4);
        assert_eq!(expand("background", "var(--accent) url(\"x.svg\") center/80% no-repeat").iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), vec!["background-color", "background-image"]);
    }

    #[test]
    fn cascade_layers_inheritance_and_vars() {
        let css = ":root { --c: #112233; color: var(--c) } p { margin: 0 } @media (prefers-color-scheme: dark) { :root { --c: #ffffff } }";
        let root = ElemInfo { is_root: true, ..el("html", &[]) };
        let p = el("p", &[]);
        let sh = sheet(css);
        let root_rc = Rc::new(root.clone());
        let root_c = Rc::new(Computed { own: collect(&sh, &[], &root, None), parent: None });
        let p_c = Computed { own: collect(&sh, &[root_rc], &p, None), parent: Some(root_c) };
        let color = p_c.base("color", Scheme::Light).unwrap();
        assert_eq!(p_c.resolve_vars(&color, Scheme::Light).unwrap(), "#112233");
        assert_eq!(p_c.resolve_vars(&color, Scheme::Dark).unwrap(), "#ffffff");
        assert!(p_c.base("margin-top", Scheme::Light).is_some());
    }

    #[test]
    fn media_queries() {
        let w = Warns::default();
        let s = Sheet::parse("@media (max-width: 600px) { p { color: red } } @media (min-width: 900px) { p { color: blue } } @media print { p { color: green } }", &w);
        assert_eq!(s.rules.len(), 1);
        assert_eq!(s.rules[0].decls[0].value, "red");
    }

    #[test]
    fn touch_media_queries_apply_and_hover_hover_does_not() {
        let w = Warns::default();
        let s = Sheet::parse("@media (hover: none) { p { color: red } } @media (pointer: coarse) { p { color: blue } } @media (hover: hover) { p { color: green } }", &w);
        assert_eq!(s.rules.len(), 2);
        assert!(w.take().is_empty());
    }

    #[test]
    fn saola_native_media_query_applies() {
        let w = Warns::default();
        let s = Sheet::parse("@media (saola-native) { p { color: red } }", &w);
        assert_eq!(s.rules.len(), 1);
    }

    #[test]
    fn width_media_queries_apply_at_that_width() {
        let w = Warns::default();
        let css = "@media (min-width: 760px) { p { color: blue } } @media (max-width: 400px) { p { color: red } }";
        let wide = Sheet::parse_at(css, 800.0, &w);
        assert_eq!(wide.rules[0].decls[0].value, "blue");
        assert_eq!(wide.breaks.into_iter().collect::<Vec<_>>(), [401, 760]);
    }

    #[test]
    fn data_urls_with_semicolons_survive() {
        let s = sheet("a { background: url(\"data:image/svg+xml;utf8,<svg/>\") center/80% no-repeat; color: red }");
        assert_eq!(s.rules[0].decls.len(), 2);
    }

    #[test]
    fn unparsable_things_are_reported_not_fatal() {
        let w = Warns::default();
        let s = Sheet::parse("p:hover { color: red } @keyframes spin { from {a:b} } @import url(x.css); li { color: blue }", &w);
        assert_eq!(s.rules.len(), 2);
        let msgs = w.take().join("|");
        assert!(msgs.contains(":hover") && msgs.contains("@keyframes") && msgs.contains("@import"), "{msgs}");
    }
}
