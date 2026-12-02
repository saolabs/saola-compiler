//! Quét CSS của dự án để biết phần tử nào KHÔNG được chuẩn hoá khoảng trắng một cách "mù".
//!
//! Hai sự thật cần biết, đều là thứ compiler không nhìn thấy trong `.sao`:
//! - **inline-level**: `display: inline | inline-block | inline-flex | inline-grid | inline-table`. Thẻ khối mà bị CSS đổi thành
//!   inline thì khoảng trắng giữa các anh em HIỂN THỊ ra (một khe ~4px); bỏ nó đi làm lệch bố cục.
//! - **giữ khoảng trắng**: `white-space: pre | pre-wrap | pre-line | break-spaces` (và `white-space-collapse: preserve*`). Gộp khoảng
//!   trắng trong text tĩnh ở đó làm hỏng nội dung (mã mẫu, địa chỉ nhiều dòng…).
//!
//! Phân tích BẢO THỦ: chỉ cần selector có thể khớp một phần tử là đánh dấu cho phần tử đó (khớp rộng hơn thực tế),
//! và selector không phân tích được (`*`, `[attr]`, `:is()` đứng một mình…) thì kết luận "không biết" → tắt chuẩn hoá cả dự án.

use std::collections::HashSet;

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct CssFacts {
    pub inline_classes: HashSet<String>,
    pub inline_tags: HashSet<String>,
    pub pre_classes: HashSet<String>,
    pub pre_tags: HashSet<String>,
    /// Selector `#id`: parser chưa nhận thuộc tính `id` nên không phần tử nào khớp; khi hỗ trợ `id` PHẢI tra các tập này.
    pub inline_ids: HashSet<String>,
    pub pre_ids: HashSet<String>,
    /// Có quy tắc inline/pre mà selector không phân tích được → không thể bảo đảm gì.
    pub unresolved_inline: bool,
    pub unresolved_pre: bool,
    /// `html`/`body`/`:root` đặt `white-space: pre*` → mọi nội dung thừa hưởng.
    pub global_pre: bool,
    /// Số quy tắc đã đọc (để báo cáo/gỡ lỗi).
    pub rules: usize,
    /// Đã được cung cấp CSS của dự án. `false` = KHÔNG BIẾT GÌ ⇒ không được chuẩn hoá (mặc định an toàn).
    pub provided: bool,
    /// Vài selector không phân tích được (để người dùng thấy lý do cụ thể).
    pub unresolved_examples: Vec<String>,
}

impl CssFacts {
    /// Dựng từ CSS của dự án. Không có nguồn nào (`&[]`) nghĩa là CHƯA BIẾT, không phải "không có quy tắc nào".
    pub fn from_sources(sources: &[&str]) -> Self {
        let mut f = Self { provided: !sources.is_empty(), ..Self::default() };
        for s in sources {
            f.scan(s);
        }
        f
    }

    /// Khẳng định tường minh rằng dự án không có CSS nào đáng kể (kiểm thử, kiểm chứng ngược). KHÔNG dùng cho sản phẩm.
    pub fn assume_no_css() -> Self {
        Self { provided: true, ..Self::default() }
    }

    /// Có lý do để tắt hẳn chuẩn hoá cho dự án này không.
    pub fn blocks_condensing(&self) -> Option<&'static str> {
        if !self.provided {
            Some("chưa cung cấp CSS của dự án nên không biết thẻ nào bị đổi display/white-space")
        } else if self.global_pre {
            Some("CSS đặt white-space: pre* trên html/body/:root")
        } else if self.unresolved_pre {
            Some("có quy tắc white-space: pre* với selector không phân tích được (vd `*`, `[attr]`)")
        } else if self.unresolved_inline {
            Some("có quy tắc display: inline* với selector không phân tích được (vd `*`, `[attr]`)")
        } else {
            None
        }
    }

    pub fn scan(&mut self, css: &str) {
        let css = strip_comments(css);
        let b = css.as_bytes();
        let mut i = 0;
        self.block(b, &mut i, None);
    }

    /// Đọc các quy tắc trong một khối cho tới `}` hoặc hết. `parent` là compound cuối của quy tắc bao ngoài (CSS lồng nhau).
    fn block(&mut self, b: &[u8], i: &mut usize, parent: Option<&Compound>) {
        loop {
            skip_ws(b, i);
            if *i >= b.len() {
                return;
            }
            if b[*i] == b'}' {
                *i += 1;
                return;
            }
            let start = *i;
            // đọc phần mở đầu tới `{` hoặc `;` (bỏ qua nháy/ngoặc)
            let mut depth = 0i32;
            let mut quote = 0u8;
            while *i < b.len() {
                let c = b[*i];
                if quote != 0 {
                    if c == b'\\' {
                        *i += 1;
                    } else if c == quote {
                        quote = 0;
                    }
                } else if c == b'"' || c == b'\'' {
                    quote = c;
                } else if c == b'(' || c == b'[' {
                    depth += 1;
                } else if c == b')' || c == b']' {
                    depth -= 1;
                } else if depth <= 0 && (c == b'{' || c == b';' || c == b'}') {
                    break;
                }
                *i += 1;
            }
            let prelude = std::str::from_utf8(&b[start..(*i).min(b.len())]).unwrap_or("").trim().to_string();
            if *i >= b.len() {
                return;
            }
            match b[*i] {
                b';' => {
                    *i += 1;
                    // khai báo lẻ nằm trong khối của quy tắc cha (CSS lồng nhau) được xử lý ở `declarations`
                }
                b'}' => {
                    // khai báo cuối cùng không có `;`
                    return;
                }
                _ => {
                    *i += 1; // qua `{`
                    if prelude.starts_with('@') {
                        let name = prelude[1..].split(|c: char| c.is_whitespace() || c == '(').next().unwrap_or("").to_ascii_lowercase();
                        if matches!(name.as_str(), "media" | "supports" | "layer" | "container" | "document" | "scope" | "starting-style") {
                            self.block(b, i, parent);
                        } else {
                            skip_block(b, i);
                        }
                    } else {
                        self.rule(&prelude, b, i, parent);
                    }
                }
            }
        }
    }

    /// Một quy tắc `selector { khai báo… [quy tắc lồng] }`; `*i` đang ngay sau `{`.
    fn rule(&mut self, selector: &str, b: &[u8], i: &mut usize, parent: Option<&Compound>) {
        self.rules += 1;
        let compounds: Vec<Compound> = split_top(selector, ',').iter().map(|s| last_compound(s, parent)).collect();
        // đọc thân: khai báo và quy tắc lồng nhau
        let mut inline = false;
        let mut pre = false;
        loop {
            skip_ws(b, i);
            if *i >= b.len() {
                break;
            }
            if b[*i] == b'}' {
                *i += 1;
                break;
            }
            // đọc tới `;`, `{` hoặc `}` ở cấp 0
            let start = *i;
            let (mut depth, mut quote) = (0i32, 0u8);
            while *i < b.len() {
                let c = b[*i];
                if quote != 0 {
                    if c == b'\\' {
                        *i += 1;
                    } else if c == quote {
                        quote = 0;
                    }
                } else if c == b'"' || c == b'\'' {
                    quote = c;
                } else if c == b'(' || c == b'[' {
                    depth += 1;
                } else if c == b')' || c == b']' {
                    depth -= 1;
                } else if depth <= 0 && matches!(c, b'{' | b';' | b'}') {
                    break;
                }
                *i += 1;
            }
            let text = std::str::from_utf8(&b[start..(*i).min(b.len())]).unwrap_or("").trim().to_string();
            if *i >= b.len() {
                break;
            }
            match b[*i] {
                b'{' => {
                    // quy tắc lồng nhau: `&:hover {…}`, `.child {…}`, `@media {…}`
                    *i += 1;
                    if text.starts_with('@') {
                        self.block(b, i, compounds.first());
                    } else {
                        // lấy compound của chính nó (có thể là `&…`) làm ngữ cảnh cho con
                        let first = compounds.first();
                        self.rule(&text, b, i, first);
                    }
                }
                b';' => {
                    *i += 1;
                    classify(&text, &mut inline, &mut pre);
                }
                _ => {
                    classify(&text, &mut inline, &mut pre);
                }
            }
        }
        for (c, raw) in compounds.iter().zip(split_top(selector, ',')) {
            if inline {
                self.mark(c, false, &raw);
            }
            if pre {
                self.mark(c, true, &raw);
            }
        }
    }

    fn mark(&mut self, c: &Compound, pre: bool, raw: &str) {
        if c.pseudo_element {
            return; // chỉ ảnh hưởng phần tử giả (::before…), không phải phần tử thật
        }
        if c.root {
            if pre {
                self.global_pre = true;
            }
            return;
        }
        let (classes, tags, ids, unresolved) = if pre {
            (&mut self.pre_classes, &mut self.pre_tags, &mut self.pre_ids, &mut self.unresolved_pre)
        } else {
            (&mut self.inline_classes, &mut self.inline_tags, &mut self.inline_ids, &mut self.unresolved_inline)
        };
        let mut resolved = false;
        for cl in &c.classes {
            classes.insert(cl.clone());
            resolved = true;
        }
        for t in &c.tags {
            if t != "*" {
                tags.insert(t.clone());
                resolved = true;
            }
        }
        for id in &c.ids {
            ids.insert(id.clone());
            resolved = true;
        }
        if !resolved {
            *unresolved = true;
            if self.unresolved_examples.len() < 6 {
                self.unresolved_examples.push(format!("{}  [{}]", raw.trim(), if pre { "pre" } else { "inline" }));
            }
        }
    }
}

/// Compound cuối của một selector (phần tử bị tác động).
#[derive(Clone, Debug, Default)]
struct Compound {
    /// Hợp các thẻ có thể khớp (`:is(a, b)` cho nhiều thẻ).
    tags: Vec<String>,
    ids: Vec<String>,
    classes: Vec<String>,
    pseudo_element: bool,
    /// `html`, `body`, `:root`.
    root: bool,
}

fn classify(decl: &str, inline: &mut bool, pre: &mut bool) {
    let Some((prop, value)) = decl.split_once(':') else { return };
    let prop = prop.trim().to_ascii_lowercase();
    let value = value.replace("!important", "").trim().to_ascii_lowercase();
    match prop.as_str() {
        "display" => {
            if value.split_whitespace().next().is_some_and(|v| v.starts_with("inline")) {
                *inline = true;
            }
        }
        "white-space" => {
            if value.split_whitespace().next().is_some_and(|v| matches!(v, "pre" | "pre-wrap" | "pre-line" | "break-spaces")) {
                *pre = true;
            }
        }
        "white-space-collapse" => {
            if value.starts_with("preserve") || value == "break-spaces" {
                *pre = true;
            }
        }
        _ => {}
    }
}

fn last_compound(selector: &str, parent: Option<&Compound>) -> Compound {
    let sel = selector.trim();
    // cắt tại combinator cấp 0 cuối cùng (khoảng trắng, >, +, ~)
    let b = sel.as_bytes();
    let (mut depth, mut start) = (0i32, 0usize);
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b' ' | b'\t' | b'\n' | b'>' | b'+' | b'~' if depth == 0 => {
                // bỏ qua khoảng trắng liên tiếp; chỉ cập nhật khi phía sau có nội dung
                let mut j = i;
                while j < b.len() && matches!(b[j], b' ' | b'\t' | b'\n' | b'>' | b'+' | b'~') {
                    j += 1;
                }
                if j < b.len() {
                    start = j;
                }
                i = j;
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    parse_compound(&sel[start..], parent)
}

fn parse_compound(c: &str, parent: Option<&Compound>) -> Compound {
    let mut out = Compound::default();
    let b = c.as_bytes();
    let mut i = 0;
    let ident = |from: usize| -> usize {
        let mut j = from;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'-' || b[j] == b'_' || b[j] >= 0x80 || b[j] == b'\\') {
            j += 1;
        }
        j
    };
    // phần tử đầu: tag, `*`, hoặc `&`
    if i < b.len() && (b[i].is_ascii_alphabetic() || b[i] == b'*') {
        let j = if b[i] == b'*' { i + 1 } else { ident(i) };
        let t = c[i..j].to_ascii_lowercase();
        if t == "html" || t == "body" {
            out.root = true;
        }
        out.tags.push(t);
        i = j;
    } else if i < b.len() && b[i] == b'&' {
        if let Some(p) = parent {
            out = p.clone();
        }
        i += 1;
    }
    while i < b.len() {
        match b[i] {
            b'.' => {
                let j = ident(i + 1);
                out.classes.push(c[i + 1..j].to_string());
                i = j;
            }
            b'#' => {
                let j = ident(i + 1);
                out.ids.push(c[i + 1..j].to_string());
                i = j;
            }
            b'[' => {
                // bỏ qua thuộc tính
                let mut d = 0;
                while i < b.len() {
                    if b[i] == b'[' {
                        d += 1;
                    } else if b[i] == b']' {
                        d -= 1;
                        if d == 0 {
                            i += 1;
                            break;
                        }
                    }
                    i += 1;
                }
            }
            b':' => {
                let pe = b.get(i + 1) == Some(&b':');
                let j = ident(i + if pe { 2 } else { 1 });
                let name = c[i..j].to_ascii_lowercase();
                // pseudo-element cũ viết một dấu hai chấm
                if pe || matches!(name.as_str(), ":before" | ":after" | ":first-line" | ":first-letter") {
                    out.pseudo_element = true;
                }
                if name == ":root" {
                    out.root = true;
                }
                i = j;
                // đối số `( … )`: `:not()`/`:has()` KHÔNG đóng góp; `:is()`/`:where()`/`:matches()` là hợp các lựa chọn
                if i < b.len() && b[i] == b'(' {
                    let open = i;
                    let mut d = 0;
                    while i < b.len() {
                        if b[i] == b'(' {
                            d += 1;
                        } else if b[i] == b')' {
                            d -= 1;
                            if d == 0 {
                                i += 1;
                                break;
                            }
                        }
                        i += 1;
                    }
                    if matches!(name.as_str(), ":is" | ":where" | ":matches" | ":-webkit-any" | ":-moz-any") {
                        let inner = &c[open + 1..i.saturating_sub(1).max(open + 1)];
                        for alt in split_top(inner, ',') {
                            let ac = last_compound(&alt, parent);
                            out.tags.extend(ac.tags);
                            out.classes.extend(ac.classes);
                            out.ids.extend(ac.ids);
                            out.pseudo_element |= ac.pseudo_element;
                        }
                    }
                }
            }
            _ => i += 1,
        }
    }
    out
}

fn split_top(s: &str, sep: char) -> Vec<String> {
    let (mut out, mut cur, mut depth) = (Vec::new(), String::new(), 0i32);
    for ch in s.chars() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
        if ch == sep && depth == 0 {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    out.push(cur);
    out
}

fn skip_ws(b: &[u8], i: &mut usize) {
    while *i < b.len() && b[*i].is_ascii_whitespace() {
        *i += 1;
    }
}

/// Bỏ qua một khối `{ … }` (`*i` ngay sau `{`).
fn skip_block(b: &[u8], i: &mut usize) {
    let (mut depth, mut quote) = (1i32, 0u8);
    while *i < b.len() && depth > 0 {
        let c = b[*i];
        if quote != 0 {
            if c == b'\\' {
                *i += 1;
            } else if c == quote {
                quote = 0;
            }
        } else if c == b'"' || c == b'\'' {
            quote = c;
        } else if c == b'{' {
            depth += 1;
        } else if c == b'}' {
            depth -= 1;
        }
        *i += 1;
    }
}

fn strip_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(a) = rest.find("/*") {
        out.push_str(&rest[..a]);
        match rest[a + 2..].find("*/") {
            Some(e) => rest = &rest[a + 2 + e + 2..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(css: &str) -> CssFacts {
        CssFacts::from_sources(&[css])
    }

    #[test]
    fn inline_and_pre_by_class_and_tag() {
        let f = facts(".nav li { display: inline-block } .menu{display:inline-flex} p.x, .y{white-space:pre-wrap} pre{white-space:pre}");
        assert!(f.inline_tags.contains("li") && f.inline_classes.contains("menu"));
        assert!(f.pre_classes.contains("x") && f.pre_classes.contains("y") && f.pre_tags.contains("pre"));
        assert!(f.blocks_condensing().is_none());
    }

    #[test]
    fn block_and_flex_are_not_flagged() {
        let f = facts(".a{display:block}.b{display:flex}.c{white-space:normal}.d{white-space:nowrap}");
        assert!(f.inline_classes.is_empty() && f.pre_classes.is_empty());
    }

    #[test]
    fn at_rules_are_entered_or_skipped_correctly() {
        let f = facts("@media (min-width: 600px){ .m{display:inline} } @font-face{font-family:x;src:url(a;b)} @keyframes k{from{display:inline}} .z{white-space:pre}");
        assert!(f.inline_classes.contains("m"));
        assert!(!f.inline_classes.contains("from"));
        assert!(f.pre_classes.contains("z"));
    }

    #[test]
    fn native_nesting_uses_the_parent_compound() {
        let f = facts(".card { &:hover { display: inline-block } .title { white-space: pre-line } }");
        assert!(f.inline_classes.contains("card"), "{f:?}");
        assert!(f.pre_classes.contains("title"));
    }

    #[test]
    fn pseudo_elements_do_not_flag_the_element() {
        let f = facts(".a::before{display:inline-block} .b:after{white-space:pre}");
        assert!(f.inline_classes.is_empty() && f.pre_classes.is_empty());
    }

    #[test]
    fn unresolvable_selectors_block_condensing() {
        assert!(facts("*{white-space:pre}").blocks_condensing().is_some());
        assert!(facts("[data-x]{display:inline-block}").blocks_condensing().is_some());
        assert!(facts("body{white-space:pre-wrap}").blocks_condensing().is_some());
        // `:not(.x)` không đóng góp class; `.btn` vẫn được ghi nhận
        let f = facts(".btn:not(.off){display:inline-block}");
        assert!(f.inline_classes.contains("btn") && !f.inline_classes.contains("off"));
    }

    #[test]
    fn is_where_unions_and_ids_are_resolved() {
        let f = facts(".y :is(.a, .b, button) { display: inline-flex } #x{display:inline} .c:where(.d){white-space:pre}");
        assert!(f.inline_classes.contains("a") && f.inline_classes.contains("b") && f.inline_tags.contains("button"));
        assert!(f.inline_ids.contains("x"));
        assert!(f.pre_classes.contains("c") && f.pre_classes.contains("d"));
        assert!(f.blocks_condensing().is_none(), "{f:?}");
        // `:is()` không có gì dùng được thì vẫn là "không biết"
        assert!(facts(":is(*){display:inline}").blocks_condensing().is_some());
    }

    #[test]
    fn no_css_provided_means_unknown_not_safe() {
        assert!(CssFacts::from_sources(&[]).blocks_condensing().is_some());
        assert!(CssFacts::default().blocks_condensing().is_some());
        assert!(CssFacts::assume_no_css().blocks_condensing().is_none());
    }

    #[test]
    fn comments_and_important_are_handled() {
        let f = facts("/* .no{display:inline} */ .yes{display: inline-block !important}");
        assert!(f.inline_classes.contains("yes") && !f.inline_classes.contains("no"));
    }
}
