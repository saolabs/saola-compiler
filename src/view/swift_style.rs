//! Style đã tính (`style.rs`) → bố cục và modifier SwiftUI (N3). Mô hình:
//!
//! - **Bố cục**: `display:flex` (row/column, `gap`, `align-items`, `justify-content`, `flex`) và khối thường → `HStack`/`VStack`; khối con
//!   không có `width` tự giãn hết chiều ngang như CSS (`frame(maxWidth:.infinity)`); margin liền kề giữa anh em khối được gộp như CSS.
//! - **Hộp** (trong ra ngoài): `padding` → `frame` → nền → viền → clip → bóng → `opacity` → margin. Giả định `box-sizing: border-box`
//!   nếu CSS khai (mặc định CSS là content-box: cộng thêm padding và viền vào `width/height`).
//! - **Chữ**: kế thừa theo môi trường SwiftUI nên chỉ đặt modifier ở phần tử TỰ khai thuộc tính; `font-size/weight/family` gộp thành một `.font`.
//! - **Điều kiện động** (`:disabled`, `[aria-pressed=…]`, `li + li` trong `#foreach`…) thành `cond ? giá_trị : giá_trị_nền`, theo đúng thứ tự cascade.
//! - **Tối/sáng**: tính hai lần (light, dark); khác nhau ở màu thì ra `Color.sao(light:dark:)`.
use super::fonts::FontFamily;
use super::style::*;
use std::rc::Rc;
use std::sync::Arc;
use super::swift::kt;

pub struct StyleNode {
    pub info: Rc<ElemInfo>,
    pub comp: Rc<Computed>,
}

pub struct Styler {
    pub sheet: Sheet,
    pub warns: Warns,
    pub has_user_css: bool,
    /// số quy tắc của CSS mặc định; quy tắc có `order` ≥ số này là của dự án
    ua_count: usize,
}

/// CSS mặc định của trình duyệt (phần có nghĩa cho native). `body` có lề 8px như web.
const UA: &str = "
html, body, div, section, header, footer, main, nav, article, aside, form, fieldset, p, h1, h2, h3, h4, h5, h6, ul, ol, li, legend { display: block }
body { margin: 8px }
h1 { font-size: 2em; margin: .67em 0; font-weight: bold }
h2 { font-size: 1.5em; margin: .83em 0; font-weight: bold }
h3 { font-size: 1.17em; margin: 1em 0; font-weight: bold }
h4 { margin: 1.33em 0; font-weight: bold }
h5 { font-size: .83em; margin: 1.67em 0; font-weight: bold }
h6 { font-size: .67em; margin: 2.33em 0; font-weight: bold }
p, ul, ol, fieldset { margin: 1em 0 }
ul { list-style-type: disc; padding-left: 40px }
ol { list-style-type: decimal; padding-left: 40px }
ul ul, ol ul, ul ol, ol ol { margin: 0 }
li { list-style-type: inherit }
button, input, select, textarea { display: inline-block }
strong, b { font-weight: bold }
em, i { font-style: italic }
small { font-size: .83em }
code, kbd, samp, pre { font-family: monospace }
legend { font-weight: bold }
label { font-weight: 600; font-size: .9em }
fieldset { border: 0; padding: 0; margin: 0 }
";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flow {
    Block,
    Row,
    Col,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
    Baseline,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Justify {
    Start,
    Center,
    End,
    Between,
    Around,
}

/// Điều cha cho biết về cách bày con.
#[derive(Clone, Copy)]
pub struct Parent {
    pub flow: Flow,
    /// cha ép con giãn theo trục ngang (khối hoặc cột có `align-items: stretch`)
    pub stretch: bool,
    /// con `position: absolute` đang được đặt vào lớp phủ của cha (xem `Emit::floats`)
    pub overlay: bool,
}

pub struct Look {
    /// `overflow: auto|scroll` hoặc `overflow-x` (không tính `overflow-y`): nội dung không xuống dòng được thì cuộn ngang
    pub scroll_x: bool,
    /// Khối giãn (`flex: 1`) trong cột có `overflow(-y): auto|scroll`: vùng cuộn dọc
    pub scroll_y: bool,
    /// biểu thức Swift Bool: ẩn phần tử (`display: none`)
    pub hidden: Option<String>,
    pub flow: Flow,
    pub gap: f64,
    pub cross: Align,
    pub justify: Justify,
    /// modifier chữ (môi trường) do phần tử tự khai
    pub text: Vec<String>,
    /// modifier hộp theo thứ tự trong→ngoài
    pub boxed: Vec<String>,
    /// margin và căn giữa `margin: auto`: luôn ngoài cùng (ngoài cả `Button`)
    pub outer: Vec<String>,
    pub margin_top: f64,
    pub margin_bottom: f64,
    /// có khai báo riêng của dự án (không tính CSS mặc định): quyết định có bỏ kiểu mặc định của nút/ô nhập
    pub styled: bool,
    pub grow: bool,
    pub marker: Option<String>,
    /// lời gọi theo `position`: `saolaFixed(…)`/`SaolaFixed(…)` (ra khỏi luồng, neo theo mép màn hình) hoặc `saolaSticky(…)`
    pub fixed: Option<String>,
    /// `display: grid` với `grid-template-columns` biết được: các `GridItem` của `LazyVGrid`
    pub grid: Option<Vec<String>>,
    /// `flex-wrap: wrap` của hàng: khoảng cách giữa các dòng (`row-gap`); chỉ Compose (`SaolaFlexRow`) xuống dòng được
    pub wrap: Option<f64>,
}

impl Look {
    pub fn block() -> Look {
        Look { scroll_x: false, scroll_y: false, hidden: None, flow: Flow::Block, gap: 0.0, cross: Align::Stretch, justify: Justify::Start, text: vec![], boxed: vec![], outer: vec![], margin_top: 0.0, margin_bottom: 0.0, styled: false, grow: false, marker: None, fixed: None, grid: None, wrap: None }
    }

    pub fn row() -> Look {
        Look { flow: Flow::Row, cross: Align::Center, ..Look::block() }
    }

    /// Chỉ phần bố cục (không modifier): để dựng ngăn xếp con trong một hộp đã mang modifier.
    pub fn clone_layout(&self) -> Look {
        Look { flow: self.flow, gap: self.gap, cross: self.cross, justify: self.justify, marker: self.marker.clone(), wrap: self.wrap, ..Look::block() }
    }
}

/// Màu chữ mặc định khi chưa có gì (`currentcolor` không có nguồn).
pub(super) fn cur_color() -> &'static str {
    if super::swift::kt() { "LocalContentColor.current" } else { "Color.primary" }
}

/// Số Kotlin kiểu Double (`8` → `8.0`).
pub(super) fn kn(v: f64) -> String {
    let t = trim_f(v);
    if t.contains('.') || t.contains('e') { t } else { format!("{t}.0") }
}

fn num(v: f64) -> String {
    if kt() { kn(v) } else { trim_f(v) }
}

fn zero() -> &'static str {
    if kt() { "0.0" } else { "0" }
}

/// `x.dp` (số) hoặc `(x).dp` (biểu thức).
pub(super) fn dp(x: &str) -> String {
    if x.parse::<f64>().is_ok() { format!("{x}.dp") } else { format!("({x}).dp") }
}

/// Trong suốt tĩnh. Biểu thức có điều kiện (`x ? màu : trong suốt`, vd `[aria-selected]`) không phải: phải giữ lại.
fn is_clear(c: &str) -> bool {
    matches!(c, "Color.sao(0, 0, 0, 0)" | "sao(0, 0, 0, 0.0)")
}

fn kw(s: &str) -> String {
    s.trim().to_ascii_lowercase()
}

impl Styler {
    /// Bề rộng đại diện cho từng khoảng giữa các mốc `@media (min/max-width)` của CSS dự án, hẹp trước.
    /// Không có mốc nào thì chỉ có viewport điện thoại.
    pub fn widths(user: &[&str]) -> Vec<f64> {
        let warns = Warns::default();
        let breaks: std::collections::BTreeSet<u32> = user.iter().flat_map(|css| Sheet::parse(css, &warns).breaks).collect();
        let narrow = breaks.first().map_or(VIEW_W, |b| VIEW_W.min(f64::from(*b) - 1.0));
        std::iter::once(narrow).chain(breaks.iter().map(|b| f64::from(*b))).collect()
    }

    pub fn new(user: &[&str]) -> Styler {
        Styler::at(user, VIEW_W)
    }

    /// Cascade cho cửa sổ rộng `width` px.
    pub fn at(user: &[&str], width: f64) -> Styler {
        let warns = Warns::default();
        let mut sheet = Sheet::parse(UA, &warns);
        let ua_count = sheet.rules.len();
        let mut has_user_css = false;
        for css in user {
            let s = Sheet::parse_at(css, width, &warns);
            has_user_css |= !s.rules.is_empty();
            let base = sheet.rules.len();
            sheet.rules.extend(s.rules.into_iter().map(|mut r| {
                r.order += base;
                r
            }));
        }
        Styler { sheet, warns, has_user_css, ua_count }
    }

    /// Nút gốc `html` và `body`.
    pub fn roots(&self) -> Vec<StyleNode> {
        let html = ElemInfo { tag: "html".into(), is_root: true, total: 1, ..Default::default() };
        let body = ElemInfo { tag: "body".into(), total: 1, ..Default::default() };
        let mut stack: Vec<StyleNode> = Vec::new();
        for info in [html, body] {
            let n = self.node(&stack, info);
            stack.push(n);
        }
        stack
    }

    pub fn node(&self, stack: &[StyleNode], info: ElemInfo) -> StyleNode {
        let chain: Vec<Rc<ElemInfo>> = stack.iter().map(|s| s.info.clone()).collect();
        let own = collect(&self.sheet, &chain, &info, None);
        StyleNode { comp: Rc::new(Computed { own, parent: stack.last().map(|p| p.comp.clone()) }), info: Rc::new(info) }
    }

    /// Style của `::before`/`::after` (con ảo của `n`); `None` nếu không có `content`.
    pub fn pseudo(&self, stack: &[StyleNode], n: &StyleNode, which: &str) -> Option<StyleNode> {
        let mut chain: Vec<Rc<ElemInfo>> = stack.iter().map(|s| s.info.clone()).collect();
        let own = collect(&self.sheet, &chain, &n.info, Some(which));
        chain.push(n.info.clone());
        if !own.contains_key("content") && which != "placeholder" {
            return None;
        }
        let info = ElemInfo { tag: format!("::{which}"), total: 1, ..Default::default() };
        Some(StyleNode { comp: Rc::new(Computed { own, parent: Some(n.comp.clone()) }), info: Rc::new(info) })
    }

    // ───── truy vấn giá trị ─────

    fn font_size_in(&self, c: &Computed, scheme: Scheme) -> f64 {
        let parent = c.parent.as_ref().map(|p| self.font_size_in(p, scheme)).unwrap_or(16.0);
        let Some(raw) = c.base("font-size", scheme) else { return parent };
        let Some(raw) = c.resolve_vars(&raw, scheme) else { return parent };
        match kw(&raw).as_str() {
            "medium" => 16.0,
            "small" => 13.0,
            "x-small" => 10.0,
            "large" => 18.0,
            "x-large" => 24.0,
            "xx-large" => 32.0,
            "smaller" => parent / 1.2,
            "larger" => parent * 1.2,
            r => match r.strip_suffix('%') {
                Some(p) => p.trim().parse::<f64>().map(|p| parent * p / 100.0).unwrap_or(parent),
                None => len_px(r, parent).unwrap_or(parent),
            },
        }
    }

    fn em(&self, n: &StyleNode) -> f64 {
        self.font_size_in(&n.comp, Scheme::Light)
    }

    /// Chuỗi lớp → biểu thức Swift: lớp không điều kiện đặt nền, lớp có điều kiện bọc thành `cond ? v : nền`.
    fn chain(&self, n: &StyleNode, prop: &str, scheme: Scheme, conv: &dyn Fn(&str, Scheme) -> Option<String>, init: Option<&str>) -> Option<String> {
        let mut expr: Option<String> = None;
        for (conds, raw) in n.comp.layers(prop, scheme) {
            let Some(raw) = n.comp.resolve_vars(&raw, scheme) else {
                self.warns.add(format!("CSS: `{prop}` dùng var() không có giá trị: bỏ"));
                continue;
            };
            let Some(val) = conv(&raw, scheme) else {
                self.warns.add(format!("CSS: giá trị `{prop}: {raw}` chưa hỗ trợ: bỏ"));
                continue;
            };
            expr = if conds.is_empty() {
                Some(val)
            } else {
                let base = expr.or_else(|| init.map(str::to_string))?;
                Some(if super::swift::kt() { format!("(if ({}) {val} else {base})", conds.join(" && ")) } else { format!("({} ? {val} : {base})", conds.join(" && ")) })
            };
        }
        expr
    }

    fn color_conv(&self, n: &StyleNode) -> impl Fn(&str, Scheme) -> Option<String> + '_ {
        let node = n.comp.clone();
        let warns = &self.warns;
        move |raw: &str, scheme: Scheme| {
            if let Some(c) = gradient_first_color(raw) {
                warns.add("CSS: nền `linear-gradient` chưa vẽ được trên native: dùng màu đầu tiên");
                return Some(c.swift());
            }
            if kw(raw) == "currentcolor" {
                let own = node.base("color", scheme).and_then(|c| node.resolve_vars(&c, scheme)).and_then(|c| parse_color(&c));
                return Some(own.map(|c| c.swift()).unwrap_or_else(|| cur_color().into()));
            }
            parse_color(raw).map(|c| c.swift())
        }
    }

    /// Nền của hộp: màu, hoặc dải màu nếu có lớp nào là `linear-gradient` (khi đó mọi nhánh cùng một kiểu để ghép được điều kiện).
    fn paint(&self, n: &StyleNode) -> Option<String> {
        let clear = if super::swift::kt() { "Color.Transparent" } else { "Color.clear" };
        let used = std::cell::Cell::new(false);
        let solid = self.color_conv(n);
        let wrap = |c: String| {
            if super::swift::kt() { format!("androidx.compose.ui.graphics.SolidColor({c})") } else { format!("AnyShapeStyle({c})") }
        };
        let conv = |raw: &str, scheme: Scheme| match linear_gradient(raw) {
            Some((angle, stops)) => {
                used.set(true);
                Some(gradient_code(angle, &stops))
            }
            None => solid(raw, scheme).map(wrap),
        };
        // thử trước xem có dải màu không; không thì đi đường màu thường (không đổi đầu ra cũ)
        for scheme in [Scheme::Light, Scheme::Dark] {
            for (_, raw) in n.comp.layers("background-color", scheme) {
                if n.comp.resolve_vars(&raw, scheme).is_some_and(|raw| linear_gradient(&raw).is_some()) {
                    used.set(true);
                }
            }
        }
        if !used.get() {
            return self.color(n, "background-color", Some(clear));
        }
        let init = wrap(clear.to_string());
        let light = self.chain(n, "background-color", Scheme::Light, &conv, Some(&init));
        let dark = self.chain(n, "background-color", Scheme::Dark, &conv, Some(&init));
        match (light, dark) {
            // ponytail: dải màu khác nhau theo sáng/tối chỉ lấy bản sáng; thêm khi có view cần
            (Some(l), Some(d)) if l != d => {
                self.warns.add("CSS: nền dải màu khác nhau giữa sáng và tối: native dùng bản sáng");
                Some(l)
            }
            (l, d) => l.or(d),
        }
    }

    /// Màu, hai chế độ sáng/tối.
    fn color(&self, n: &StyleNode, prop: &str, init: Option<&str>) -> Option<String> {
        let conv = self.color_conv(n);
        let light = self.chain(n, prop, Scheme::Light, &conv, init);
        let dark = self.chain(n, prop, Scheme::Dark, &conv, init);
        match (light, dark) {
            (Some(l), Some(d)) if l != d => Some(if super::swift::kt() { format!("sao(light = {l}, dark = {d})") } else { format!("Color.sao(light: {l}, dark: {d})") }),
            (Some(l), _) => Some(l),
            (None, d) => d,
        }
    }

    fn len(&self, n: &StyleNode, prop: &str, init: Option<&str>) -> Option<String> {
        let em = self.em(n);
        let conv = move |raw: &str, _: Scheme| len_px(raw, em).map(num);
        let light = self.chain(n, prop, Scheme::Light, &conv, init);
        let dark = self.chain(n, prop, Scheme::Dark, &conv, init);
        if light != dark {
            self.warns.add(format!("CSS: `{prop}` khác nhau giữa chế độ sáng/tối: dùng giá trị chế độ sáng"));
        }
        light
    }

    /// Giá trị số không điều kiện (chế độ sáng) của một độ dài.
    fn px(&self, n: &StyleNode, prop: &str) -> Option<f64> {
        let raw = n.comp.base(prop, Scheme::Light)?;
        let raw = n.comp.resolve_vars(&raw, Scheme::Light)?;
        len_px(&raw, self.em(n))
    }

    /// `display: contents` không điều kiện: phần tử không có hộp, con của nó xếp thẳng trong cha.
    pub fn is_contents(&self, n: &StyleNode) -> bool {
        self.word(n, "display").as_deref() == Some("contents")
    }

    /// `order` không điều kiện của con trong flex/grid (mặc định 0).
    pub fn order(&self, n: &StyleNode) -> i64 {
        self.word(n, "order").and_then(|v| v.parse::<i64>().ok()).unwrap_or(0)
    }

    fn word(&self, n: &StyleNode, prop: &str) -> Option<String> {
        let raw = n.comp.base(prop, Scheme::Light)?;
        n.comp.resolve_vars(&raw, Scheme::Light).map(|v| kw(&v))
    }

    /// Hộp không để nội dung tràn ra ngoài (một chiều khác `visible` thì CSS tính cả chiều kia).
    fn clips(&self, n: &StyleNode) -> bool {
        ["overflow-x", "overflow-y"].iter().any(|p| matches!(self.word(n, p).as_deref(), Some("hidden" | "clip" | "auto" | "scroll")))
    }

    /// What CSS says about an inline link's look: its text colour and whether it is underlined; `None` where CSS is silent, so
    /// the platform's own link look stays.
    pub fn link_look(&self, n: &StyleNode) -> (Option<String>, Option<bool>) {
        let color = n.comp.has_own("color").then(|| self.color(n, "color", None)).flatten();
        let underline = n
            .comp
            .has_own("text-decoration-line")
            .then(|| self.word(n, "text-decoration-line").map(|w| w.contains("underline")))
            .flatten();
        (color, underline)
    }

    pub fn color_of(&self, n: &StyleNode) -> Option<String> {
        self.color(n, "color", None)
    }

    /// Màu nền của `body` (hoặc `html`) cho khung hệ thống phủ cả màn hình.
    pub fn page_background(&self, stack: &[StyleNode]) -> Option<String> {
        stack.iter().rev().find_map(|n| self.color(n, "background-color", None).filter(|c| !is_clear(c)))
    }

    // ───── bố cục ─────

    /// `display` còn là inline: được gộp vào đoạn chữ của cha.
    pub(super) fn is_inline(&self, n: &StyleNode) -> bool {
        let (hidden, shown) = self.display(n);
        hidden.is_none() && shown.starts_with("inline")
    }

    pub(super) fn is_block(&self, n: &StyleNode) -> bool {
        self.display(n).1 == "block"
    }

    /// `display: flex|grid` (kể cả `inline-`): mỗi thẻ con thành một khối riêng, dù bản thân nó là thẻ inline.
    pub(super) fn blockifies(&self, n: &StyleNode) -> bool {
        matches!(self.display(n).1.as_str(), "flex" | "inline-flex" | "grid" | "inline-grid")
    }

    fn display(&self, n: &StyleNode) -> (Option<String>, String) {
        // (điều kiện ẩn, giá trị hiển thị khi hiện)
        let mut hidden: Option<String> = None;
        let mut shown = "inline".to_string();
        for (conds, raw) in n.comp.layers("display", Scheme::Light) {
            let v = n.comp.resolve_vars(&raw, Scheme::Light).map(|v| kw(&v)).unwrap_or_default();
            let is_none = v == "none";
            if conds.is_empty() {
                hidden = is_none.then(|| "true".to_string());
                if !is_none {
                    shown = v;
                }
            } else {
                let c = conds.join(" && ");
                hidden = Some(if is_none {
                    match hidden {
                        Some(h) if h == "true" => "true".into(),
                        Some(h) => format!("({c} || {h})"),
                        None => c,
                    }
                } else {
                    match hidden {
                        Some(h) if h == "true" => format!("(!({c}))"),
                        Some(h) => format!("(!({c}) && {h})"),
                        None => "false".into(),
                    }
                });
                if !is_none {
                    shown = v;
                }
            }
        }
        // `transform` đẩy hẳn ra ngoài màn hình (menu trượt, sheet) = đang ẩn; `none` hay giá trị khác = đang hiện
        let mut off: Option<String> = None;
        for (conds, raw) in n.comp.layers("transform", Scheme::Light) {
            let hides = n.comp.resolve_vars(&raw, Scheme::Light).is_some_and(|v| offscreen(&v));
            off = fold_hidden(off, &conds, hides);
        }
        hidden = match (hidden, off.filter(|h| h != "false")) {
            (h, None) => h,
            (None, o) => o,
            (Some(h), Some(o)) if h == "true" || o == "true" => Some("true".into()),
            (Some(h), Some(o)) => Some(format!("({h} || {o})")),
        };
        (hidden.filter(|h| h != "false"), shown)
    }

    /// `stroke-width` của icon (đơn vị viewBox).
    pub fn stroke_width(&self, n: &StyleNode) -> Option<f64> {
        self.px(n, "stroke-width")
    }

    /// `position: fixed` → `.saolaFixed(…)` (Compose: `SaolaFixed(…) { }` bọc ngoài): bên nào có `top/right/bottom/left` thì neo bên
    /// đó, có cả hai bên thì giãn. Class có điều kiện (`{{ inline ? 'a' : 'modal-backdrop' }}`) thì kèm điều kiện (`enabled`).
    /// Phần thứ hai: điều kiện để hộp cao hết màn (`"true"` = luôn).
    fn fixed(&self, n: &StyleNode) -> Option<(String, Option<String>)> {
        let kt = super::swift::kt();
        if self.word(n, "position").as_deref() == Some("sticky") {
            if kt {
                self.warns.add("CSS: position:sticky chưa có trên Android, phần tử cuộn theo trang");
                return None;
            }
            let top = self.edge(n, "top", &[]);
            if top.is_none() {
                self.warns.add("CSS: position:sticky trên native chỉ neo theo `top`, phần tử cuộn theo trang");
            }
            return top.map(|t| (format!("saolaSticky(top: {})", num(t)), None));
        }
        let (mut when, mut rule): (Option<String>, Vec<String>) = (None, vec![]);
        for (conds, raw) in n.comp.layers("position", Scheme::Light) {
            let on = n.comp.resolve_vars(&raw, Scheme::Light).is_some_and(|v| kw(&v) == "fixed");
            when = fold_hidden(when, &conds, on);
            if on {
                rule = conds;
            }
        }
        let when = when.filter(|w| w != "false")?;
        let (t, r, b, l) = (self.edge(n, "top", &rule), self.edge(n, "right", &rule), self.edge(n, "bottom", &rule), self.edge(n, "left", &rule));
        // không khai mép nào: CSS giữ chỗ đứng trong luồng (menu do JS đặt toạ độ)
        if kt && [t, r, b, l].iter().all(Option::is_none) {
            self.warns.add("CSS: position:fixed không có top/right/bottom/left: phần tử nằm trong luồng trên Android");
            return None;
        }
        let (fill_w, fill_h) = (l.is_some() && r.is_some(), t.is_some() && b.is_some());
        let (end, low) = (l.is_none() && r.is_some(), t.is_none() && b.is_some());
        let [t, l, b, r] = [t, l, b, r].map(|v| v.unwrap_or(0.0));
        let call = if kt {
            let enabled = if when == "true" { String::new() } else { format!(", enabled = {when}") };
            format!(
                "SaolaFixed(alignment = Alignment.{}{}, top = {}.dp, start = {}.dp, bottom = {}.dp, end = {}.dp, fillWidth = {fill_w}, fillHeight = {fill_h}{enabled})",
                if low { "Bottom" } else { "Top" }, if end { "End" } else { "Start" }, kn(t), kn(l), kn(b), kn(r),
            )
        } else {
            let enabled = if when == "true" { String::new() } else { format!(", enabled: {when}") };
            format!(
                "saolaFixed(alignment: Alignment(horizontal: {}, vertical: {}), top: {}, leading: {}, bottom: {}, trailing: {}, fillWidth: {fill_w}, fillHeight: {fill_h}{enabled})",
                if end { ".trailing" } else { ".leading" }, if low { ".bottom" } else { ".top" }, num(t), num(l), num(b), num(r),
            )
        };
        Some((call, fill_h.then_some(when)))
    }

    /// Có `position` khác `static`: làm mốc cho con `position: absolute`.
    pub fn positioned(&self, n: &StyleNode) -> bool {
        self.word(n, "position").is_some_and(|p| p != "static")
    }

    /// `position: absolute` neo được: `[top, right, bottom, left]`, ít nhất một mép có và mọi mép đều tính bằng px.
    pub fn absolute(&self, n: &StyleNode) -> Option<[Option<f64>; 4]> {
        if self.word(n, "position").as_deref() != Some("absolute") {
            return None;
        }
        let sides = ["top", "right", "bottom", "left"];
        let relative = |side: &&str| n.comp.base(side, Scheme::Light).and_then(|raw| n.comp.resolve_vars(&raw, Scheme::Light)).is_some_and(|v| v.contains('%'));
        let edges = sides.map(|s| self.edge(n, s, &[]));
        (edges.iter().any(Option::is_some) && !sides.iter().any(|s| relative(s))).then_some(edges)
    }

    /// Lời gọi neo phần tử vào mép hộp cha: modifier SwiftUI, hoặc `Box` bọc ngoài của Compose.
    fn anchored([t, r, b, l]: [Option<f64>; 4]) -> String {
        let (end, low) = (l.is_none() && r.is_some(), t.is_none() && b.is_some());
        let [t, l, b, r] = [t, l, b, r].map(|v| v.unwrap_or(0.0));
        if super::swift::kt() {
            format!(
                "Box(modifier = Modifier.matchParentSize().padding(top = {}.dp, start = {}.dp, bottom = {}.dp, end = {}.dp), contentAlignment = Alignment.{}{})",
                kn(t), kn(l), kn(b), kn(r), if low { "Bottom" } else { "Top" }, if end { "End" } else { "Start" },
            )
        } else {
            format!(
                "padding(EdgeInsets(top: {}, leading: {}, bottom: {}, trailing: {})).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .{}{})",
                num(t), num(l), num(b), num(r), if low { "bottom" } else { "top" }, if end { "Trailing" } else { "Leading" },
            )
        }
    }

    /// `top/right/bottom/left` (px) của phần tử neo: giá trị nền hoặc của chính quy tắc `rule` khai `position`; `auto` = không có.
    fn edge(&self, n: &StyleNode, side: &str, rule: &[String]) -> Option<f64> {
        let raw = n.comp.layers(side, Scheme::Light).into_iter().rev().find(|(c, _)| c.is_empty() || c == rule)?.1;
        let raw = n.comp.resolve_vars(&raw, Scheme::Light)?;
        (raw.trim() != "auto").then(|| len_px(&raw, self.em(n)).unwrap_or_else(|| first_px(&raw)))
    }

    pub fn look(&self, n: &StyleNode, parent: Parent, prev_margin_bottom: Option<f64>, tag: &str) -> Look {
        let (hidden, display) = self.display(n);
        let flex = display.contains("flex");
        // `flex-direction` chỉ có ở quy tắc có điều kiện thì đi cùng `display: flex` của chính quy tắc đó (xem `display`)
        let direction = self.word(n, "flex-direction").or_else(|| {
            n.comp.layers("flex-direction", Scheme::Light).last().and_then(|(_, raw)| n.comp.resolve_vars(&raw, Scheme::Light).map(|v| kw(&v)))
        });
        let flow = if flex {
            match direction.as_deref() {
                Some("column") | Some("column-reverse") => Flow::Col,
                _ => Flow::Row,
            }
        } else if tag == "tr" && self.word(n, "display").is_none() {
            // a table row's cells sit side by side (`display: table-row`)
            Flow::Row
        } else {
            Flow::Block
        };
        let col_gap = self.px(n, "column-gap").unwrap_or(0.0);
        // `display: grid; place-items: center` (hộp icon, avatar): một cột căn giữa cả hai chiều
        let centering = display.contains("grid") && !flex && self.word(n, "grid-template-columns").is_none()
            && self.word(n, "align-items").as_deref() == Some("center") && self.word(n, "justify-items").as_deref() == Some("center");
        let flow = if centering { Flow::Col } else { flow };
        let grid = if display.contains("grid") && flow == Flow::Block {
            let raw = self.word(n, "grid-template-columns");
            let cols = if super::swift::kt() { raw.as_deref().and_then(|r| compose_grid(r, col_gap)) } else { raw.as_deref().and_then(|r| grid_columns(r, col_gap)) };
            if cols.is_none() {
                self.warns.add("CSS: display:grid cần grid-template-columns dạng repeat(N, …) hoặc danh sách cột, nếu không dùng khối xếp dọc");
            }
            cols
        } else {
            None
        };
        // Compose: lưới một cột (`compose_grid` trả rỗng) là cột xếp dọc, vẫn giữ `gap` giữa các ô
        let grid = grid.filter(|g| !g.is_empty());
        let flow = if grid.is_some() || (super::swift::kt() && display.contains("grid") && flow == Flow::Block) { Flow::Col } else { flow };
        let gap_prop = if flow == Flow::Row { "column-gap" } else { "row-gap" };
        let gap = if flow == Flow::Block { 0.0 } else { self.px(n, gap_prop).unwrap_or(0.0) };
        // `align-items`/`justify-content` chỉ lấy lớp nền: giá trị theo điều kiện (`.a .b { … }` dưới class có `{{ }}`) bị bỏ, nên nói ra
        for prop in ["align-items", "justify-content", "flex-direction", "flex-wrap"] {
            if n.comp.layers(prop, Scheme::Light).iter().any(|(c, _)| !c.is_empty()) {
                self.warns.add(format!("CSS: {prop} theo điều kiện (class động, :state, selector phụ thuộc cha) chưa hỗ trợ, chỉ dùng giá trị nền: tách thành phần tử/khối #if riêng với class tĩnh"));
            }
        }
        let cross = match self.word(n, "align-items").as_deref() {
            Some("center") => Align::Center,
            Some("flex-start") | Some("start") | Some("self-start") => Align::Start,
            Some("flex-end") | Some("end") | Some("self-end") => Align::End,
            Some("baseline") => Align::Baseline,
            _ => Align::Stretch,
        };
        let justify_of = |v: Option<&str>| match v {
            Some("center") => Justify::Center,
            Some("flex-end") | Some("end") => Justify::End,
            Some("space-between") => Justify::Between,
            Some("space-around") | Some("space-evenly") => Justify::Around,
            _ => Justify::Start,
        };
        let justify = justify_of(self.word(n, "justify-content").or_else(|| centering.then(|| "center".into())).as_deref());
        let anchor = if parent.overlay { self.absolute(n) } else { None };
        let (fixed, fixed_tall) = match anchor {
            Some(edges) => (Some(Self::anchored(edges)), None),
            None => self.fixed(n).map_or((None, None), |(call, tall)| (Some(call), tall)),
        };
        // có cả hai mép đối nhau: hộp giãn theo trục đó, nền giãn theo
        let (span_x, span_y) = anchor.map_or((false, false), |[t, r, b, l]| (l.is_some() && r.is_some(), t.is_some() && b.is_some()));
        // lớp phủ có class theo điều kiện (nền hộp thoại): `justify-content` đi cùng quy tắc đó. SwiftUI canh bằng khung phủ màn
        // chứ không bằng `Spacer`, vì `Spacer` chia bớt bề ngang của hộp có `max-width`
        let overlay = fixed_tall.as_ref().filter(|w| *w != "true" && justify == Justify::Start).and_then(|_| {
            n.comp.layers("justify-content", Scheme::Light).last().and_then(|(_, raw)| n.comp.resolve_vars(raw, Scheme::Light)).map(|v| justify_of(Some(&kw(&v))))
        });
        let justify = overlay.filter(|_| kt()).unwrap_or(justify);
        let wrap = if flow == Flow::Row && self.word(n, "flex-wrap").is_some_and(|w| w == "wrap") {
            Some(self.px(n, "row-gap").unwrap_or(0.0))
        } else {
            None
        };

        let grow_by = self.word(n, "flex-grow").and_then(|g| g.parse::<f64>().ok()).filter(|g| *g > 0.0).unwrap_or(0.0);
        let grow = grow_by > 0.0;
        // `static` và `relative` không khai mép nào thì phần tử không dời chỗ; `absolute` có cảnh báo riêng
        let placed = fixed.is_some() || match self.word(n, "position").as_deref() {
            Some("static" | "absolute") => true,
            Some("relative") => ["top", "right", "bottom", "left"].iter().all(|s| self.edge(n, s, &[]).is_none_or(|v| v == 0.0)),
            _ => false,
        };
        let own_decls: Vec<&String> = n.comp.own.keys().filter(|k| !placed || *k != "position").collect();
        self.warn_unsupported(&own_decls);
        if fixed.is_none() && self.word(n, "position").as_deref() == Some("absolute") {
            self.warns.add("CSS: position:absolute trên native cần cha trực tiếp là khối có `position` và mép top/right/bottom/left tính bằng px, nếu không phần tử nằm trong luồng");
        }

        let styled = n.info.tag == tag && self.has_user_css && n.comp.own.keys().any(|k| !k.starts_with("--"))
            && n.comp.own.values().flatten().any(|l| l.key.2 >= self.ua_count);

        // ───── margin / padding ─────
        let m = |side: &str| self.px(n, &format!("margin-{side}"));
        let (mt, mr, mb, ml) = (m("top").unwrap_or(0.0), m("right").unwrap_or(0.0), m("bottom").unwrap_or(0.0), m("left").unwrap_or(0.0));
        let margin_auto_x = self.word(n, "margin-left").as_deref() == Some("auto") && self.word(n, "margin-right").as_deref() == Some("auto");
        let collapse = parent.flow == Flow::Block;
        let mt_eff = if collapse && mt > 0.0 { (mt - prev_margin_bottom.unwrap_or(0.0).max(0.0)).max(0.0) } else { mt };
        let side_expr = |prop: &str| self.len(n, prop, Some(zero()));
        let pad = ["top", "left", "bottom", "right"].map(|s| side_expr(&format!("padding-{s}")));
        let pad_static = ["top", "right", "bottom", "left"].map(|s| self.px(n, &format!("padding-{s}")).unwrap_or(0.0));

        let mut boxed: Vec<String> = Vec::new();
        let mut outer: Vec<String> = Vec::new();
        let mut text: Vec<String> = Vec::new();

        // chữ
        self.text_mods(n, &mut text);

        if pad.iter().any(Option::is_some) {
            let g = |i: usize| pad[i].clone().unwrap_or_else(|| zero().into());
            boxed.push(if kt() {
                format!(".padding(top = {}, start = {}, bottom = {}, end = {})", dp(&g(0)), dp(&g(1)), dp(&g(2)), dp(&g(3)))
            } else {
                format!(".padding(EdgeInsets(top: {}, leading: {}, bottom: {}, trailing: {}))", g(0), g(1), g(2), g(3))
            });
        }

        // ───── kích thước ─────
        let border_static = ["top", "right", "bottom", "left"].map(|s| self.border_expr(n, s).and_then(|e| e.parse::<f64>().ok()).unwrap_or(0.0));
        let border_box = self.word(n, "box-sizing").as_deref() == Some("border-box");
        let extra_w = if border_box { 0.0 } else { pad_static[1] + pad_static[3] + border_static[1] + border_static[3] };
        let extra_h = if border_box { 0.0 } else { pad_static[0] + pad_static[2] + border_static[0] + border_static[2] };
        let dim = |prop: &str, extra: f64| -> (Option<f64>, bool) {
            match self.word(n, prop).as_deref() {
                Some(v) if v.ends_with('%') => (None, v == "100%"),
                Some(_) => (self.px(n, prop).map(|x| x + extra), false),
                None => (None, false),
            }
        };
        let (w, w_full) = dim("width", extra_w);
        let (min_w, _) = dim("min-width", extra_w);
        let (max_w, max_w_full) = dim("max-width", extra_w);
        let cap = |prop: &str| self.word(n, prop).and_then(|v| capped_full(&v, self.em(n))).map(|x| x + extra_w);
        let max_w = max_w.or_else(|| cap("max-width"));
        let capped = cap("width");
        let (w_full, max_w) = match capped {
            Some(c) => (true, Some(max_w.map_or(c, |m| m.min(c)))),
            None => (w_full, max_w),
        };
        let (h, h_full) = dim("height", extra_h);
        let (min_h, _) = dim("min-height", extra_h);
        let (max_h, _) = dim("max-height", extra_h);
        // CSS: kích thước dùng = max(min, min(width, max)) — `min-*` luôn thắng `width`/`max-*` (vd width 32 + min-width 48 = 48)
        let used = |v: Option<f64>, lo: Option<f64>, hi: Option<f64>| v.map(|v| lo.map_or(hi.map_or(v, |m| v.min(m)), |l| hi.map_or(v, |m| v.min(m)).max(l)));
        let (w, h) = (used(w, min_w, max_w), used(h, min_h, max_h));
        let max_w = max_w.map(|m| min_w.map_or(m, |l| m.max(l)));
        let max_h = max_h.map(|m| min_h.map_or(m, |l| m.max(l)));
        let block_level = !matches!(display.as_str(), "inline" | "inline-block" | "inline-flex");
        // `inline-flex` trong hàng hay khối ôm nội dung: không có chỗ thừa để canh. `Spacer` lại nở hết bề ngang cha,
        // đẩy các phần tử sau ra ngoài. Trong cột nó giãn theo cột (`align-items: stretch`) nên vẫn cần `Spacer`.
        let hugged = display == "inline-flex" && parent.flow != Flow::Col && w.is_none() && min_w.is_none() && !w_full && !grow;
        let justify = if hugged { Justify::Start } else { justify };
        // ô bảng lấp đầy cột (viền, nền liền mạch như `border-collapse`)
        let cell = matches!(tag, "td" | "th");
        // cột không kéo giãn (`align-items: center|flex-start`): con co theo nội dung, `max-width: 100%` chỉ là trần
        let hugs = parent.flow == Flow::Col && !parent.stretch;
        // `width: 47%` trong khối hay cột: phần của bề ngang cha (ô bảng chia theo nội dung)
        let share = self.word(n, "width").and_then(|v| v.strip_suffix('%')?.parse::<f64>().ok()).filter(|p| *p > 0.0 && *p < 100.0 && !cell);
        let share = share.filter(|_| {
            if parent.flow == Flow::Row {
                self.warns.add("CSS: `width` tính bằng % của phần tử trong hàng flex chưa hỗ trợ trên native: bỏ, dùng `flex`");
            }
            parent.flow != Flow::Row
        }).map(|p| p / 100.0);
        let fill_x = cell || span_x || w_full || share.is_some() || max_w_full && w.is_none() && !hugs || (parent.stretch && block_level && w.is_none() && !(parent.flow == Flow::Row)) || (grow && parent.flow == Flow::Row);
        let fill_y = cell || span_y || h_full || (grow && parent.flow == Flow::Col);
        let align = match self.word(n, "text-align").as_deref() {
            Some("center") => ".center",
            Some("right") | Some("end") => ".trailing",
            // cột flex: khung phải căn nội dung theo `align-items`, nếu không cả ngăn xếp nằm sát trái
            _ if flow == Flow::Col && cross == Align::Center => ".center",
            _ if flow == Flow::Col && cross == Align::End => ".trailing",
            // hàng flex: khung phải căn nội dung theo `justify-content` (vd badge số `.step-num`)
            _ if flow == Flow::Row && (justify == Justify::Center || overlay == Some(Justify::Center)) => ".center",
            _ if flow == Flow::Row && justify == Justify::End => ".trailing",
            _ => ".leading",
        };
        let _ = align;
        let tf = |v: f64| trim_f(v);
        if kt() {
            let d = |v: f64| format!("{}.dp", kn(v));
            // thứ tự trong→ngoài: fillMax… ở trong, ràng buộc kích thước ở ngoài
            match (w, max_w) {
                (Some(w), _) if min_w.is_none_or(|m| m == w) => boxed.push(format!(".width({})", d(w))),
                (Some(w), _) => boxed.push(format!(".widthIn(min = {}, max = {})", d(min_w.unwrap_or(w)), d(w))),
                (None, mw) => {
                    if let Some(s) = share {
                        boxed.push(format!(".fillMaxWidth({s}f)"));
                    } else if fill_x {
                        boxed.push(".fillMaxWidth()".into());
                    }
                    if min_w.is_some() || mw.is_some() {
                        let args: Vec<String> = [min_w.map(|v| format!("min = {}", d(v))), mw.map(|v| format!("max = {}", d(v)))].into_iter().flatten().collect();
                        boxed.push(format!(".widthIn({})", args.join(", ")));
                    }
                }
            }
            match (h, max_h) {
                (Some(h), _) if min_h.is_none_or(|m| m == h) => boxed.push(format!(".height({})", d(h))),
                (Some(h), _) => boxed.push(format!(".heightIn(min = {}, max = {})", d(min_h.unwrap_or(h)), d(h))),
                (None, mh) => {
                    if fill_y {
                        boxed.push(".fillMaxHeight()".into());
                    }
                    if min_h.is_some() || mh.is_some() {
                        let args: Vec<String> = [min_h.map(|v| format!("min = {}", d(v))), mh.map(|v| format!("max = {}", d(v)))].into_iter().flatten().collect();
                        boxed.push(format!(".heightIn({})", args.join(", ")));
                    }
                }
            }
            // `flex: 1` trong hàng: chia phần còn lại (fillMaxWidth sẽ nuốt hết chiều ngang của anh em)
            // `min-width: 0` / vùng cuộn-cắt: CSS cho co dưới min-content (dòng code dài không được nới cả trang)
            let shrinks = min_w == Some(0.0) || self.clips(n);
            let rigid = self.word(n, "flex-shrink").as_deref() == Some("0");
            if parent.flow == Flow::Row && (grow || shrinks || rigid) {
                if grow {
                    boxed.retain(|m| m != ".fillMaxWidth()");
                }
                let shrinks = if rigid { ", rigid = true" } else if shrinks { ", shrinks = true" } else { "" };
                boxed.push(format!(".saolaFlex({}f{shrinks})", kn(if grow { grow_by } else { 0.0 })));
            }
            if grow && parent.flow == Flow::Col {
                boxed.retain(|m| m != ".fillMaxHeight()");
                let loose = n.comp.parent.as_deref().is_some_and(content_height);
                boxed.push(if loose { ".weight(1f, fill = false)" } else { ".weight(1f)" }.into());
            }
        } else {
        // hộp CSS bề ngang cố định, `overflow: visible`: hàng con tràn ra ngoài thay vì bị ép (SwiftUI sẽ gãy "VI" thành từng chữ)
        let clips = self.clips(n);
        if w.is_some() && flow == Flow::Row && !clips {
            boxed.insert(0, ".fixedSize(horizontal: true, vertical: false)".into());
        }
        // chữ trong ô xuống dòng như web: `SaolaTable` đo chiều cao theo bề ngang cột sẽ cắt thành "…"
        // đoạn văn và tiêu đề không bao giờ bị cắt "…" như web, trừ khi CSS khai chiều cao
        let prose = matches!(tag, "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6") && h.is_none() && max_h.is_none() && !flex;
        if cell || prose && !kt() {
            boxed.insert(0, ".fixedSize(horizontal: false, vertical: true)".into());
        }
        let mut frame: Vec<String> = Vec::new();
        // phần tử ôm nội dung (con của hàng flex…): `max-width` chỉ là trần, `.frame(maxWidth:)` lại giãn ra hết trần
        let ceiling = max_w.filter(|_| w.is_none() && !fill_x);
        match (w, max_w) {
            (Some(w), _) => {
                frame.push(format!("minWidth: {}", tf(min_w.unwrap_or(w))));
                frame.push(format!("maxWidth: {}", tf(w)));
            }
            (None, mw) => {
                if let Some(v) = min_w {
                    frame.push(format!("minWidth: {}", tf(v)));
                } else if clips && (mw.is_some() || fill_x) {
                    // Hộp cuộn/cắt: CSS cho co dưới min-content, không để một dòng `pre` nới cả trang
                    frame.push("minWidth: 0".into());
                }
                match (mw, fill_x) {
                    (Some(v), _) if ceiling.is_none() => frame.push(format!("maxWidth: {}", tf(v))),
                    (None, true) => frame.push("maxWidth: .infinity".into()),
                    _ => {}
                }
            }
        }
        match (h, max_h) {
            (Some(h), _) => {
                frame.push(format!("minHeight: {}", tf(min_h.unwrap_or(h))));
                frame.push(format!("maxHeight: {}", tf(h)));
            }
            (None, mh) => {
                if let Some(v) = min_h {
                    // 100vh/dvh: chiều cao nhìn thấy thật của máy, không phải viewport giả định lúc biên dịch
                    let v = if v == super::style::VIEW_H { "SaolaViewport.height".to_string() } else { tf(v).to_string() };
                    frame.push(format!("minHeight: {v}"));
                }
                match (mh, fill_y) {
                    (Some(v), _) => frame.push(format!("maxHeight: {}", tf(v))),
                    (None, true) => frame.push("maxHeight: .infinity".into()),
                    // neo cả trên lẫn dưới: khung giãn trước khi tô nền, nền mới phủ hết màn
                    _ => match fixed_tall.as_deref() {
                        Some("true") => frame.push("maxHeight: .infinity".into()),
                        Some(when) => frame.push(format!("maxHeight: {when} ? .infinity : nil")),
                        None => {}
                    },
                }
            }
        }
        if !frame.is_empty() {
            let col_top = matches!(flow, Flow::Block | Flow::Col)
                && !matches!(self.word(n, "justify-content").as_deref(), Some("center" | "flex-end" | "end"));
            let frame_align = if (max_h.is_some() || fill_y || col_top) && align == ".leading" {
                ".topLeading"
            } else {
                align
            };
            frame.push(format!("alignment: {frame_align}"));
            boxed.push(format!(".frame({})", frame.join(", ")));
            // CSS `max-height` chỉ là trần: hộp cao theo nội dung (kể cả `overflow: auto`, chỉ cuộn khi vượt trần).
            // `.frame(maxHeight:)` của SwiftUI lại giãn hết chỗ được cho, nên giữ chiều cao tự nhiên kẹp trong [min, max]
            if max_h.is_some() && h.is_none() && !fill_y {
                // trần tính theo màn hình (`88dvh`): không cao hơn phần còn thấy khi bàn phím mở, thân `overflow: auto` cuộn bên trong
                let of_screen = self.word(n, "max-height").is_some_and(|v| v.contains("vh"));
                boxed.push(if of_screen { ".saolaFitHeight()" } else { ".fixedSize(horizontal: false, vertical: true)" }.into());
            }
        }
        if let Some(v) = ceiling {
            boxed.push(format!(".saolaMaxWidth({})", tf(v)));
        }
        }

        // ───── nền, viền, bo góc ─────
        let radii = ["top-left", "top-right", "bottom-right", "bottom-left"].map(|c| self.radius(n, c));
        let shape = self.shape(radii);
        if let Some(bg) = self.paint(n).filter(|c| !is_clear(c)) {
            boxed.push(match (&shape, kt()) {
                (Some(s), true) => format!(".background({bg}, {s})"),
                (Some(s), false) => format!(".background({bg}, in: {s})"),
                (None, _) => format!(".background({bg})"),
            });
        }
        if n.comp.has_own("background-image") {
            self.warns.add("CSS: background-image (ảnh/gradient) chưa hỗ trợ: bỏ");
        }
        self.borders(n, &shape, &mut boxed);
        if self.clips(n) {
            boxed.push(match (&shape, kt()) {
                (Some(s), true) => format!(".clip({s})"),
                (None, true) => ".clipToBounds()".into(),
                (Some(s), false) => format!(".clipShape({s})"),
                (None, false) => ".clipped()".into(),
            });
        }
        if let Some(raw) = n.comp.base("box-shadow", Scheme::Light).and_then(|r| n.comp.resolve_vars(&r, Scheme::Light)) {
            for sh in self.shadows(&raw, n, shape.as_deref()) {
                boxed.push(sh);
            }
        }
        if let Some(o) = self.opacity(n) {
            boxed.push(if kt() { format!(".alpha({})", if o.parse::<f64>().is_ok() { format!("{o}f") } else { format!("({o}).toFloat()") }) } else { format!(".opacity({o})") });
        }

        let (mut dx, mut dy) = self.shift(n);
        // margin ngoài cùng
        let mut mins = [mt_eff, mr, mb, ml];
        if margin_auto_x {
            mins[1] = 0.0;
            mins[3] = 0.0;
        }
        if kt() {
            // Compose văng app khi padding âm. ponytail: chỉ dời phần tử, phần tử sau không được kéo theo như CSS;
            // cần đúng hẳn thì viết một `Modifier.layout` trong saola-native.
            dx += mins[3].min(0.0);
            dy += mins[0].min(0.0);
            mins = mins.map(|v| v.max(0.0));
        }
        if dx != 0.0 || dy != 0.0 {
            outer.push(if kt() { format!(".offset(x = {}.dp, y = {}.dp)", kn(dx), kn(dy)) } else { format!(".offset(x: {}, y: {})", tf(dx), tf(dy)) });
        }
        if mins.iter().any(|v| *v != 0.0) {
            outer.push(if kt() {
                format!(".padding(top = {}.dp, start = {}.dp, bottom = {}.dp, end = {}.dp)", kn(mins[0]), kn(mins[3]), kn(mins[2]), kn(mins[1]))
            } else {
                format!(".padding(EdgeInsets(top: {}, leading: {}, bottom: {}, trailing: {}))", tf(mins[0]), tf(mins[3]), tf(mins[2]), tf(mins[1]))
            });
        }
        if margin_auto_x && (w.is_some() || max_w.is_some()) {
            if kt() {
                outer.push(".wrapContentWidth(Alignment.CenterHorizontally)".into());
                outer.push(".fillMaxWidth()".into());
            } else {
                outer.push(".frame(maxWidth: .infinity)".into());
            }
        }

        if let Some(s) = share.filter(|_| !kt()) {
            boxed.push(match min_w {
                Some(m) => format!(".saolaWidth({s}, min: {})", tf(m)),
                None => format!(".saolaWidth({s})"),
            });
        }

        let marker = self.marker(n);
        // Hộp chỉ khai `overflow-y` không cuộn ngang: nội dung của nó vẫn theo bề ngang hộp, bọc cuộn ngang thì mọi dòng duỗi hết cỡ.
        let scrolls = |o: &Option<String>| matches!(o.as_deref(), Some("auto" | "scroll"));
        let (over_x, over_y) = (self.word(n, "overflow-x"), self.word(n, "overflow-y"));
        let scroll_x = scrolls(&over_x);
        // như CSS: chiều dọc để `visible` cạnh `overflow-x: auto` được tính thành `auto`. Cuộn khi hộp có chiều cao định sẵn:
        // giãn trong cột (`flex: 1`), hoặc `height: 100%` (thanh bên của Scaffold)
        let scroll_y = (grow && parent.flow != Flow::Row || h_full) && (scrolls(&over_y) || scroll_x && over_y.as_deref().is_none_or(|o| o == "visible"));
        Look { scroll_x, scroll_y, hidden, flow, gap, cross, justify, text, boxed, outer, margin_top: mt_eff, margin_bottom: mb, styled, grow, marker, fixed, grid, wrap }
    }

    /// `transform: translate…` tính bằng px: dời phần tử mà không đổi chỗ các phần tử khác. Đẩy ra ngoài màn hình đã thành ẩn/hiện.
    fn shift(&self, n: &StyleNode) -> (f64, f64) {
        let layers: Vec<(bool, String)> = n.comp.layers("transform", Scheme::Light).into_iter()
            .filter_map(|(conds, raw)| n.comp.resolve_vars(&raw, Scheme::Light).map(|v| (conds.is_empty(), kw(&v)))).collect();
        if layers.iter().all(|(_, v)| v == "none") || layers.iter().any(|(_, v)| offscreen(v)) {
            return (0.0, 0.0);
        }
        if let [(true, v)] = layers.as_slice()
            && let Some(by) = px_translate(v)
        {
            return by;
        }
        self.warns.add("CSS: `transform` trên native chỉ nhận translate tính bằng px, không đổi theo trạng thái: bỏ");
        (0.0, 0.0)
    }

    fn marker(&self, n: &StyleNode) -> Option<String> {
        if n.info.tag != "li" {
            return None;
        }
        match self.word(n, "list-style-type").as_deref() {
            Some("disc") => Some("\"•\"".into()),
            Some("circle") => Some("\"◦\"".into()),
            Some("square") => Some("\"▪\"".into()),
            Some("decimal") => Some(match &n.info.repeat {
                Some((i, _)) if kt() => format!("\"${{{i} + 1}}.\""),
                Some((i, _)) => format!("\"\\({i} + 1).\""),
                None => format!("\"{}.\"", n.info.idx + 1),
            }),
            _ => None,
        }
    }

    fn opacity(&self, n: &StyleNode) -> Option<String> {
        let conv = |raw: &str, _: Scheme| {
            let t = raw.trim();
            match t.strip_suffix('%') {
                Some(p) => p.trim().parse::<f64>().ok().map(|v| num(v / 100.0)),
                None => t.parse::<f64>().ok().map(num),
            }
        };
        self.chain(n, "opacity", Scheme::Light, &conv, Some(if kt() { "1.0" } else { "1" }))
    }

    /// Độ dày viền một cạnh dưới dạng biểu thức Swift (số hoặc `cond ? a : b`); `None` nếu không bao giờ có viền.
    fn border_expr(&self, n: &StyleNode, side: &str) -> Option<String> {
        let ws = n.comp.layers(&format!("border-{side}-width"), Scheme::Light);
        let ss = n.comp.layers(&format!("border-{side}-style"), Scheme::Light);
        let em = self.em(n);
        let mut expr: Option<String> = None;
        for (conds, sraw) in &ss {
            let style = n.comp.resolve_vars(sraw, Scheme::Light).map(|v| kw(&v)).unwrap_or_default();
            let width = ws.iter().rev().find(|(c, _)| c == conds).or(ws.last()).and_then(|(_, w)| n.comp.resolve_vars(w, Scheme::Light));
            let v = if matches!(style.as_str(), "none" | "hidden" | "") {
                0.0
            } else {
                match width.as_deref().map(kw).as_deref() {
                    Some("thin") => 1.0,
                    Some("medium") | None => 3.0,
                    Some("thick") => 5.0,
                    Some(w) => len_px(w, em).unwrap_or(0.0),
                }
            };
            expr = if conds.is_empty() {
                Some(num(v))
            } else if expr.as_deref().is_some_and(|e| e.parse::<f64>() == Ok(v)) {
                // `x ? 1 : 1` làm bốn cạnh trông khác nhau và mất viền bo góc
                expr
            } else if kt() {
                Some(format!("(if ({}) {} else {})", conds.join(" && "), num(v), expr.unwrap_or_else(|| zero().into())))
            } else {
                Some(format!("({} ? {} : {})", conds.join(" && "), trim_f(v), expr.unwrap_or_else(|| "0".into())))
            };
        }
        expr.filter(|e| e != "0" && e != "0.0")
    }

    fn radius(&self, n: &StyleNode, corner: &str) -> Option<(f64, bool)> {
        let prop = format!("border-{corner}-radius");
        let raw = self.word(n, &prop)?;
        if let Some(p) = raw.strip_suffix('%') {
            return p.trim().parse::<f64>().ok().filter(|p| *p > 0.0).map(|p| (p, true));
        }
        self.px(n, &prop).filter(|r| *r > 0.0).map(|r| (r, false))
    }

    /// `RoundedRectangle`/`UnevenRoundedRectangle`/`Capsule`; `None` nếu vuông góc.
    fn shape(&self, r: [Option<(f64, bool)>; 4]) -> Option<String> {
        if r.iter().all(Option::is_none) {
            return None;
        }
        if r.iter().all(|x| x.is_some_and(|(v, pct)| pct && v >= 50.0)) {
            return Some(if kt() { "RoundedCornerShape(50)".into() } else { "Capsule()".into() });
        }
        let v = |x: Option<(f64, bool)>| x.map(|(v, pct)| if pct { 0.0 } else { v }).unwrap_or(0.0);
        let [tl, tr, br, bl] = [v(r[0]), v(r[1]), v(r[2]), v(r[3])];
        Some(if kt() {
            if tl == tr && tr == br && br == bl {
                format!("RoundedCornerShape({}.dp)", kn(tl))
            } else {
                format!("RoundedCornerShape(topStart = {}.dp, topEnd = {}.dp, bottomEnd = {}.dp, bottomStart = {}.dp)", kn(tl), kn(tr), kn(br), kn(bl))
            }
        } else if tl == tr && tr == br && br == bl {
            format!("RoundedRectangle(cornerRadius: {})", trim_f(tl))
        } else {
            format!("UnevenRoundedRectangle(topLeadingRadius: {}, bottomLeadingRadius: {}, bottomTrailingRadius: {}, topTrailingRadius: {})", trim_f(tl), trim_f(bl), trim_f(br), trim_f(tr))
        })
    }

    fn borders(&self, n: &StyleNode, shape: &Option<String>, out: &mut Vec<String>) {
        let sides = ["top", "right", "bottom", "left"];
        let ex = sides.map(|s| self.border_expr(n, s));
        if ex.iter().all(Option::is_none) {
            return;
        }
        let cur = self.color(n, "color", Some(cur_color())).unwrap_or_else(|| cur_color().into());
        let color = |side: &str| self.color(n, &format!("border-{side}-color"), Some(&cur)).unwrap_or_else(|| cur.clone());
        let colors = sides.map(color);
        let stat = ex.clone().map(|e| e.as_deref().map(|x| x.parse::<f64>().ok()));
        let styles = sides.map(|s| self.word(n, &format!("border-{s}-style")).unwrap_or_default());
        let uniform = stat.iter().all(|w| matches!(w, Some(Some(_)))) && ex.iter().all(|e| *e == ex[0]) && colors.iter().all(|c| *c == colors[0]) && styles.iter().all(|s| *s == styles[0]);
        if uniform {
            let w = stat[0].unwrap().unwrap();
            if kt() {
                if matches!(styles[0].as_str(), "dashed" | "dotted") {
                    self.warns.add("CSS: viền dashed/dotted vẽ thành nét liền trên Compose");
                }
                if !is_clear(&colors[0]) {
                    out.push(format!(".border({}.dp, {}, {})", num(w), colors[0], shape.clone().unwrap_or_else(|| "RectangleShape".into())));
                }
                return;
            }
            let stroke = match styles[0].as_str() {
                "dashed" => format!("StrokeStyle(lineWidth: {0}, dash: [{1}, {1}])", trim_f(w), trim_f(w * 3.0)),
                "dotted" => format!("StrokeStyle(lineWidth: {0}, lineCap: .round, dash: [0.1, {1}])", trim_f(w), trim_f(w * 2.0)),
                _ => format!("StrokeStyle(lineWidth: {})", trim_f(w)),
            };
            if !is_clear(&colors[0]) {
                let s = shape.clone().unwrap_or_else(|| "Rectangle()".into());
                out.push(format!(".overlay({s}.strokeBorder({}, style: {stroke}))", colors[0]));
            }
            return;
        }
        for (i, side) in sides.iter().enumerate() {
            let Some(w) = &ex[i] else { continue };
            if kt() {
                let name = match *side {
                    "top" => "Top",
                    "bottom" => "Bottom",
                    "left" => "Start",
                    _ => "End",
                };
                out.push(format!(".saoSide(SaoSide.{name}, {}, {})", w, colors[i]));
                continue;
            }
            let (al, size) = match *side {
                "top" => (".top", format!("height: {w}")),
                "bottom" => (".bottom", format!("height: {w}")),
                "left" => (".leading", format!("width: {w}")),
                _ => (".trailing", format!("width: {w}")),
            };
            out.push(format!(".overlay(alignment: {al}) {{ Rectangle().fill({}).frame({size}) }}", colors[i]));
        }
        if shape.is_some() {
            self.warns.add("CSS: viền khác nhau từng cạnh kèm bo góc: viền vẽ theo cạnh, không bo");
        }
    }

    fn shadows(&self, raw: &str, n: &StyleNode, shape: Option<&str>) -> Vec<String> {
        let mut out = Vec::new();
        for part in split_commas(raw) {
            if part.contains("inset") {
                self.warns.add("CSS: box-shadow inset chưa hỗ trợ");
                continue;
            }
            let mut nums = Vec::new();
            let mut color = None;
            for t in split_ws(&part) {
                if let Some(c) = parse_color(&t) {
                    color = Some(c);
                } else if let Some(v) = len_px(&t, self.em(n)) {
                    nums.push(v);
                }
            }
            if nums.len() < 2 {
                continue;
            }
            let c = color.unwrap_or(Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.25 });
            // `:disabled { box-shadow: none }`… tắt bóng theo điều kiện
            let clear = Rgba { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }.swift();
            let on = c.swift();
            let conv = |raw: &str, _: Scheme| Some(if raw.trim() == "none" { clear.clone() } else { on.clone() });
            let tint = self.chain(n, "box-shadow", Scheme::Light, &conv, Some(&clear)).unwrap_or_else(|| on.clone());
            if kt() {
                // Compose không có offset/blur riêng: độ cao ~ blur/2, màu bóng theo CSS
                out.push(format!(".shadow({}.dp, {}, ambientColor = {}, spotColor = {})", kn(nums.get(2).copied().unwrap_or(0.0) / 2.0), shape.unwrap_or("RectangleShape"), tint, tint));
                continue;
            }
            // box-shadow là bóng của cả hộp: không gộp thì SwiftUI đổ bóng từng chữ, từng icon
            out.push(".compositingGroup()".into());
            out.push(format!(".shadow(color: {}, radius: {}, x: {}, y: {})", tint, trim_f(nums.get(2).copied().unwrap_or(0.0) / 2.0), trim_f(nums[0]), trim_f(nums[1])));
        }
        out
    }

    /// Chữ cho Compose: mỗi mục là `khoá=giá_trị` (xem `compose.rs`): color, fontSize, fontWeight, fontFamily, fontStyle, letterSpacing,
    /// lineHeight, textAlign, underline, strike, maxLines, caps.
    fn text_kv(&self, n: &StyleNode, out: &mut Vec<String>) {
        let own = |p: &str| n.comp.has_own(p);
        if own("font-size") || own("font-weight") || own("font-family") || own("line-height") {
            let size = self.font_size_in(&n.comp, Scheme::Light);
            let conv = |raw: &str, _: Scheme| {
                Some(
                    match weight_kw(raw).as_str() {
                        "normal" | "400" => "FontWeight.Normal",
                        "bold" | "bolder" | "700" => "FontWeight.Bold",
                        "lighter" | "300" => "FontWeight.Light",
                        "100" => "FontWeight.Thin",
                        "200" => "FontWeight.ExtraLight",
                        "500" => "FontWeight.Medium",
                        "600" => "FontWeight.SemiBold",
                        "800" => "FontWeight.ExtraBold",
                        "900" => "FontWeight.Black",
                        _ => return None,
                    }
                    .to_string(),
                )
            };
            out.push(format!("fontSize={}.sp", kn(size)));
            if let Some(w) = self.chain(n, "font-weight", Scheme::Light, &conv, Some("FontWeight.Normal")) {
                out.push(format!("fontWeight={w}"));
            }
            match self.family(n) {
                Family::Bundled(f) => out.push(format!("fontFamily={}", f.call(true))),
                Family::Mono => out.push("fontFamily=FontFamily.Monospace".into()),
                Family::Serif => out.push("fontFamily=FontFamily.Serif".into()),
                // chỉ khi phần tử tự khai: nếu không thì theo họ của môi trường (`<Theme>` đặt phông của thư viện)
                Family::Rounded | Family::Sans if own("font-family") => out.push("fontFamily=FontFamily.Default".into()),
                Family::Rounded | Family::Sans => {}
            }
            // CSS không giãn chữ khi không ai khai; kiểu chữ Material bao ngoài (`bodyLarge`) thì giãn 0,5sp
            if n.comp.base("letter-spacing", Scheme::Light).is_none() {
                out.push("letterSpacing=0.0.sp".into());
            }
            // hệ số thừa kế (`line-height: 1.6` của body) tính lại theo cỡ chữ của phần tử, như CSS; độ dài thì thừa kế nguyên
            if let Some(lh) = self.word(n, "line-height") {
                let factor = lh.parse::<f64>().ok();
                if own("line-height") || factor.is_some() {
                    if let Some(px) = factor.map(|m| m * size).or_else(|| len_px(&lh, size)) {
                        out.push(format!("lineHeight={}.sp", kn(px)));
                    }
                }
            }
        }
        if let Some(c) = self.color(n, "color", Some(cur_color())).filter(|_| own("color")) {
            out.push(format!("color={c}"));
        }
        if own("font-style") {
            let conv = |raw: &str, _: Scheme| Some(if matches!(kw(raw).as_str(), "italic" | "oblique") { "true" } else { "false" }.to_string());
            if let Some(e) = self.chain(n, "font-style", Scheme::Light, &conv, Some("false")) {
                out.push(if e == "true" { "fontStyle=FontStyle.Italic".into() } else { format!("fontStyle=(if ({e}) FontStyle.Italic else FontStyle.Normal)") });
            }
        }
        if own("letter-spacing") {
            if let Some(v) = self.len(n, "letter-spacing", Some(zero())) {
                out.push(format!("letterSpacing={}", dp(&v).replace(".dp", ".sp")));
            }
        }
        if own("text-align") {
            match self.word(n, "text-align").as_deref() {
                Some("center") => out.push("textAlign=TextAlign.Center".into()),
                Some("right") | Some("end") => out.push("textAlign=TextAlign.End".into()),
                Some("left") | Some("start") => out.push("textAlign=TextAlign.Start".into()),
                _ => {}
            }
        }
        if own("text-transform") {
            match self.word(n, "text-transform").as_deref() {
                Some("uppercase") => out.push("caps=upper".into()),
                Some("lowercase") => out.push("caps=lower".into()),
                _ => {}
            }
        }
        if own("text-decoration-line") {
            for (kwd, key) in [("line-through", "strike"), ("underline", "underline")] {
                let conv = move |raw: &str, _: Scheme| Some(if raw.contains(kwd) { "true" } else { "false" }.to_string());
                if let Some(e) = self.chain(n, "text-decoration-line", Scheme::Light, &conv, Some("false")) {
                    if e == "true" || e.contains("if (") && e.contains(") true") {
                        out.push(format!("{key}={e}"));
                    }
                }
            }
        }
        if own("white-space") && matches!(self.word(n, "white-space").as_deref(), Some("nowrap") | Some("pre")) {
            out.push("maxLines=1".into());
            // không xuống dòng: thiếu chỗ thì Compose không được bẻ từ (token `.tok` mất chữ), như `fixedSize` bên SwiftUI
            if self.word(n, "text-overflow").as_deref() != Some("ellipsis") {
                out.push("softWrap=false".into());
            }
        }
    }

    /// Họ phông native vẽ cho phần tử; báo khi họ đứng đầu danh sách CSS không có trong app.
    fn family(&self, n: &StyleNode) -> Family {
        let Some(list) = self.word(n, "font-family") else { return Family::Sans };
        let (family, skipped) = font_family(&list, &super::uilib::fonts());
        if let Some(name) = skipped {
            let used = match &family {
                Family::Bundled(f) => format!("`{}`", f.name),
                Family::Mono => "phông đơn cách của hệ thống".into(),
                Family::Serif => "phông có chân của hệ thống".into(),
                Family::Rounded | Family::Sans => "phông hệ thống".into(),
            };
            self.warns.add(format!("CSS: font-family `{name}` không có trong app (không thư viện UI nào đóng gói), dùng {used}"));
        }
        family
    }

    /// `.font(…)` SwiftUI theo cỡ, độ đậm và họ phông đã tính của phần tử.
    fn swift_font(&self, n: &StyleNode) -> String {
        let conv = |raw: &str, _: Scheme| {
            Some(
                match weight_kw(raw).as_str() {
                    "normal" | "400" => ".regular",
                    "bold" | "bolder" | "700" => ".bold",
                    "lighter" | "300" => ".light",
                    "100" => ".ultraLight",
                    "200" => ".thin",
                    "500" => ".medium",
                    "600" => ".semibold",
                    "800" => ".heavy",
                    "900" => ".black",
                    _ => return None,
                }
                .to_string(),
            )
        };
        let mut args = vec![format!("size: {}", trim_f(self.em(n)))];
        if let Some(w) = self.chain(n, "font-weight", Scheme::Light, &conv, Some(".regular")) {
            args.push(format!("weight: {w}"));
        }
        let design = match self.family(n) {
            Family::Bundled(f) => return format!(".font({}, {}))", f.call(false), args.join(", ")),
            Family::Mono => ".monospaced",
            Family::Serif => ".serif",
            Family::Rounded => ".rounded",
            Family::Sans => return format!(".font(.system({}))", args.join(", ")),
        };
        args.push(format!("design: {design}"));
        format!(".font(.system({}))", args.join(", "))
    }

    /// Phông mà thẻ inline tự đặt (`<small>`, `<code>`, `<span class="…">` có cỡ riêng) khi nằm trong một đoạn chữ SwiftUI.
    pub(super) fn inline_font(&self, n: &StyleNode) -> Option<String> {
        (n.comp.has_own("font-size") || n.comp.has_own("font-family")).then(|| self.swift_font(n))
    }

    fn text_mods(&self, n: &StyleNode, out: &mut Vec<String>) {
        if kt() {
            return self.text_kv(n, out);
        }
        let own = |p: &str| n.comp.has_own(p);
        if own("font-size") || own("font-weight") || own("font-family") || own("line-height") {
            out.push(self.swift_font(n));
            // `lineSpacing` cộng thêm vào chiều cao dòng tự nhiên của phông, nên phải trừ đúng chiều cao của phông đang dùng.
            // ponytail: SwiftUI bỏ qua giá trị âm; `line-height` nhỏ hơn chiều cao tự nhiên thì dòng giữ chiều cao tự nhiên
            if let Some(lh) = self.word(n, "line-height") {
                let size = self.em(n);
                if let Some(px) = lh.parse::<f64>().ok().map(|m| m * size).or_else(|| len_px(&lh, size)) {
                    out.push(format!(".lineSpacing({})", trim_f((px - size * self.family(n).line()).max(0.0))));
                }
            }
        }
        if let Some(c) = self.color(n, "color", Some("Color.primary")).filter(|_| own("color")) {
            out.push(format!(".foregroundStyle({c})"));
        }
        if own("font-style") {
            let conv = |raw: &str, _: Scheme| Some(if matches!(kw(raw).as_str(), "italic" | "oblique") { "true" } else { "false" }.to_string());
            if let Some(e) = self.chain(n, "font-style", Scheme::Light, &conv, Some("false")) {
                out.push(if e == "true" { ".italic()".into() } else { format!(".italic({e})") });
            }
        }
        if own("letter-spacing") {
            if let Some(v) = self.len(n, "letter-spacing", Some("0")) {
                out.push(format!(".tracking({v})"));
            }
        }
        if own("text-align") {
            match self.word(n, "text-align").as_deref() {
                Some("center") => out.push(".multilineTextAlignment(.center)".into()),
                Some("right") | Some("end") => out.push(".multilineTextAlignment(.trailing)".into()),
                Some("left") | Some("start") => out.push(".multilineTextAlignment(.leading)".into()),
                _ => {}
            }
        }
        if own("text-transform") {
            match self.word(n, "text-transform").as_deref() {
                Some("uppercase") => out.push(".textCase(.uppercase)".into()),
                Some("lowercase") => out.push(".textCase(.lowercase)".into()),
                _ => {}
            }
        }
        if own("text-decoration-line") {
            for (kwd, m) in [("line-through", "strikethrough"), ("underline", "underline")] {
                let conv = move |raw: &str, _: Scheme| Some(if raw.contains(kwd) { "true" } else { "false" }.to_string());
                if let Some(e) = self.chain(n, "text-decoration-line", Scheme::Light, &conv, Some("false")) {
                    if e == "true" || e.contains("? true") {
                        out.push(if e == "true" { format!(".{m}()") } else { format!(".{m}({e})") });
                    }
                }
            }
        }
        if own("white-space") && matches!(self.word(n, "white-space").as_deref(), Some("nowrap") | Some("pre")) {
            out.push(".lineLimit(1)".into());
            // CSS chỉ cắt chữ khi có `text-overflow: ellipsis`; không có thì hộp giãn theo chữ, không bao giờ thành "Ch…"
            if self.word(n, "text-overflow").as_deref() != Some("ellipsis") {
                out.push(".fixedSize(horizontal: true, vertical: false)".into());
            }
        }
    }

    fn warn_unsupported(&self, props: &[&String]) {
        const KNOWN: &[&str] = &[
            "display", "font", "flex-direction", "flex-wrap", "flex-grow", "flex-shrink", "flex-basis", "gap", "row-gap", "column-gap", "align-items", "justify-content", "width", "height", "min-width",
            "max-width", "min-height", "max-height", "box-sizing", "overflow-x", "overflow-y", "opacity", "color", "font-size", "font-weight", "font-style", "font-family", "line-height", "letter-spacing",
            "text-align", "text-transform", "text-decoration-line", "white-space", "list-style-type", "background-color", "background-image", "box-shadow", "content", "text-overflow",
            "overflow-wrap", "justify-items", "word-break", "color-scheme", "align-self", "accent-color", "outline", "outline-offset", "outline-width", "outline-style", "outline-color", "cursor", "transition",
            "user-select", "pointer-events", "-webkit-tap-highlight-color", "-webkit-font-smoothing", "appearance", "-webkit-appearance", "resize", "text-rendering", "vertical-align", "will-change",
            "-webkit-text-size-adjust", "text-size-adjust", "scroll-behavior", "tab-size", "caret-color", "touch-action", "isolation", "transform", "grid-template-columns", "stroke", "stroke-width", "stroke-linecap", "stroke-linejoin", "fill", "top", "right", "bottom", "left", "inset", "z-index", "transition-property", "transition-duration", "transition-timing-function",
        ];
        for p in props {
            let name = p.as_str();
            if name.starts_with("--") || name.starts_with("padding-") || name.starts_with("margin-") || name.starts_with("border-") || KNOWN.contains(&name) {
                continue;
            }
            self.warns.add(format!("CSS: thuộc tính `{name}` chưa hỗ trợ trên native: bỏ"));
        }
    }
}

/// `grid-template-columns` → các `GridItem` (`1fr`/`minmax(0, 1fr)`/`auto` co giãn, `Npx` cố định); `None` nếu không đọc được.
fn grid_columns(raw: &str, gap: f64) -> Option<Vec<String>> {
    let item = |tok: &str| -> Option<String> {
        let t = tok.trim();
        if let Some(px) = t.strip_suffix("px").and_then(|v| v.parse::<f64>().ok()) {
            return Some(format!("GridItem(.fixed({}), spacing: {}, alignment: .top)", num(px), num(gap)));
        }
        let flexible = t.ends_with("fr") || t == "auto" || t.starts_with("minmax(") || t == "1fr";
        // ô lưới CSS mặc định `align-items: stretch`: nội dung ô thấp hơn hàng nằm trên đỉnh, không căn giữa như GridItem
        flexible.then(|| format!("GridItem(.flexible(), spacing: {}, alignment: .top)", num(gap)))
    };
    let mut out = Vec::new();
    for tok in split_ws(raw) {
        if let Some(inner) = tok.strip_prefix("repeat(").and_then(|t| t.strip_suffix(')')) {
            let (count, each) = inner.split_once(',')?;
            let one = item(each)?;
            let count: usize = count.trim().parse().ok().filter(|c| (1..=12).contains(c))?;
            out.extend(std::iter::repeat_n(one, count));
        } else {
            out.push(item(&tok)?);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Tham số của `SaolaGrid`: cột `fr` là số dương (tỉ lệ), cột `px` là số âm. Một cột thì không cần lưới (rỗng).
fn compose_grid(raw: &str, gap: f64) -> Option<Vec<String>> {
    let weight = |tok: &str| -> Option<String> {
        let t = tok.trim();
        if let Some(px) = t.strip_suffix("px").and_then(|v| v.parse::<f64>().ok()) {
            return Some(format!("-{}f", num(px)));
        }
        if t == "auto" {
            return Some("1f".into());
        }
        let t = t.strip_prefix("minmax(").and_then(|m| m.strip_suffix(')')).and_then(|m| m.split_once(',')).map_or(t, |(_, max)| max.trim());
        t.strip_suffix("fr").and_then(|v| v.parse::<f64>().ok()).map(|v| format!("{}f", num(v)))
    };
    let mut cols = Vec::new();
    for tok in split_ws(raw) {
        if let Some(inner) = tok.strip_prefix("repeat(").and_then(|t| t.strip_suffix(')')) {
            let (count, each) = inner.split_once(',')?;
            let one = weight(each)?;
            let count: usize = count.trim().parse().ok().filter(|c| (1..=12).contains(c))?;
            cols.extend(std::iter::repeat_n(one, count));
        } else {
            cols.push(weight(&tok)?);
        }
    }
    match cols.len() {
        0 => None,
        1 => Some(Vec::new()),
        _ => Some(vec![format!("columns = listOf({}), gap = {}.dp", cols.join(", "), num(gap))]),
    }
}

/// Gộp một lớp cascade (điều kiện, có ẩn không) vào biểu thức ẩn đang có: lớp sau thắng lớp trước.
fn fold_hidden(hidden: Option<String>, conds: &[String], hides: bool) -> Option<String> {
    if conds.is_empty() {
        return hides.then(|| "true".to_string());
    }
    let c = conds.join(" && ");
    Some(match (hides, hidden) {
        (true, Some(h)) if h == "true" => "true".into(),
        (true, Some(h)) => format!("({c} || {h})"),
        (true, None) => c,
        (false, Some(h)) if h == "true" => format!("(!({c}))"),
        (false, Some(h)) => format!("(!({c}) && {h})"),
        (false, None) => "false".into(),
    })
}

/// Hộp cao theo nội dung, chỉ có trần (`max-height`, không có `height`), hoặc phần giãn của một hộp như vậy:
/// `flex: 1` bên trong không có chỗ thừa để lấp.
fn content_height(c: &Computed) -> bool {
    let set = |prop: &str, none: &str| c.base(prop, Scheme::Light).is_some_and(|v| v.trim() != none);
    if set("height", "auto") {
        return false;
    }
    if c.base("flex-grow", Scheme::Light).and_then(|g| g.trim().parse::<f64>().ok()).is_some_and(|g| g > 0.0) {
        return c.parent.as_deref().is_some_and(content_height);
    }
    set("max-height", "none")
}

/// Dịch chuyển ≥ 100% (hoặc ≥ 100vh) theo một trục: phần tử nằm ngoài màn hình.
fn offscreen(v: &str) -> bool {
    let v = v.trim().to_ascii_lowercase();
    if !v.contains("translate") {
        return false;
    }
    let b: Vec<char> = v.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let s = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.') {
                i += 1;
            }
            let n: f64 = b[s..i].iter().collect::<String>().parse().unwrap_or(0.0);
            let unit: String = b[i..].iter().take_while(|c| c.is_ascii_alphabetic() || **c == '%').collect();
            if n >= 100.0 && matches!(unit.as_str(), "%" | "vh" | "dvh" | "svh" | "lvh" | "vw" | "dvw") {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

/// `translate(4px, -2px)`, `translateX(4px)`, `translateY(-12px)` → `(x, y)`; hàm khác hay đơn vị khác → `None`.
fn px_translate(v: &str) -> Option<(f64, f64)> {
    let px = |t: &str| t.trim().strip_suffix("px").unwrap_or(t.trim()).parse::<f64>().ok().filter(|n| *n == 0.0 || t.trim().ends_with("px"));
    let (name, args) = v.trim().strip_suffix(')')?.split_once('(')?;
    match (name.trim().to_ascii_lowercase().as_str(), args.split(',').map(px).collect::<Option<Vec<_>>>()?.as_slice()) {
        ("translatex", [x]) | ("translate", [x]) => Some((*x, 0.0)),
        ("translatey", [y]) => Some((0.0, *y)),
        ("translate", [x, y]) => Some((*x, *y)),
        _ => None,
    }
}

/// Số px đầu tiên trong một biểu thức (`max(10px, env(…))` → 10).
fn first_px(raw: &str) -> f64 {
    let b: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let s = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.') {
                i += 1;
            }
            if b[i..].iter().take(2).collect::<String>() == "px" || b.get(i).is_none() {
                return b[s..i].iter().collect::<String>().parse().unwrap_or(0.0);
            }
        } else {
            i += 1;
        }
    }
    0.0
}

fn split_commas(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth) = (Vec::new(), String::new(), 0i32);
    for ch in s.chars() {
        match ch {
            '(' => {
                depth += 1;
                cur.push(ch);
            }
            ')' => {
                depth -= 1;
                cur.push(ch);
            }
            ',' if depth == 0 => out.push(std::mem::take(&mut cur)),
            c => cur.push(c),
        }
    }
    out.push(cur);
    out
}

fn split_ws(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut depth) = (Vec::new(), String::new(), 0i32);
    for ch in s.chars() {
        match ch {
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
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `font-weight` dạng số bất kỳ (`550`, `650` của font biến thiên) làm tròn về bậc trăm gần nhất mà native có.
fn weight_kw(raw: &str) -> String {
    let k = kw(raw);
    match k.parse::<f64>() {
        Ok(n) => (((n / 100.0).round().clamp(1.0, 9.0)) as i64 * 100).to_string(),
        Err(_) => k,
    }
}

#[derive(Debug, PartialEq)]
enum Family {
    /// đóng gói trong app, xem `fonts.rs`
    Bundled(Arc<FontFamily>),
    Mono,
    Serif,
    Rounded,
    Sans,
}

impl Family {
    /// Chiều cao dòng tự nhiên / cỡ chữ.
    fn line(&self) -> f64 {
        match self {
            Family::Bundled(f) => f.line,
            _ => 1.2,
        }
    }
}

/// The first family of a `font-family` list native draws, as CSS falls back along the list
/// (`"SF Mono", Menlo, monospace` is monospaced). The second part is the list's first name when the app does not have it.
fn font_family(list: &str, bundled: &[Arc<FontFamily>]) -> (Family, Option<String>) {
    let names: Vec<&str> = list.split(',').map(|f| f.trim().trim_matches(['"', '\''])).collect();
    let found = names.iter().enumerate().find_map(|(i, name)| {
        if let Some(f) = bundled.iter().find(|f| f.name.eq_ignore_ascii_case(name)) {
            return Some((i, Family::Bundled(f.clone())));
        }
        let family = match name.to_lowercase().as_str() {
            "monospace" | "ui-monospace" | "sf mono" | "sfmono-regular" | "menlo" | "monaco" | "courier" | "courier new" | "consolas" => Family::Mono,
            "serif" | "ui-serif" | "georgia" | "times" | "times new roman" => Family::Serif,
            "ui-rounded" => Family::Rounded,
            "" | "system-ui" | "-apple-system" | "sans-serif" | "ui-sans-serif" | "inherit" | "blinkmacsystemfont" | "segoe ui" | "helvetica" | "helvetica neue" | "arial" | "sf pro" | "sf pro text" | "sf pro display" => Family::Sans,
            "roboto" if kt() => Family::Sans,
            _ => return None,
        };
        Some((i, family))
    });
    match found {
        Some((0, family)) => (family, None),
        Some((_, family)) => (family, Some(names[0].to_string())),
        None => (Family::Sans, Some(names[0].to_string())),
    }
}

/// Góc CSS: 0deg đi lên, 90deg sang phải.
fn gradient_code(angle: f64, stops: &[(f64, Rgba)]) -> String {
    let (sin, cos) = angle.to_radians().sin_cos();
    let len = sin.abs() + cos.abs();
    let (dx, dy) = (sin * len, -cos * len);
    let r = |v: f64| (v * 1000.0).round() / 1000.0;
    if super::swift::kt() {
        let list: Vec<String> = stops.iter().map(|(at, c)| format!("{}f to {}", r(*at), c.swift())).collect();
        // ponytail: Compose không có góc bất kỳ theo tỉ lệ hộp: ngang, dọc hoặc chéo
        let kind = if dy.abs() < 0.01 { "horizontalGradient" } else if dx.abs() < 0.01 { "verticalGradient" } else { "linearGradient" };
        return format!("androidx.compose.ui.graphics.Brush.{kind}({})", list.join(", "));
    }
    let list: Vec<String> = stops.iter().map(|(at, c)| format!(".init(color: {}, location: {})", c.swift(), r(*at))).collect();
    let point = |x: f64, y: f64| format!("UnitPoint(x: {}, y: {})", r(0.5 + x / 2.0), r(0.5 + y / 2.0));
    format!("AnyShapeStyle(LinearGradient(stops: [{}], startPoint: {}, endPoint: {}))", list.join(", "), point(-dx, -dy), point(dx, dy))
}

#[cfg(test)]
mod font_family_tests {
    use super::{font_family, Family};
    use crate::view::uilib;

    #[test]
    fn falls_back_along_the_list_like_css() {
        assert_eq!(font_family("\"SF Mono\", \"JetBrains Mono\", Menlo, monospace", &[]), (Family::Mono, None));
        assert_eq!(font_family("Georgia", &[]), (Family::Serif, None));
        assert_eq!(font_family("\"Avenir Next\", \"Segoe UI\", system-ui, sans-serif", &[]), (Family::Sans, Some("Avenir Next".into())));
        assert_eq!(font_family("\"Brand Font\"", &[]), (Family::Sans, Some("Brand Font".into())));
    }

    /// Tên họ, tên PostScript, độ đậm và chiều cao dòng lấy từ tệp TTF thật của saola-ui.
    #[test]
    fn a_family_the_ui_library_packs_wins_where_css_names_it() {
        uilib::test_library();
        let fonts = uilib::fonts();
        let (Family::Bundled(f), None) = font_family("'be vietnam pro', -apple-system, sans-serif", &fonts) else { panic!("{fonts:?}") };
        assert_eq!((f.name.as_str(), f.faces.len(), f.line), ("Be Vietnam Pro", 8, 1.265));
        let semibold_italic = f.faces.iter().find(|x| x.weight == 600 && x.italic).unwrap();
        assert_eq!((semibold_italic.file.as_str(), semibold_italic.postscript.as_str()), ("be_vietnam_pro_semibold_italic.ttf", "BeVietnamPro-SemiBoldItalic"));
        assert_eq!((f.call(false).as_str(), f.call(true).as_str()), (".bundled(\"BeVietnamPro-Regular\"", "saolaFont(\"Be Vietnam Pro\")"));
        // họ hệ thống đứng trước thì thắng, như CSS
        assert_eq!(font_family("system-ui, 'Be Vietnam Pro'", &fonts), (Family::Sans, None));
        assert_eq!(font_family("Inter, 'Be Vietnam Pro'", &fonts).1.as_deref(), Some("Inter"));
    }
}
