//! Emitter Jetpack Compose (N4): cùng đường biên dịch với `swift.rs` (parse `.sao`, `Cx` biểu thức/script, `Styler` CSS) nhưng đích là Kotlin.
//! Một view thành một `@Composable fun Tên(...)` cộng một `class TênModel` giữ `@state`/computed/hàm của `<script setup>`
//! (`mutableStateOf` + `suspend fun`); runtime là `dev.saola.saolanative` (`saola-native/kotlin`).
//!
//! Khác SwiftUI: modifier Compose áp NGOÀI→TRONG theo thứ tự gọi (ngược SwiftUI), nên mọi chuỗi modifier do `swift_style` sinh theo thứ tự
//! trong→ngoài được đảo lại ở đây; chữ không kế thừa qua modifier mà qua `ProvideTextStyle`/`LocalContentColor` (container) hoặc tham số của `Text` (lá).
use super::*;
use crate::view::swift_style::{dp, kn};

struct KtGuard;
impl Drop for KtGuard {
    fn drop(&mut self) {
        set_kotlin(false);
    }
}

const IMPORTS: &str = "import androidx.compose.foundation.*
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.selection.*
import androidx.compose.foundation.shape.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.*
import androidx.compose.ui.draw.*
import androidx.compose.ui.graphics.*
import androidx.compose.ui.semantics.*
import androidx.compose.ui.text.*
import androidx.compose.ui.text.font.*
import androidx.compose.ui.text.style.*
import androidx.compose.ui.unit.*
import dev.saola.saolanative.*
import kotlinx.coroutines.launch
";

/// Chuỗi modifier theo thứ tự trong→ngoài → `Modifier.a().b()` theo thứ tự Compose (ngoài→trong).
fn chain(mods: &[String]) -> String {
    if mods.is_empty() {
        return String::new();
    }
    format!("Modifier{}", mods.iter().rev().cloned().collect::<String>())
}

/// `khoá=giá_trị` do `Styler::text_kv` sinh, gộp theo khoá (mục sau thắng).
#[derive(Default, Clone)]
struct TextKv(Vec<(String, String)>);

impl TextKv {
    fn parse(kv: &[String]) -> Self {
        let mut out: Vec<(String, String)> = Vec::new();
        for item in kv {
            if let Some((k, v)) = item.split_once('=') {
                out.retain(|(x, _)| x != k);
                out.push((k.to_string(), v.to_string()));
            }
        }
        TextKv(out)
    }

    fn get(&self, k: &str) -> Option<&str> {
        self.0.iter().find(|(x, _)| x == k).map(|(_, v)| v.as_str())
    }

    fn style_args(&self) -> Vec<String> {
        let mut v: Vec<String> = ["fontSize", "fontWeight", "fontFamily", "fontStyle", "letterSpacing", "lineHeight", "textAlign"]
            .iter()
            .filter_map(|k| self.get(k).map(|x| format!("{k} = {x}")))
            .collect();
        let (u, s) = (self.get("underline"), self.get("strike"));
        if u.is_some() || s.is_some() {
            v.push(format!("textDecoration = saoDeco(underline = {}, strike = {})", u.unwrap_or("false"), s.unwrap_or("false")));
        }
        v
    }

    /// Tham số của `Text(...)`.
    fn text_args(&self) -> Vec<String> {
        let mut v = Vec::new();
        if let Some(c) = self.get("color") {
            v.push(format!("color = {c}"));
        }
        v.extend(self.style_args());
        if let Some(m) = self.get("maxLines") {
            v.push(format!("maxLines = {m}"));
        }
        if let Some(w) = self.get("softWrap") {
            v.push(format!("softWrap = {w}"));
        }
        v
    }

    fn caps(&self, text: &str) -> String {
        match self.get("caps") {
            Some("upper") => format!("({text}).uppercase()"),
            Some("lower") => format!("({text}).lowercase()"),
            _ => text.to_string(),
        }
    }
}

/// Bao các dòng (thụt 0) bằng môi trường chữ của container.
fn wrap_text(kv: &TextKv, lines: Vec<String>) -> Vec<String> {
    let mut cur = lines;
    if let Some(c) = kv.get("color") {
        let mut v = vec![format!("CompositionLocalProvider(LocalContentColor provides {c}) {{")];
        v.extend(indent(cur));
        v.push("}".into());
        cur = v;
    }
    let args = kv.style_args();
    if !args.is_empty() {
        let mut v = vec![format!("ProvideTextStyle(TextStyle({})) {{", args.join(", "))];
        v.extend(indent(cur));
        v.push("}".into());
        cur = v;
    }
    cur
}

pub(super) fn marker_kt(m: &str, inner: Vec<String>, ind: usize) -> Vec<String> {
    let p = pad(ind);
    let mut v = vec![
        format!("{p}Row(horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.Top) {{"),
        format!("{p}    Text(text = {m})"),
        format!("{p}    Column(modifier = Modifier.weight(1f)) {{"),
    ];
    v.extend(inner);
    v.push(format!("{p}    }}"));
    v.push(format!("{p}}}"));
    v
}

fn kt_halign(a: Align) -> &'static str {
    match a {
        Align::Center => "Alignment.CenterHorizontally",
        Align::End => "Alignment.End",
        _ => "Alignment.Start",
    }
}

fn kt_valign(a: Align) -> &'static str {
    match a {
        Align::Start => "Alignment.Top",
        Align::End => "Alignment.Bottom",
        _ => "Alignment.CenterVertically",
    }
}

fn stack_head_kt(l: &Look, modifier: &str) -> String {
    let m = if modifier.is_empty() { String::new() } else { format!("modifier = {modifier}, ") };
    if let Some([cols, ..]) = l.grid.as_deref() {
        return format!("SaolaGrid({m}{cols}, rowGap = {})", dp(&kn(l.gap)));
    }
    match l.flow {
        Flow::Block => format!("Column({m}horizontalAlignment = Alignment.Start)"),
        Flow::Col => format!("Column({m}verticalArrangement = Arrangement.spacedBy({}), horizontalAlignment = {})", dp(&kn(l.gap)), kt_halign(l.cross)),
        // hàng flex của CSS: con co theo tỉ lệ và không nhỏ hơn min-content khi thiếu chỗ (Row ép con có weight về 0)
        Flow::Row => {
            let center = if matches!(l.justify, super::Justify::Center) { ", center = true" } else { "" };
            let wrap = l.wrap.map(|g| format!(", wrap = true, rowGap = {}{center}", dp(&kn(g)))).unwrap_or_default();
            format!("SaolaFlexRow({m}gap = {}, verticalAlignment = {}{wrap})", dp(&kn(l.gap)), kt_valign(l.cross))
        }
    }
}

fn rich_text_call(spans: Vec<String>, kv: &TextKv, mods: &[String], ind: usize) -> Vec<String> {
    let p = pad(ind);
    let mut args = kv.text_args();
    let m = chain(mods);
    if !m.is_empty() {
        args.push(format!("modifier = {m}"));
    }
    let mut v = vec![format!("{p}Text(text = buildAnnotatedString {{")];
    v.extend(spans);
    v.push(format!("{p}}}{}{})", if args.is_empty() { "" } else { ", " }, args.join(", ")));
    v
}

/// Chữ đơn trong hộp flex có kích thước (`display: flex; align-items/justify-content: center`): `Text` tự nó vẽ từ góc trên trái.
fn centered(look: Option<&Look>, mut mods: Vec<String>) -> Vec<String> {
    let sized = |m: &String| [".width(", ".height(", ".widthIn(min", ".heightIn(min", ".fillMax", ".saolaFlex("].iter().any(|k| m.starts_with(k));
    if let Some(l) = look.filter(|l| l.flow == Flow::Row)
        && mods.iter().any(sized)
    {
        let at = match (l.justify == Justify::Center, l.cross == Align::Center) {
            (true, true) => "Center",
            (true, false) => "TopCenter",
            (false, true) => "CenterStart",
            _ => return mods,
        };
        mods.insert(0, format!(".wrapContentSize(Alignment.{at})"));
    }
    mods
}

fn text_call(text: &str, kv: &TextKv, mods: &[String], p: &str) -> String {
    let mut args = vec![format!("text = {}", kv.caps(text))];
    args.extend(kv.text_args());
    let m = chain(mods);
    if !m.is_empty() {
        args.push(format!("modifier = {m}"));
    }
    format!("{p}Text({})", args.join(", "))
}

pub fn compile_compose_css(parts: &SourceParts, name: &str, source: &str, package: &str, load: Option<&dyn Fn(&str) -> Option<View>>, css: &[&str]) -> R<SwiftOutput> {
    set_kotlin(true);
    let _guard = KtGuard;
    super::reset_lib_imports();
    match compile_compose_inner(parts, name, source, package, load, css, false) {
        // script ngoài tập con portable: dịch nguyên văn qua `jsmod` (như SwiftUI), khi cầu nối module TS đã cài
        Err(first @ ViewError::Unsupported(_)) if super::super::jsmod::bridge::active() => {
            super::reset_lib_imports();
            match compile_compose_inner(parts, name, source, package, load, css, true) {
                Err(ViewError::Unsupported(m)) if m.starts_with("không có <script setup>") => Err(first),
                r => r,
            }
        }
        r => r,
    }
}

fn compile_compose_inner(parts: &SourceParts, name: &str, source: &str, package: &str, load: Option<&dyn Fn(&str) -> Option<View>>, css: &[&str], script_mode: bool) -> R<SwiftOutput> {
    let (parts, names_only, uses_auth) = native_parts(parts)?;
    check_scope(&parts)?;
    let script = parse_scripts(&parts.cleaned_content)?;
    let page_script = script.setup_content.join("\n\n");
    let funcs = if script_mode { Vec::new() } else { ts::parse_script(&page_script).map_err(|e| ViewError::Unsupported(format!("<script setup>: {e}")))? };
    let (blade, _cache) = strip_cache(&parts.blade)?;
    let (blade, _await) = strip_await(&blade);
    let view = parse_view(&blade)?;
    // `<style>` của layout (khung `@extends`) áp cho trang như SwiftUI
    let layout_css = super::layout_styles(view.clone(), name, load);
    let mut warnings = Vec::new();
    let (nodes, title, layout_vars, layout_scripts, layout_states) = page_with_vars(view, name, load, &mut warnings)?;
    // như SwiftUI: state của layout thành state của trang (trùng tên với trang: dùng của trang), @props của layout giữ mặc định/giá trị @extends
    let mut names_only = names_only;
    let own: Vec<String> = names_only.iter().flat_map(|d| match d { Decl::State(v) => v.iter().map(|s| s.name.clone()).collect(), _ => Vec::new() }).collect();
    let extra: Vec<StateDecl> = layout_states.into_iter().filter(|s| !own.contains(&s.name)).collect();
    if !extra.is_empty() {
        names_only.insert(0, Decl::State(extra));
    }

    let mut cx = Cx::new();
    cx.layout_vars = layout_vars.into_iter().map(|(n, t, e)| (n, (t, e))).collect();
    if uses_auth {
        cx.reactive_global.set(true);
    }
    for d in &names_only {
        cx.declare(d);
    }
    for f in &funcs {
        cx.fns.insert(f.name.clone(), FnSig { params: f.params.clone(), ret: f.ret, is_async: f.is_async });
    }

    // script dịch qua jsmod: tên của view (state/vars/computed + hàm đặt giá trị) là thứ script được đọc/ghi qua `__scope`
    let mut script_info = None;
    if script_mode {
        let setup_text = super::script_setup_text(&page_script, &layout_scripts)?;
        let mut scope: Vec<String> = cx.names.keys().cloned().chain(cx.setters.keys().cloned()).chain(["$view".to_string()]).collect();
        scope.sort();
        if setup_text.contains("emit(") {
            warnings.push("Android: `emit()` trong script chưa tới được component cha".into());
        }
        script_info = Some(super::super::jsmod::bridge::script(name, &setup_text, &scope).map_err(|e| ViewError::Unsupported(format!("<script setup>: {e}")))?);
    }

    // ───── model: @vars (cập nhật mỗi lần vẽ), @state, computed, hàm ─────
    let mut fields = Vec::new();
    let mut ctor = Vec::new();
    let mut ctor_args = Vec::new();
    let mut params = Vec::new();
    let mut page_args = Vec::new();
    let mut binds = Vec::new();
    for d in &names_only {
        match d {
            Decl::Data(vars) => {
                for v in vars {
                    let ty = ty_of(v.ty.as_deref());
                    let default = match &v.default {
                        Some(src) => cx.value(src, ty)?,
                        None => default_of(ty).to_string(),
                    };
                    ctor.push(format!("var {}: {}", ident(&v.name), swift_name(ty)));
                    ctor_args.push(ident(&v.name));
                    params.push(format!("{}: {} = {default}", ident(&v.name), swift_name(ty)));
                    // dữ liệu trang của server: khoá vắng giữ mặc định của prop (như `static func page` của SwiftUI)
                    page_args.push(format!("{0} = d[{1}].let {{ if (it is SaolaValue.Null) {default} else {2} }}", ident(&v.name), swift_str(&v.name), coerce("it", Ty::Val, ty)?));
                    binds.push(format!("    m.{0} = {0}", ident(&v.name)));
                }
            }
            Decl::State(states) => {
                cx.in_method.set(true);
                for s in states {
                    let ty = ty_of(s.ty.as_deref());
                    let init = cx.value(&s.initial, ty);
                    cx.in_method.set(false);
                    fields.push(format!("    var {} by mutableStateOf<{}>({})", ident(&s.name), swift_name(ty), init?));
                    cx.in_method.set(true);
                }
                cx.in_method.set(false);
            }
            Decl::Computed(cs) => {
                for c in cs {
                    let ty = ty_of(c.ty.as_deref());
                    cx.in_method.set(true);
                    let v = cx.value(&c.value, ty);
                    cx.in_method.set(false);
                    fields.push(format!("    val {}: {} get() = {}", ident(&c.name), swift_name(ty), v?));
                }
            }
            Decl::Plain { name, ty, value, .. } => {
                let ty = ty_of(ty.as_deref());
                cx.in_method.set(true);
                let v = cx.value(value, ty);
                cx.in_method.set(false);
                fields.push(format!("    val {}: {} get() = {}", ident(name), swift_name(ty), v?));
            }
        }
    }
    if let Some(info) = &script_info {
        let mut setters: Vec<(&String, &String)> = cx.setters.iter().collect();
        setters.sort();
        let setters: Vec<String> = setters.iter().map(|(f, st)| format!("{} to {}", swift_str(f), swift_str(st))).collect();
        let mut names: Vec<&String> = cx.names.keys().collect();
        names.sort();
        let names: Vec<String> = names.iter().map(|n| swift_str(n)).collect();
        fields.push(format!(
            "    val __script = JSScript({{ {}.ex(\"__setup\") }}, listOf<String>({}), listOf<Pair<String, String>>({}))",
            info.ident,
            names.join(", "),
            setters.join(", ")
        ));
    }
    let uses_live = !script_mode && script.setup_content.iter().any(|c| c.contains(".listen("));
    if uses_live {
        fields.push("    val __live = SaolaLive()".into());
    }
    let has_children = super::super::contains_children(&nodes);
    if has_children {
        params.push("children: @Composable () -> Unit = {}".into());
    }

    // ───── thân ─────
    let title_arg = match &title {
        Some(t) => format!("title = {}", cx.expr(t)?),
        None => "title = \"\"".to_string(),
    };
    let mut all_css: Vec<&str> = css.to_vec();
    all_css.extend(layout_css.iter().map(String::as_str));
    if !parts.style.trim().is_empty() {
        all_css.push(&parts.style);
    }
    // một thân cho mỗi khoảng bề rộng của `@media`; khoảng nào ra mã y hệt khoảng trước thì gộp
    let stylers: Vec<(f64, Option<Styler>)> = if all_css.is_empty() {
        vec![(0.0, None)]
    } else {
        Styler::widths(&all_css).into_iter().map(|w| (w, Some(Styler::at(&all_css, w)))).collect()
    };
    let mut layouts: Vec<(f64, Vec<String>)> = Vec::new();
    let mut shell_args = String::new();
    for (width, styler) in &stylers {
        let mut em = Emit {
            cx: &mut cx,
            form_submit: None,
            label_name: None,
            in_form: false,
            sty: styler.as_ref(),
            stack: Vec::new(),
            parent: Parent { flow: Flow::Block, stretch: true, overlay: false },
            sib: Sib::default(),
            last_info: None,
            last_mb: 0.0,
            pending_repeat: None,
            floats: None,
            depth: 0,
        };
        let mut root_mods: Vec<String> = Vec::new();
        let mut root_kv: Vec<String> = Vec::new();
        if let Some(st) = em.sty {
            em.stack = st.roots();
            let root = Parent { flow: Flow::Block, stretch: true, overlay: false };
            let html = st.look(&em.stack[0], root, None, "html");
            let body = st.look(&em.stack[1], root, None, "body");
            root_kv.extend(html.text.iter().cloned());
            root_kv.extend(body.text.iter().cloned());
            root_mods.extend(body.boxed.iter().filter(|m| !m.starts_with(".background(") && !m.starts_with(".fillMax") && !m.starts_with(".width") && !m.starts_with(".height")).cloned());
            root_mods.extend(body.outer.iter().filter(|m| !m.starts_with(".fillMax") && !m.starts_with(".wrapContent")).cloned());
            if st.has_user_css && layouts.is_empty() {
                shell_args = format!(", padded = false{}", st.page_background(&em.stack).map(|c| format!(", background = {c}")).unwrap_or_default());
            }
        }
        let wrap = em.sty.is_some();
        let content = em.nodes(&nodes, 0)?;
        let lines = if wrap {
            let m = chain(&root_mods);
            let mut col = vec![format!("{} {{", stack_head_kt(&crate::view::swift_style::Look::block(), &m))];
            col.extend(indent(content));
            col.push("}".into());
            wrap_text(&TextKv::parse(&root_kv), col)
        } else {
            content
        };
        if let Some(st) = styler {
            warnings.extend(st.warns.take());
        }
        if layouts.last().is_none_or(|(_, last)| *last != lines) {
            layouts.push((*width, lines));
        }
    }
    // ghi chú của lúc dựng (sự kiện/thẻ bị bỏ qua…): không im lặng, như bản SwiftUI
    warnings.extend(cx.notes.take());
    let declared = funcs.iter().map(|f| f.name.as_str()).chain(script_info.iter().flat_map(|i| i.names.iter().map(|(n, _)| n.as_str())));
    warnings.extend(super::dead_hooks(declared, &["mounted", "onMounted", "unmounted", "onUnmounted"]));
    warnings.sort();
    warnings.dedup();
    let shell_lines = if layouts.len() == 1 {
        layouts.remove(0).1
    } else {
        let mut pick = vec!["val __w = androidx.compose.ui.platform.LocalConfiguration.current.screenWidthDp".to_string()];
        for (i, (width, lines)) in layouts.iter().enumerate().rev() {
            let head = if i == 0 { "} else {".to_string() } else { format!("{}if (__w >= {width}) {{", if i + 1 == layouts.len() { "" } else { "} else " }) };
            pick.push(head);
            pick.extend(indent(lines.clone()));
        }
        pick.push("}".into());
        pick
    };

    let shell_lines = split_large(shell_lines, &mut warnings)?;

    let mut out = format!("// Sinh bởi rust-saoc view-compose từ {source}. Đừng sửa: sửa view .sao.\npackage {package}\n\n{IMPORTS}\n");
    out.push_str(&format!("internal class {name}Model({}) {{\n", ctor.join(", ")));
    for f in &fields {
        out.push_str(f);
        out.push('\n');
    }
    // hàm của <script setup>; `declare function` do `*.native.kt` cài tay
    let mut methods = Vec::new();
    for f in &funcs {
        if f.body.is_some() {
            if !fields.is_empty() || !methods.is_empty() {
                methods.push(String::new());
            }
            methods.extend(cx.method(f).map_err(|e| match e {
                ViewError::Unsupported(m) => ViewError::Unsupported(format!("hàm `{}`: {m}", f.name)),
                other => other,
            })?);
        }
    }
    for m in &methods {
        out.push_str(m);
        out.push('\n');
    }
    out.push_str("}\n\n@Composable\n");
    out.push_str(&format!("fun {name}({}) {{\n", params.join(", ")));
    out.push_str(&format!("    val m = remember {{ {name}Model({}) }}\n", ctor_args.join(", ")));
    for b in &binds {
        out.push_str(b);
        out.push('\n');
    }
    out.push_str("    val scope = rememberCoroutineScope()\n");
    if let Some(info) = &script_info {
        let (mut gets, mut sets) = (Vec::new(), Vec::new());
        let mut keys: Vec<&String> = cx.names.keys().collect();
        keys.sort();
        for n in keys {
            let (kind, ty) = cx.names[n];
            let id = ident(n);
            gets.push(format!("{} to {{ {} }}", swift_str(n), coerce(&format!("m.{id}"), ty, Ty::Val)?));
            if kind == Kind::State {
                sets.push(format!("{} to {{ __v: SaolaValue -> m.{id} = {} }}", swift_str(n), coerce("__v", Ty::Val, ty)?));
            }
        }
        out.push_str("    val __script = m.__script\n");
        out.push_str(&format!("    __script.bind(mapOf<String, () -> SaolaValue>({}), mapOf<String, (SaolaValue) -> Unit>({}))\n", gets.join(", "), sets.join(", ")));
        let hook = |names: &[&str]| info.names.iter().find(|(n, _)| names.contains(&n.as_str()));
        if let Some((n, _)) = hook(&["mounted", "onMounted"]) {
            out.push_str(&format!("    LaunchedEffect(Unit) {{ JSBridge.launch(__script.ex({})) }}\n", swift_str(n)));
        }
        if let Some((n, _)) = hook(&["unmounted", "onUnmounted"]) {
            out.push_str(&format!("    DisposableEffect(Unit) {{ onDispose {{ JSBridge.launch(__script.ex({})) }} }}\n", swift_str(n)));
        }
    }
    if let Some(f) = funcs.iter().find(|f| matches!(f.name.as_str(), "mounted" | "onMounted") && f.params.is_empty() && f.body.is_some()) {
        out.push_str(&format!("    LaunchedEffect(Unit) {{ m.{}() }}\n", ident(&f.name)));
    }
    if let Some(f) = funcs.iter().find(|f| matches!(f.name.as_str(), "unmounted" | "onUnmounted") && f.params.is_empty() && f.body.is_some()) {
        let call = if f.is_async {
            format!("scope.launch {{ runCatching {{ m.{}() }} }}", ident(&f.name))
        } else {
            format!("m.{}()", ident(&f.name))
        };
        out.push_str(&format!("    DisposableEffect(Unit) {{ onDispose {{ {call} }} }}\n"));
    }
    if uses_live {
        out.push_str("    SaolaLiveEffect(m.__live)\n");
    }
    out.push_str(&format!("    SaolaShell({title_arg}{shell_args}{}) {{\n", super::full_screen_arg()));
    for line in indent(indent(shell_lines)) {
        out.push_str(&line);
        out.push('\n');
    }
    out.push_str("    }\n}\n");
    if !has_children {
        out.push_str(&format!("\n/** Màn của route dựng từ dữ liệu trang server gửi (`@props` của handler). */\n@Composable\nfun {name}Page(d: SaolaValue) {{\n    {name}({})\n}}\n", page_args.join(", ")));
    }
    let out = super::splice_lib_imports(out, "import dev.saola.saolanative.*\n");
    Ok(SwiftOutput { code: out, warnings })
}

/// Bảng route và màn hình cho Kotlin (đối ứng `routes_swift`): `SaolaGenerated.boot()` đăng ký route, `Screen(route)` dựng màn hình theo tên.
pub fn routes_kotlin(json: &str, context: &str, source: &str, package: &str) -> Result<String, String> {
    let root: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("dist-runtime.json: {e}"))?;
    let ctx = root.get(context).ok_or_else(|| format!("dist-runtime.json không có context `{context}`"))?;
    let routes = ctx.get("routes").and_then(|r| r.as_array()).ok_or("thiếu `routes`")?;
    let mut table: Vec<(String, String, String)> = Vec::new();
    for r in routes {
        if let (Some(n), Some(path)) = (r["name"].as_str(), r["path"].as_str()) {
            table.push((n.to_string(), context.to_string(), path.to_string()));
        }
    }
    if let Some(links) = ctx["href"]["links"].as_object() {
        for (name, v) in links {
            if let (Some(c), Some(path)) = (v[0].as_str(), v[1].as_str()) {
                if !table.iter().any(|(n, _, _)| n == name) {
                    table.push((name.clone(), c.to_string(), path.to_string()));
                }
            }
        }
    }
    let primary = ctx["href"]["primary"].as_str().unwrap_or("");
    set_kotlin(true);
    let _guard = KtGuard;
    let q = |s: &str| swift_str(s);
    let first = super::initial_route(routes).ok_or_else(|| format!("context `{context}` chưa có route trang nào"))?;
    let mut out = format!("// Sinh bởi rust-saoc native-routes từ {source} (context {context}). Đừng sửa.\npackage {package}\n\nimport androidx.compose.runtime.Composable\nimport dev.saola.saolanative.*\n\nobject SaolaGenerated {{\n    val initial = {}\n\n", q(first));
    out.push_str(&format!("    /** `apiURL`: gốc của route context `api` (mặc định là địa chỉ chính trong cấu hình dist). */\n    fun boot(apiURL: String = {}) {{\n        SaolaRoutes.apiURL = apiURL\n        SaolaRoutes.register(mapOf(\n", q(primary)));
    for (name, c, path) in &table {
        out.push_str(&format!("            {} to ({} to {}),\n", q(name), q(c), q(path)));
    }
    // Bảng ngôn ngữ nhúng lúc build (`dist.locales`), như `routes_swift`: app native không có gì khác để nạp `text()` và locale.
    let i18n = ctx["i18n"].as_object().filter(|c| c.get("catalogs").and_then(|c| c.as_object()).is_some_and(|c| !c.is_empty()));
    let boot_i18n = if i18n.is_some() { "        runCatching { SaolaApp.i18n.applyLanguageConfig(SaolaValue.parse(i18nJSON)) }\n" } else { "" };
    let icons = super::ICON_SYMBOLS.with(|t| t.borrow().clone());
    let boot_icons = if icons.is_empty() {
        String::new()
    } else {
        let rows: Vec<String> = icons.iter().map(|(id, (vb, svg))| format!("            {} to ({} to {}),", q(id), q(vb), q(svg))).collect();
        format!("        SaolaIcons.register(mapOf(\n{}\n        ))\n", rows.join("\n"))
    };
    out.push_str(&format!("        ))\n        SaolaRouter.setInitial(initial)\n{boot_i18n}{boot_icons}    }}\n\n"));
    if let Some(config) = i18n {
        out.push_str(&format!("    private val i18nJSON = {}\n\n", q(&serde_json::Value::Object(config.clone()).to_string())));
    }
    out.push_str("    @Composable\n    fun Screen(route: SaolaRoute) {\n        when (route.name) {\n");
    let prefix = format!("{context}.");
    for r in routes {
        let (Some(name), Some(component)) = (r["name"].as_str(), r["component"].as_str()) else { continue };
        let view = view_struct_name(component.strip_prefix(&prefix).unwrap_or(component));
        out.push_str(&format!("            {} -> SaolaPageData(route) {{ d -> {view}Page(d) }}\n", q(name)));
    }
    out.push_str("            else -> SaolaMissingScreen(route)\n        }\n    }\n}\n");
    Ok(out)
}

impl Emit<'_> {
    pub(super) fn node_kt(&mut self, node: &Node, ind: usize) -> R<Vec<String>> {
        let p = pad(ind);
        match node {
            Node::Text(t) => {
                let text = collapse(&decode_entities(t)?);
                Ok(if text.is_empty() { vec![] } else { vec![format!("{p}Text(text = {})", swift_str(&text))] })
            }
            Node::Echo { expr, escaped } => {
                if !escaped {
                    self.cx.notes.borrow_mut().push(super::RAW_ECHO_NOTE.into());
                }
                Ok(vec![format!("{p}Text(text = saolaText({}))", self.cx.expr(expr)?)])
            }
            Node::If(block) => self.if_kt(block, ind),
            Node::Foreach(f) => self.foreach_kt(f, ind),
            Node::Element(e) => self.element(e, ind),
            Node::Section { .. } | Node::LongSection { .. } => Ok(vec![]),
            Node::Include(i) => self.include_kt(i, ind),
            Node::BlockOutlet(n) => unsupported(format!("@useBlock('{n}') chưa được điền (layout chưa giải)")),
            Node::Children => Ok(vec![format!("{p}children()")]),
            Node::Slot(n) => unsupported(format!("@slot('{n}') của component dự án trên native (chỉ component thư viện nhận slot có tên)")),
            Node::Fill { name, .. } => unsupported(format!("#slot=\"{name}\" ngoài thẻ component thư viện")),
            Node::Block { name, .. } => unsupported(format!("@block('{name}') còn sót")),
            Node::CaseMark(_) => unsupported("@case ngoài @switch"),
        }
    }

    fn if_kt(&mut self, block: &IfBlock, ind: usize) -> R<Vec<String>> {
        let p = pad(ind);
        let mut out = Vec::new();
        for (i, (cond, body)) in block.branches.iter().enumerate() {
            let cond = match (&block.switch, cond) {
                (Some(sw), Some(v)) => Some(Expr::Binary { op: BinaryOp::Eq, left: Box::new(sw.clone()), right: Box::new(v.clone()) }),
                (_, c) => c.clone(),
            };
            out.push(match (i, &cond) {
                (0, Some(c)) => format!("{p}if (saolaTruthy({})) {{", self.cx.expr(c)?),
                (_, Some(c)) => format!("{p}}} else if (saolaTruthy({})) {{", self.cx.expr(c)?),
                (_, None) => format!("{p}}} else {{"),
            });
            out.extend(self.nodes(body, ind + 1)?);
        }
        out.push(format!("{p}}}"));
        Ok(out)
    }

    fn foreach_kt(&mut self, f: &Foreach, ind: usize) -> R<Vec<String>> {
        if let Some(c) = &f.count {
            return self.count_loop_kt(f, c, ind);
        }
        let p = pad(ind);
        let source = self.cx.expr(&f.source)?;
        let item = ident(&f.item);
        self.cx.push_local(&f.item, Ty::Val);
        let key = match &f.key {
            Some(k) => format!(", key = {{ {item}: SaolaValue -> saolaKey({}) }}", self.cx.expr(k)?),
            None => String::new(),
        };
        let row = if self.depth == 0 { "row".to_string() } else { format!("row{}", self.depth) };
        let mut out = vec![format!("{p}for ({row} in saolaRows({source}{key})) {{"), format!("{p}    key({row}.key) {{"), format!("{p}        val {item} = {row}.value")];
        self.pending_repeat = Some((format!("{row}.index"), format!("saolaItems({source}).size")));
        self.depth += 1;
        out.extend(self.nodes(&f.children, ind + 2)?);
        self.pending_repeat = None;
        self.depth -= 1;
        self.cx.pop_local();
        out.push(format!("{p}    }}"));
        out.push(format!("{p}}}"));
        Ok(out)
    }

    fn count_loop_kt(&mut self, f: &Foreach, c: &super::super::CountLoop, ind: usize) -> R<Vec<String>> {
        let p = pad(ind);
        let num = |e: &Expr| -> R<String> {
            let (code, ty) = self.cx.tx(e)?;
            coerce(&code, ty, Ty::Num)
        };
        let (a, b) = (num(&c.start)?, num(&c.end)?);
        let range = format!("saolaRange({a}, {b}{})", if c.op == "<=" { ", inclusive = true" } else { "" });
        let item = ident(&f.item);
        let n = if self.depth == 0 { "n".to_string() } else { format!("n{}", self.depth) };
        self.cx.push_local(&f.item, Ty::Num);
        let mut out = vec![format!("{p}for (({n}, {item}Index) in {range}.withIndex()) {{"), format!("{p}    key({n}) {{"), format!("{p}        val {item} = {item}Index.toDouble()")];
        self.pending_repeat = Some((n.clone(), format!("{range}.size")));
        self.depth += 1;
        let body = self.nodes(&f.children, ind + 2);
        self.pending_repeat = None;
        self.depth -= 1;
        self.cx.pop_local();
        out.extend(body?);
        out.push(format!("{p}    }}"));
        out.push(format!("{p}}}"));
        Ok(out)
    }

    fn include_kt(&mut self, i: &super::super::Include, ind: usize) -> R<Vec<String>> {
        let p = pad(ind);
        let Expr::Str(path) = &i.path else { return unsupported("@include với đường dẫn động") };
        if let Some((lib, c)) = super::super::uilib::by_view(path) {
            return self.library_call(&lib, &c, i, ind);
        }
        if let Some((name, _)) = i.listeners.first() {
            return unsupported(format!("{name} (callback con→cha của @include, N5)"));
        }
        let mut args = Vec::new();
        // như SwiftUI: đối số theo kiểu prop khai báo của con (`current: string` nhận `page.slug` → chuỗi), prop không khai báo bỏ qua
        let known = crate::view::swift::COMPONENT_PROPS.with(|m| m.borrow().get(&view_struct_name(path)).cloned());
        for (k, e) in &i.data {
            let v = match known.as_ref().map(|props| props.iter().find(|(n, _)| n == k).map(|(_, t)| *t)) {
                Some(Some(want)) => {
                    let (c, ct) = self.cx.tx(e)?;
                    coerce(&c, ct, want)?
                }
                Some(None) => {
                    self.cx.notes.borrow_mut().push(format!("<{}> không khai báo prop `{k}`: bị bỏ qua", view_struct_name(path)));
                    continue;
                }
                None => self.cx.expr(e)?,
            };
            args.push(format!("{} = {v}", ident(k)));
        }
        if let Some(st) = self.sty {
            if st.has_user_css {
                st.warns.add("CSS: selector theo quan hệ cha–con không đi qua ranh giới component (@include/thẻ component)");
            }
        }
        let call = format!("{}({})", view_struct_name(path), args.join(", "));
        if i.children.is_empty() {
            return Ok(vec![format!("{p}{call}")]);
        }
        let mut v = vec![format!("{p}{call} {{")];
        v.extend(self.nodes(&i.children, ind + 1)?);
        v.push(format!("{p}}}"));
        Ok(v)
    }

    /// `::before`/`::after` (con ảo): ô nền/viền (`content: ""`) hoặc chữ.
    pub(super) fn pseudo_lines_kt(&self, n: &StyleNode, which: &str, parent: Parent, ind: usize) -> Vec<String> {
        let Some(st) = self.sty else { return vec![] };
        let Some(pn) = st.pseudo(&self.stack, n, which) else { return vec![] };
        let look = st.look(&pn, parent, None, "");
        if look.hidden.as_deref() == Some("true") {
            return vec![];
        }
        let p = pad(ind);
        let content = pn.comp.base("content", Scheme::Light).unwrap_or_default();
        let content = content.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
        let mut mods: Vec<String> = look.boxed.clone();
        mods.extend(look.outer.iter().cloned());
        let lines = if content.is_empty() {
            if !look.boxed.iter().any(|m| m.starts_with(".width") || m.starts_with(".height") || m.starts_with(".fillMax")) {
                return vec![];
            }
            vec![format!("{p}Box(modifier = {})", chain(&mods))]
        } else {
            vec![text_call(&swift_str(&content), &TextKv::parse(&look.text), &mods, &p)]
        };
        wrap_hidden(lines, &look.hidden, ind)
    }

    /// Ngăn xếp (Column/Row) chứa con của `e`, kèm môi trường chữ của nó.
    fn stack_kt(&mut self, e: &Element, node: Option<&StyleNode>, look: &Look, mods: &[String], ind: usize) -> R<Vec<String>> {
        // nhãn nút đi qua đây không kèm hộp (`clone_layout`): không có mép để neo
        let boxed = !mods.is_empty() || look.styled;
        let (inner, floats) = if boxed { self.children_and_floats(e, node, look, ind + 1)? } else { (self.children_of(e, node, Some(look), ind + 1)?, vec![]) };
        // con `position: absolute` phủ lên hộp: đệm của hộp thuộc về cột nội dung, vì mép neo tính từ mép hộp
        let own = look.boxed.first().filter(|m| !floats.is_empty() && m.starts_with(".padding(") && mods.first() == Some(m)).map_or(0, |_| 1);
        let mut column = if floats.is_empty() { mods } else { &mods[..own] }.to_vec();
        // `weight` của Compose bằng 0 khi cột cao tự do (trang cuộn); CSS cho con `flex: 1` cao bằng nội dung
        let near = pad(ind + 4);
        if look.flow == Flow::Col && inner.iter().any(|l| !l.starts_with(&near) && l.contains(".weight(1f)")) {
            column.insert(0, ".saolaAutoHeight()".into());
        }
        let mut v = vec![format!("{}{} {{", pad(ind), stack_head_kt(look, &chain(&column)))];
        v.extend(inner);
        v.push(format!("{}}}", pad(ind)));
        if !floats.is_empty() {
            let m = chain(&mods[own..]);
            let m = if m.is_empty() { String::new() } else { format!("modifier = {m}, ") };
            v = super::indent(v);
            v.insert(0, format!("{}Box({m}propagateMinConstraints = true) {{", pad(ind)));
            v.extend(floats);
            v.push(format!("{}}}", pad(ind)));
        }
        Ok(wrap_text_at(&TextKv::parse(&look.text), v, ind))
    }

    /// Thân `buildAnnotatedString` cho đoạn chữ có thẻ inline; `None` khi có thứ `AnnotatedString` không vẽ được
    /// (`@for`, `<a>` không `href` hoặc có hộp riêng, thẻ có sự kiện hay đã đổi thành khối) để gọi đường dựng khối.
    fn rich_kt(&mut self, parent: Option<&StyleNode>, children: &[Node], ind: usize) -> R<Option<Vec<String>>> {
        let p = pad(ind);
        let mut out = Vec::new();
        let saved = self.stack.len();
        if let Some(n) = parent {
            self.stack.push(StyleNode { info: n.info.clone(), comp: n.comp.clone() });
        }
        let mut complete = true;
        for c in children {
            match c {
                Node::Text(t) => {
                    let mut flat = decode_entities(t)?.split(char::is_whitespace).collect::<Vec<_>>().join(" ");
                    while flat.contains("  ") {
                        flat = flat.replace("  ", " ");
                    }
                    if !(flat.is_empty() || (flat.trim().is_empty() && t.contains('\n'))) {
                        out.push(format!("{p}append({})", super::swift_str(&flat)));
                    }
                }
                Node::Echo { .. } => {
                    if let Some(t) = self.text_of(std::slice::from_ref(c))? {
                        out.push(format!("{p}append({t})"));
                    }
                }
                Node::Element(e) if e.tag == "br" => out.push(format!("{p}append(\"\\n\")")),
                Node::If(b) if b.switch.is_none() => {
                    for (i, (cond, nodes)) in b.branches.iter().enumerate() {
                        let Some(inner) = self.rich_kt(None, nodes, ind + 1)? else {
                            complete = false;
                            break;
                        };
                        let head = match cond {
                            Some(c) => format!("if (saolaTruthy({})) {{", self.cx.expr(c)?),
                            None => "{".into(),
                        };
                        out.push(if i == 0 { format!("{p}{head}") } else { format!("{p}}} else {head}") });
                        out.extend(inner);
                    }
                    if !complete {
                        break;
                    }
                    out.push(format!("{p}}}"));
                }
                // đang dựng chữ, không phải composable: không `key()`
                Node::Foreach(f) if f.count.is_none() => {
                    let row = if self.depth == 0 { "row".to_string() } else { format!("row{}", self.depth) };
                    out.push(format!("{p}for ({row} in saolaRows({})) {{", self.cx.expr(&f.source)?));
                    out.push(format!("{p}    val {} = {row}.value", ident(&f.item)));
                    self.cx.push_local(&f.item, Ty::Val);
                    self.depth += 1;
                    let inner = self.rich_kt(None, &f.children, ind + 1);
                    self.depth -= 1;
                    self.cx.pop_local();
                    let Some(inner) = inner? else {
                        complete = false;
                        break;
                    };
                    out.extend(inner);
                    out.push(format!("{p}}}"));
                }
                Node::Element(e) if e.events.is_empty() && (e.tag != "a" || e.attrs.iter().any(|a| a.name == "href")) => {
                    let mut link = (e.tag == "a").then_some((None, None));
                    let mut kv = TextKv::default();
                    let mut node = None;
                    if let Some(st) = self.sty {
                        let n = st.node(&self.stack, self.elem_info(e)?);
                        if !st.is_inline(&n) {
                            complete = false;
                            break;
                        }
                        let look = st.look(&n, self.parent, None, &e.tag);
                        // liên kết có nền, viền, đệm (chip, nút): một đoạn chữ không vẽ được hộp
                        if link.is_some() && !look.boxed.is_empty() {
                            complete = false;
                            break;
                        }
                        link = link.map(|_| st.link_look(&n));
                        kv = TextKv::parse(&look.text);
                        node = Some(n);
                    }
                    let tag_default = match e.tag.as_str() {
                        "strong" | "b" => Some(("fontWeight", "FontWeight.Bold")),
                        "em" | "i" => Some(("fontStyle", "FontStyle.Italic")),
                        "code" | "kbd" | "samp" => Some(("fontFamily", "FontFamily.Monospace")),
                        "u" | "ins" => Some(("underline", "true")),
                        "s" | "del" => Some(("strike", "true")),
                        _ => None,
                    };
                    if let Some((k, v)) = tag_default.filter(|(k, _)| kv.get(k).is_none()) {
                        kv.0.push((k.into(), v.into()));
                    }
                    let mut args = kv.style_args();
                    args.retain(|a| !a.starts_with("lineHeight") && !a.starts_with("textAlign"));
                    if let Some(color) = kv.get("color") {
                        args.push(format!("color = {color}"));
                    }
                    let Some(inner) = self.rich_kt(node.as_ref(), &e.children, ind + 1)? else {
                        complete = false;
                        break;
                    };
                    if let Some((color, underline)) = link {
                        // CSS không nói gì về màu, gạch chân của `<a>`: giữ dáng liên kết của hệ thống như bản SwiftUI
                        let color = color.unwrap_or_else(|| "MaterialTheme.colorScheme.primary".into());
                        args.retain(|a| !a.starts_with("color = ") && !a.starts_with("textDecoration"));
                        args.push(format!("color = {color}"));
                        if underline != Some(false) {
                            args.push("textDecoration = TextDecoration.Underline".into());
                        }
                        out.push(format!("{p}withLink(LinkAnnotation.Clickable(\"link\", TextLinkStyles(SpanStyle({}))) {{ {} }}) {{", args.join(", "), self.link_action(e)?));
                        out.extend(inner);
                        out.push(format!("{p}}}"));
                    } else if args.is_empty() {
                        out.extend(inner);
                    } else {
                        out.push(format!("{p}withStyle(SpanStyle({})) {{", args.join(", ")));
                        out.extend(inner);
                        out.push(format!("{p}}}"));
                    }
                }
                _ => {
                    complete = false;
                    break;
                }
            }
        }
        self.stack.truncate(saved);
        Ok(complete.then_some(out))
    }

    /// Ô nhập không `@bind`: giá trị từ `value="{{ … }}"`/`@checked(…)`, thay đổi chạy `@input`/`@change` với `event.target`.
    fn controlled_field_kt(&self, e: &Element, p: &str, kv: &TextKv, mods: &[String], disabled: Option<&str>, project_css: bool, labelled: bool) -> R<Vec<String>> {
        let kind = self.attr(e, "type")?.unwrap_or_else(|| "\"text\"".into());
        let toggle = is_toggle(&kind, e);
        let mut entry = None;
        // đầu dòng của ô tự giữ chữ (`SaolaField`): view không khai `value` hoặc không nghe `@input`/`@change`
        let mut own = None;
        let mut args = if toggle {
            let (checked, set) = self.toggle_state_kt(e)?;
            entry = self.form_value(e, "", Some(&checked))?;
            vec![format!("checked = {checked}"), if labelled { "onCheckedChange = null".into() } else { format!("onCheckedChange = {{ __v -> {set} }}") }]
        } else {
            let given = self.field_value(e)?;
            let set = self.change_kt(e, "JSBridge.event(value = __v)")?;
            let placeholder = self.attr(e, "placeholder")?.unwrap_or_else(|| "\"\"".into());
            let keep = given.is_none() || set.is_empty();
            let value = given.unwrap_or_else(|| "\"\"".into());
            let mut a = if keep {
                let name = self.attr(e, "name")?.map(|n| format!(", name = {n}")).unwrap_or_default();
                let heard = if set.is_empty() { String::new() } else { format!(", onInput = {{ __v -> {set} }}") };
                own = Some(format!("SaolaField(value = {value}{name}{heard}) {{ __text, __type -> "));
                vec!["value = __text".into(), "onValueChange = __type".into()]
            } else {
                entry = self.form_value(e, &value, None)?;
                vec![format!("value = {value}"), format!("onValueChange = {{ __v -> {set} }}")]
            };
            a.push(format!("placeholder = {placeholder}"));
            if kind == "\"password\"" {
                a.push("password = true".into());
            } else if matches!(kind.as_str(), "\"email\"" | "\"url\"" | "\"number\"" | "\"tel\"") {
                a.push(format!("inputType = {kind}"));
            }
            a.push(format!("plain = {project_css}"));
            let ta = kv.text_args();
            if !ta.is_empty() {
                a.push(format!("textStyle = TextStyle({})", ta.join(", ")));
            }
            a.extend(self.enter_kt(e)?);
            a
        };
        if let Some(d) = disabled {
            args.push(format!("enabled = !{d}"));
        }
        let m = chain(mods);
        if !m.is_empty() {
            args.push(format!("modifier = {m}"));
        }
        let call = if toggle { toggle_kt(&kind, project_css) } else { "SaolaTextField" };
        let mut v = form_value_kt(p, entry);
        v.push(match own {
            Some(head) => format!("{p}{head}{call}({}) }}", args.join(", ")),
            None => format!("{p}{call}({})", args.join(", ")),
        });
        Ok(v)
    }

    /// Ô tích: (trạng thái, lệnh khi đổi với `__v` là trạng thái mới).
    fn toggle_state_kt(&self, e: &Element) -> R<(String, String)> {
        if let Some(b) = &e.bind {
            let b = ident(b);
            return Ok((format!("m.{b}"), format!("m.{b} = __v")));
        }
        let checked = match e.props.iter().find(|x| x.name == "checked") {
            Some(prop) => format!("saolaTruthy({})", self.cx.expr(&prop.expr)?),
            None => match e.attrs.iter().find(|a| a.name == "checked").map(|a| &a.value) {
                Some(crate::view::AttrValue::Binding(t)) => match t.parts.as_slice() {
                    [TemplatePart::Expr(x)] => format!("saolaTruthy({})", self.cx.expr(x)?),
                    _ => return unsupported("checked=\"…\" chỉ nhận một biểu thức {{ }}"),
                },
                Some(crate::view::AttrValue::True) => "true".into(),
                _ => "false".into(),
            },
        };
        Ok((checked, self.change_kt(e, "JSBridge.event(checked = __v)")?))
    }

    /// `<label>` bọc ô tích: cả nhãn là một ô tích, như trình duyệt; trình đọc màn hình đọc chữ của nhãn cùng trạng thái.
    fn label_toggle_kt(&self, label: &Element) -> R<Option<String>> {
        let Some(field) = self.label_toggle(label)? else { return Ok(None) };
        let (checked, set) = self.toggle_state_kt(field)?;
        let enabled = self.disabled_kt(field)?.map_or("true".into(), |d| format!("!{d}"));
        let role = if self.attr(field, "type")?.as_deref() == Some("\"radio\"") { "RadioButton" } else { "Checkbox" };
        Ok(Some(format!(".toggleable(value = {checked}, enabled = {enabled}, role = Role.{role}, onValueChange = {{ __v -> {set} }})")))
    }

    fn disabled_kt(&self, e: &Element) -> R<Option<String>> {
        Ok(match e.disabled() {
            Some(Some(x)) => Some(format!("saolaTruthy({})", self.cx.expr(x)?)),
            Some(None) => Some("true".into()),
            None => None,
        })
    }

    /// Phím Enter: `<textarea>` xuống dòng, ô một dòng thì gửi form chứa nó.
    fn enter_kt(&self, e: &Element) -> R<Option<String>> {
        let area = e.tag == "textarea";
        let submit = if area { self.area_enter(e)? } else { self.form_submit.clone() }.map(|submit| format!("onSubmit = {{ {submit} }}"));
        let args: Vec<String> = area.then(|| "multiline = true".to_string()).into_iter().chain(submit).collect();
        Ok((!args.is_empty()).then(|| args.join(", ")))
    }

    fn change_kt(&self, e: &Element, event: &str) -> R<String> {
        *self.cx.event_code.borrow_mut() = Some(event.to_string());
        let a = self.handler(e, "input");
        let b = self.handler(e, "change");
        *self.cx.event_code.borrow_mut() = None;
        Ok([a?, b?].into_iter().flatten().collect::<Vec<_>>().join("; "))
    }

    pub(super) fn element_kt(&mut self, e: &Element, ind: usize) -> R<Vec<String>> {
        let p = pad(ind);
        if e.transition.is_some() {
            return unsupported("@transition");
        }
        let sty = self.sty;
        let project_css = sty.is_some_and(|s| s.has_user_css);
        let (node, look) = match sty {
            Some(st) => {
                let info = self.elem_info(e)?;
                let node = st.node(&self.stack, info);
                let look = st.look(&node, self.parent, self.sib.prev_mb, &e.tag);
                (Some(node), Some(look))
            }
            None => (None, None),
        };
        if let (Some(n), Some(l)) = (&node, &look) {
            self.last_info = Some(n.info.clone());
            self.last_mb = l.margin_bottom;
        }
        let has_pseudo = match (&node, sty) {
            (Some(n), Some(st)) => st.pseudo(&self.stack, n, "before").is_some() || st.pseudo(&self.stack, n, "after").is_some(),
            _ => false,
        };
        let mut behaviour: Vec<String> = Vec::new();
        let disabled = self.disabled_kt(e)?;
        let labelled = e.tag == "input" && self.label_name.take().is_some();
        if let Some(label) = self.attr(e, "aria-label")? {
            behaviour.push(format!(".semantics {{ contentDescription = {label} }}"));
        }
        for prop in &e.props {
            match prop.name.as_str() {
                "disabled" => {}
                // ô nhập điều khiển đọc `@checked` ở nhánh riêng; `<select>` chọn theo `value` nên `@selected` thừa
                "checked" if e.tag == "input" => {}
                "selected" if e.tag == "option" => {}
                other => return unsupported(format!("@{other}(…) trên <{}>", e.tag)),
            }
        }
        let own_kv = TextKv::parse(&look.as_ref().map(|l| l.text.clone()).unwrap_or_default());
        let mut style_mods: Vec<String> = Vec::new();
        if let Some(l) = &look {
            style_mods.extend(l.boxed.iter().cloned());
            style_mods.extend(l.outer.iter().cloned());
        }
        let tag = e.tag.as_str();
        let lines: Vec<String> = match tag {
            "button" | "a" => {
                let action = match self.handler(e, "click")? {
                    None if tag == "a" => self.link_action(e)?,
                    Some(_) if tag == "a" && self.link_follows(e)? => self.link_click(e)?,
                    Some(a) => a,
                    // như HTML: `<button>` không ghi `type` là nút gửi của form đang mở
                    None if self.attr(e, "type")?.is_none_or(|t| t == "\"submit\"") => self.form_submit.clone().unwrap_or_default(),
                    None => String::new(),
                };
                let enabled = disabled.as_ref().map(|d| format!("!{d}")).unwrap_or_else(|| "true".into());
                let text = self.text_of(&e.children)?;
                // nhãn: chữ trần, hoặc ngăn xếp flex (display:flex / ::before / ::after / con là phần tử)
                let label: Vec<String> = match (&look, text) {
                    (Some(l), Some(t)) if l.flow == Flow::Block && !has_pseudo => vec![text_call(&t, &own_kv, &[], &p_in(ind + 1))],
                    (Some(l), text) => {
                        if let (Some(t), true) = (text.as_ref(), has_pseudo) {
                            // chữ + pseudo: dựng nhóm tay để pseudo đứng trước/sau chữ
                            let parent = Parent { flow: l.flow, stretch: false, overlay: false };
                            let n = node.as_ref().unwrap();
                            let mut g = self.pseudo_lines_kt(n, "before", parent, ind + 2);
                            g.push(text_call(t, &TextKv::default(), &[], &p_in(ind + 2)));
                            g.extend(self.pseudo_lines_kt(n, "after", parent, ind + 2));
                            let head = if l.flow == Flow::Block { stack_head_kt(&crate::view::swift_style::Look::row(), "") } else { stack_head_kt(l, "") };
                            let mut v = vec![format!("{}{head} {{", p_in(ind + 1))];
                            v.extend(g);
                            v.push(format!("{}}}", p_in(ind + 1)));
                            wrap_text_at(&own_kv, v, ind + 1)
                        } else {
                            let lc = l.clone_layout();
                            let mut v = self.stack_kt(e, node.as_ref(), &lc, &[], ind + 1)?;
                            if !own_kv.0.is_empty() {
                                v = wrap_text_at(&own_kv, v, ind + 1);
                            }
                            v
                        }
                    }
                    (None, Some(t)) => vec![text_call(&t, &TextKv::default(), &[], &p_in(ind + 1))],
                    (None, None) => self.nodes(&e.children, ind + 1)?,
                };
                if project_css {
                    let boxed = look.as_ref().map(|l| l.boxed.clone()).unwrap_or_default();
                    let outer = look.as_ref().map(|l| l.outer.clone()).unwrap_or_default();
                    let mut all = boxed;
                    all.push(format!(".clickable(enabled = {enabled}, onClick = {{ {action} }})"));
                    all.extend(outer);
                    all.extend(behaviour.iter().cloned());
                    // nút HTML căn nội dung giữa theo chiều dọc; chiều ngang theo `align-items` của cột flex, không thì text-align
                    // (mặc định đầu dòng như bản SwiftUI)
                    let cross = look.as_ref().filter(|l| l.flow == Flow::Col).map(|l| l.cross);
                    let anchor = match (cross, own_kv.get("textAlign")) {
                        (Some(Align::Center), _) | (_, Some("TextAlign.Center")) => "Alignment.Center",
                        (Some(Align::End), _) | (_, Some("TextAlign.End")) => "Alignment.CenterEnd",
                        _ => "Alignment.CenterStart",
                    };
                    let mut v = vec![format!("{p}Box(modifier = {}, contentAlignment = {anchor}) {{", chain(&all))];
                    v.extend(label);
                    v.push(format!("{p}}}"));
                    return Ok(placed(v, &look, ind));
                }
                let mut head = format!("{p}TextButton(onClick = {{ {action} }}");
                if disabled.is_some() {
                    head.push_str(&format!(", enabled = {enabled}"));
                }
                if !behaviour.is_empty() {
                    head.push_str(&format!(", modifier = {}", chain(&behaviour)));
                }
                let mut v = vec![format!("{head}) {{")];
                v.extend(label);
                v.push(format!("{p}}}"));
                v
            }
            // `<textarea @bind>` (kể cả `contenteditable` + `data-native-model`) dùng cùng ô nhập
            "input" | "textarea" if e.bind.is_none() => {
                let mut all = style_mods.clone();
                all.extend(behaviour.iter().cloned());
                self.controlled_field_kt(e, &p, &own_kv, &all, disabled.as_deref(), project_css, labelled)?
            }
            "input" | "textarea" => {
                let Some(bound) = &e.bind else { return unsupported("<input> không có @bind") };
                if self.cx.state_ty(bound).is_none() {
                    return unsupported(format!("@bind({bound}): không phải @state"));
                }
                let kind = self.attr(e, "type")?.unwrap_or_else(|| "\"text\"".into());
                let b = ident(bound);
                let mut all = style_mods.clone();
                all.extend(behaviour.iter().cloned());
                let mut args: Vec<String>;
                let entry;
                let call = if kind == "\"checkbox\"" {
                    if self.cx.state_ty(bound) != Some(Ty::Bool) {
                        return unsupported(format!("@bind({bound}) với checkbox cần @state kiểu boolean"));
                    }
                    entry = self.form_value(e, "", Some(&format!("m.{b}")))?;
                    args = vec![format!("checked = m.{b}"), if labelled { "onCheckedChange = null".into() } else { format!("onCheckedChange = {{ m.{b} = it }}") }];
                    toggle_kt(&kind, project_css)
                } else {
                    if self.cx.state_ty(bound) != Some(Ty::Str) {
                        return unsupported(format!("@bind({bound}) cần @state kiểu string"));
                    }
                    let placeholder = self.attr(e, "placeholder")?.unwrap_or_else(|| "\"\"".into());
                    entry = self.form_value(e, &format!("m.{b}"), None)?;
                    args = vec![format!("value = m.{b}"), format!("onValueChange = {{ m.{b} = it }}"), format!("placeholder = {placeholder}")];
                    if let (Some(st), Some(n)) = (sty, &node) {
                        if let Some(c) = st.pseudo(&self.stack, n, hint_pseudo(e)).and_then(|pn| st.color_of(&pn)) {
                            args.push(format!("placeholderColor = {c}"));
                        }
                    }
                    if kind == "\"password\"" {
                        args.push("password = true".into());
                    } else if matches!(kind.as_str(), "\"email\"" | "\"url\"" | "\"number\"" | "\"tel\"") {
                        args.push(format!("inputType = {kind}"));
                    }
                    args.push(format!("plain = {project_css}"));
                    let ta = own_kv.text_args();
                    if !ta.is_empty() {
                        args.push(format!("textStyle = TextStyle({})", ta.join(", ")));
                    }
                    args.extend(self.enter_kt(e)?);
                    "SaolaTextField"
                };
                if let Some(d) = &disabled {
                    args.push(format!("enabled = !{d}"));
                }
                let m = chain(&all);
                if !m.is_empty() {
                    args.push(format!("modifier = {m}"));
                }
                let mut v = form_value_kt(&p, entry);
                v.push(format!("{p}{call}({})", args.join(", ")));
                v
            }
            "form" => {
                let saved = (self.form_submit.clone(), self.in_form);
                self.form_submit = self.submit_handler(e)?;
                self.in_form = self.form_submit.as_ref().is_some_and(|s| s.contains("form = __form"));
                let r = match (&look, &node) {
                    (Some(l), n) => {
                        let mut mods = style_mods.clone();
                        mods.extend(behaviour.iter().cloned());
                        self.stack_kt(e, n.as_ref(), l, &mods, ind)
                    }
                    (None, _) => self.nodes(&e.children, ind + 1).map(|inner| {
                        let mut v = vec![format!("{p}Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {{")];
                        v.extend(inner);
                        v.push(format!("{p}}}"));
                        v
                    }),
                };
                let r = r.map(|lines| self.form_scope(lines, ind));
                (self.form_submit, self.in_form) = saved;
                r?
            }
            _ if matches!(tag, "main" | "div" | "section" | "header" | "footer" | "nav" | "article" | "aside" | "ul" | "ol" | "fieldset" | "li" | "dl" | "details" | "figure" | "blockquote" | "hgroup" | "table" | "thead" | "tbody" | "tfoot" | "tr")
                || (matches!(tag, "span" | "p" | "td" | "th" | "dd" | "dt" | "figcaption") && self.text_of(&e.children)?.is_none()) => {
                let mut mods = style_mods.clone();
                // vùng bấm không phải nút (nền mờ, hàng danh sách…): chạm vào là chạy lệnh, nằm trong margin như nút
                if let Some(action) = self.handler(e, "click")? {
                    let at = look.as_ref().map_or(0, |l| l.boxed.len());
                    mods.insert(at, format!(".clickable(onClick = {{ {action} }})"));
                }
                mods.extend(behaviour.iter().cloned());
                // khung cuộn dọc: `overflow-y` trên con đã giãn (cần chiều cao có giới hạn) hoặc `data-native-scroll-if`
                if let Some(c) = self.cx.scroll_if(e)? {
                    mods.push(format!(".saolaScrollY(enabled = {c})"));
                } else if look.as_ref().is_some_and(|l| l.scroll_y) && mods.iter().any(|m| m.starts_with(".weight(") || m == ".fillMaxHeight()") {
                    let bottom = self.attr(e, "data-native-scroll")?.as_deref() == Some("\"bottom\"");
                    // `height: 100%` đặt ngoài khung cuộn: bên trong cao vô hạn nên `fillMaxHeight` không có tác dụng
                    let full = mods.iter().position(|m| m == ".fillMaxHeight()").map(|i| mods.remove(i));
                    mods.push(format!(".saolaScrollY(bottom = {bottom})"));
                    mods.extend(full);
                }
                // `<table>` thẳng cột: các ô là con phẳng của `SaolaTable`, `tr` chỉ đánh dấu đầu hàng
                let table = match tag {
                    "table" => Some("SaolaTable"),
                    "tr" => Some("SaolaTableRow"),
                    "thead" | "tbody" | "tfoot" => Some("SaolaTableGroup"),
                    _ => None,
                };
                if let Some(call) = table.filter(|_| look.as_ref().is_none_or(|l| super::table_flow(tag, l))) {
                    let inner = match &look {
                        Some(l) => self.children_of(e, node.as_ref(), Some(l), ind + 1)?,
                        None => self.nodes(&e.children, ind + 1)?,
                    };
                    let m = chain(&mods);
                    let args = if call == "SaolaTable" && !m.is_empty() { format!("(modifier = {m})") } else { String::new() };
                    let mut v = vec![format!("{p}{call}{args} {{")];
                    v.extend(inner);
                    v.push(format!("{p}}}"));
                    match &look {
                        Some(l) => wrap_text_at(&TextKv::parse(&l.text), v, ind),
                        None => v,
                    }
                } else {
                match &look {
                    Some(l) => match self.text_of(&e.children)?.filter(|_| !has_pseudo) {
                        Some(t) => vec![text_call(&t, &own_kv, &centered(Some(l), mods), &p)],
                        None => {
                            // một thẻ con đơn độc (chip mã, `nowrap`) vẫn dựng thành view để giữ hộp và luật xuống dòng của nó
                            let mixed = e.children.iter().filter(|c| !matches!(c, Node::Text(t) if t.trim().is_empty())).nth(1).is_some() || e.children.iter().any(|c| matches!(c, Node::Foreach(_)));
                            let paragraph = mixed && l.flow == Flow::Block && !has_pseudo && Self::inline_only(&e.children);
                            if let Some(spans) = paragraph.then(|| self.rich_kt(node.as_ref(), &e.children, ind + 2)).transpose()?.flatten() {
                                rich_text_call(spans, &own_kv, &mods, ind)
                            } else {
                            let mut v = self.stack_kt(e, node.as_ref(), l, &mods, ind)?;
                            if l.scroll_x && super::scrolls_x(&v, "softWrap = false") {
                                // cuộn là lớp trong cùng: nằm trong padding/khung
                                let mut inner = vec![".saolaScrollX()".to_string()];
                                inner.extend(mods.iter().cloned());
                                v = self.stack_kt(e, node.as_ref(), l, &inner, ind)?;
                            } else if l.scroll_x && let Some(min) = super::table_min_width(&v) {
                                let mut inner = vec![format!(".saolaScrollX(min = {min}.dp)")];
                                inner.extend(mods.iter().cloned());
                                v = self.stack_kt(e, node.as_ref(), l, &inner, ind)?;
                            }
                            v
                            }
                        }
                    },
                    None => {
                        let row = matches!(tag, "li" | "span" | "p") || e.classes.iter().any(|c| c == "row");
                        let inner = self.nodes(&e.children, ind + 1)?;
                        let m = chain(&mods);
                        let modifier = if m.is_empty() { String::new() } else { format!("modifier = {m}, ") };
                        let head = if row {
                            format!("Row({modifier}horizontalArrangement = Arrangement.spacedBy(12.dp), verticalAlignment = Alignment.CenterVertically)")
                        } else {
                            format!("Column({modifier}verticalArrangement = Arrangement.spacedBy(12.dp))")
                        };
                        let mut v = vec![format!("{p}{head} {{")];
                        v.extend(inner);
                        v.push(format!("{p}}}"));
                        v
                    }
                }
                }
            }
            "p" | "span" | "code" | "label" | "legend" | "small" | "strong" | "b" | "em" | "i" | "pre" | "td" | "th" | "caption" | "time" | "kbd" | "mark" | "abbr" | "cite" | "dt" | "dd" | "summary" | "figcaption" | "sub" | "sup" | "u" | "s" | "del" | "ins" | "q" | "samp" | "var" | "address" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let Some(text) = self.text_of(&e.children)? else {
                    let spans = if Self::inline_only(&e.children) { self.rich_kt(node.as_ref(), &e.children, ind + 2)? } else { None };
                    let mut mods = style_mods.clone();
                    if let Some(toggle) = self.label_toggle_kt(e)? {
                        // giữa hộp và margin, như `.clickable` của nút
                        mods.insert(look.as_ref().map_or(0, |l| l.boxed.len()), toggle);
                        self.label_name = Some(String::new());
                    }
                    mods.extend(behaviour.iter().cloned());
                    if let Some(spans) = spans {
                        return Ok(placed(rich_text_call(spans, &own_kv, &mods, ind), &look, ind));
                    }
                    // chữ trộn thẻ con không gộp được (`<h1><span>…<svg/></span>…</h1>`): xếp con theo dòng/cột như bản SwiftUI
                    let v = match &look {
                        Some(l) => self.stack_kt(e, node.as_ref(), l, &mods, ind)?,
                        None => {
                            let m = chain(&mods);
                            let modifier = if m.is_empty() { String::new() } else { format!("modifier = {m}, ") };
                            let head = if matches!(tag, "label" | "legend") { format!("Column({modifier}verticalArrangement = Arrangement.spacedBy(4.dp))") } else { format!("Row({modifier}horizontalArrangement = Arrangement.spacedBy(4.dp), verticalAlignment = Alignment.CenterVertically)") };
                            let mut v = vec![format!("{p}{head} {{")];
                            v.extend(self.nodes(&e.children, ind + 1)?);
                            v.push(format!("{p}}}"));
                            v
                        }
                    };
                    return Ok(placed(v, &look, ind));
                };
                let mut kv = own_kv.clone();
                if look.is_none() {
                    let defaults: &[&str] = match tag {
                        "code" => &["fontFamily=FontFamily.Monospace"],
                        "h1" => &["fontSize=34.0.sp", "fontWeight=FontWeight.Bold"],
                        "h2" => &["fontSize=28.0.sp", "fontWeight=FontWeight.Bold"],
                        "h3" => &["fontSize=22.0.sp", "fontWeight=FontWeight.Bold"],
                        "h4" | "h5" | "h6" | "legend" => &["fontSize=17.0.sp", "fontWeight=FontWeight.SemiBold"],
                        "small" => &["fontSize=12.0.sp"],
                        "label" => &["fontSize=15.0.sp", "fontWeight=FontWeight.SemiBold"],
                        "strong" | "b" => &["fontWeight=FontWeight.Bold"],
                        "em" | "i" => &["fontStyle=FontStyle.Italic"],
                        _ => &[],
                    };
                    let mut items: Vec<String> = defaults.iter().map(|s| s.to_string()).collect();
                    if e.attrs.iter().any(|a| a.name == "role") && self.attr(e, "role")?.as_deref() == Some("\"alert\"") {
                        items.push("color=Color.Red".into());
                    }
                    items.extend(kv.0.iter().map(|(k, v)| format!("{k}={v}")));
                    kv = TextKv::parse(&items);
                }
                let mut mods = style_mods.clone();
                if tag.starts_with('h') && tag.len() == 2 {
                    mods.push(".semantics { heading() }".into());
                }
                mods.extend(behaviour.iter().cloned());
                vec![text_call(&text, &kv, &centered(look.as_ref(), mods), &p)]
            }
            "svg" => {
                let stroke = node.as_ref().and_then(|n| sty.and_then(|st| st.stroke_width(n))).unwrap_or(2.0);
                let mut all = style_mods.clone();
                all.extend(behaviour.iter().cloned());
                let m = chain(&all);
                let modifier = if m.is_empty() { String::new() } else { format!(", modifier = {m}") };
                self.icon_id(e)?.map(|id| format!("{p}SaolaIcon({id}, strokeWidth = {stroke}f{modifier})")).into_iter().collect()
            }
            "select" => {
                let (value, set) = match &e.bind {
                    Some(b) if self.cx.state_ty(b) == Some(Ty::Str) => (format!("m.{}", ident(b)), format!("m.{} = __v", ident(b))),
                    Some(b) => return unsupported(format!("@bind({b}) trên <select> cần @state kiểu string")),
                    None => {
                        let given = self.attr(e, "value")?;
                        self.select_notes(e, given.is_some());
                        (given.unwrap_or_else(|| "\"\"".into()), self.change_kt(e, "JSBridge.event(value = __v)")?)
                    }
                };
                let mut all = style_mods.clone();
                all.extend(behaviour.iter().cloned());
                let mut args = vec![format!("value = {value}"), format!("onValueChange = {{ __v -> {set} }}")];
                if let Some(d) = &disabled {
                    args.push(format!("enabled = !{d}"));
                }
                let m = chain(&all);
                if !m.is_empty() {
                    args.push(format!("modifier = {m}"));
                }
                let mut v = form_value_kt(&p, self.form_value(e, &value, None)?);
                v.push(format!("{p}SaolaSelect({}) {{", args.join(", ")));
                v.extend(self.nodes(&e.children, ind + 1)?);
                v.push(format!("{p}}}"));
                v
            }
            "optgroup" => self.nodes(&e.children, ind + 1)?,
            "option" => {
                let value = match (self.attr(e, "value")?, self.text_of(&e.children)?) {
                    (Some(v), _) => v,
                    (None, Some(label)) => label,
                    (None, None) => return unsupported("<option> chứa @if/@foreach cần value"),
                };
                let mut v = vec![format!("{p}SaolaOption({value}) {{")];
                v.extend(self.nodes(&e.children, ind + 1)?);
                v.push(format!("{p}}}"));
                v
            }
            // như bản SwiftUI: chưa có ánh xạ, bỏ qua và báo
            "dialog" | "audio" | "datalist" | "iframe" => {
                self.cx.notes.borrow_mut().push(format!("<{tag}> bị bỏ qua trên native: chưa có ánh xạ Compose"));
                Vec::new()
            }
            "meta" | "link" => Vec::new(),
            "hr" => vec![format!("{p}HorizontalDivider()")],
            "img" => {
                let Some(src) = self.attr(e, "src")? else { return unsupported("<img> cần src") };
                let mut all = style_mods.clone();
                all.extend(behaviour.iter().cloned());
                let mut args = vec![format!("path = {src}"), format!("description = {}", self.attr(e, "alt")?.unwrap_or_else(|| "\"\"".into()))];
                let m = chain(&all);
                if !m.is_empty() {
                    args.push(format!("modifier = {m}"));
                }
                vec![format!("{p}SaolaImage({})", args.join(", "))]
            }
            other => return unsupported(format!("thẻ <{other}> chưa có ánh xạ Compose")),
        };
        Ok(placed(lines, &look, ind))
    }
}

/// Lớp ngoài cùng của một phần tử: `position: fixed`/`absolute` rồi tới điều kiện ẩn.
fn placed(lines: Vec<String>, look: &Option<Look>, ind: usize) -> Vec<String> {
    let Some(l) = look else { return lines };
    let lines = match &l.fixed {
        Some(call) => {
            let mut v = vec![format!("{}{call} {{", pad(ind))];
            v.extend(super::indent(lines));
            v.push(format!("{}}}", pad(ind)));
            v
        }
        None => lines,
    };
    wrap_hidden(lines, &l.hidden, ind)
}

/// Dòng khai giá trị mà ô gửi theo form, đứng ngay trước ô.
pub(super) fn form_value_kt(p: &str, entry: Option<(String, String)>) -> Vec<String> {
    entry.map(|(name, value)| format!("{p}SaolaFormValue(name = {name}) {{ {value} }}")).into_iter().collect()
}

/// Ô tích của dự án có CSS giữ cỡ CSS đặt; công tắc Material rộng 52dp sẽ đè lên chữ bên cạnh.
fn toggle_kt(kind: &str, project_css: bool) -> &'static str {
    if project_css && kind == "\"checkbox\"" { "SaolaCheckbox" } else { "Switch" }
}

fn p_in(ind: usize) -> String {
    pad(ind)
}

/// Như `wrap_text` nhưng các dòng đã thụt `ind` cấp: bóc phần thụt, bao, rồi thụt lại.
fn wrap_text_at(kv: &TextKv, lines: Vec<String>, ind: usize) -> Vec<String> {
    if kv.0.iter().all(|(k, _)| !matches!(k.as_str(), "color" | "fontSize" | "fontWeight" | "fontFamily" | "fontStyle" | "letterSpacing" | "lineHeight" | "textAlign" | "underline" | "strike")) {
        return lines;
    }
    let strip = pad(ind);
    let bare: Vec<String> = lines.into_iter().map(|l| l.strip_prefix(&strip).unwrap_or(&l).to_string()).collect();
    wrap_text(kv, bare).into_iter().map(|l| format!("{strip}{l}")).collect()
}

/// Cỡ bytecode ước lượng (byte) của một hàm `@Composable` sinh ra; khối vượt cỡ này thì tách.
const PART_SIZE: usize = 24_000;
/// JVM không nhận hàm quá 64 KB bytecode (`Method too large` lúc build Android).
const JVM_LIMIT: usize = 64_000;
/// Lệnh gọi một phần đã tách.
const PART_CALL: usize = 100;
/// Lambda composable không bắt biến được tạo trong hàm khởi tạo của một lớp chung cho cả tệp (`ComposableSingletons$…Kt`),
/// khoảng 28 byte mỗi lambda; tách hàm không giảm được phần này.
const FILE_LAMBDAS: usize = JVM_LIMIT / 28;

/// (bytecode ước lượng, số ngoặc mở trừ ngoặc đóng) của một dòng Kotlin, không tính chữ trong chuỗi.
///
/// Đo trên lớp đã biên dịch của saola-docs: 0,5–1,6 byte mỗi ký tự; `Column`/`Row`/`Box` là hàm inline, thêm khoảng 450 byte.
fn measure(line: &str) -> (usize, isize) {
    let line = line.trim_start();
    let (mut size, mut depth) = (if ["Column(", "Row(", "Box("].iter().any(|h| line.starts_with(h)) { 470 } else { 20 }, 0);
    // `"`: trong chuỗi; `{`: trong `${…}` của chuỗi
    let mut open: Vec<char> = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if open.last() == Some(&'"') {
            match c {
                '\\' => drop(chars.next()),
                '"' => drop(open.pop()),
                '$' if chars.next_if_eq(&'{').is_some() => open.push('{'),
                _ => {}
            }
            continue;
        }
        size += 1;
        match c {
            '"' => open.push('"'),
            '{' if !open.is_empty() => open.push('{'),
            '}' if !open.is_empty() => drop(open.pop()),
            '{' | '(' | '[' => depth += 1,
            '}' | ')' | ']' => depth -= 1,
            _ => {}
        }
    }
    (size, depth)
}

/// Tách khối lớn của thân màn thành hàm `@Composable` cục bộ, khai ngay trước chỗ gọi: Kotlin tự bắt biến cục bộ, biến vòng lặp
/// và scope của `Row`/`Column` (`.weight`), còn bytecode nằm ở phương thức riêng. Màn vừa phải giữ nguyên.
fn split_large(lines: Vec<String>, warnings: &mut Vec<String>) -> R<Vec<String>> {
    // slot có tên của component thư viện là một phần tử nhiều dòng
    let flat: Vec<String> = lines.iter().flat_map(|l| l.split('\n')).map(str::to_string).collect();
    let inline = ["Column(", "Row(", "Box(", "Text(", "if (", "for (", "key(", "}"];
    let lambdas = flat.iter().map(|l| l.trim()).filter(|l| (l.ends_with('{') || l.ends_with("{  }")) && !inline.iter().any(|h| l.starts_with(h))).count();
    if lambdas > FILE_LAMBDAS {
        warnings.push(format!("Android: màn có {lambdas} khối, gần giới hạn 64 KB của JVM cho một tệp Kotlin; nếu Gradle báo `Method too large … <clinit>` hay `Class too large` thì chuyển bớt phần của màn sang component riêng"));
    }
    let mut s = Splitter::default();
    let (out, size) = s.block(&flat);
    s.check(&out, size);
    match s.too_large {
        Some(m) => Err(ViewError::Structure(m)),
        None if s.parts == 0 => Ok(lines),
        None => Ok(out),
    }
}

#[derive(Default)]
struct Splitter {
    parts: usize,
    too_large: Option<String>,
}

impl Splitter {
    /// Các lệnh liền nhau cùng cấp → (dòng, cỡ còn nằm trong hàm chứa chúng).
    fn block(&mut self, lines: &[String]) -> (Vec<String>, usize) {
        let mut statements = Vec::new();
        let mut from = 0;
        while from < lines.len() {
            let (mut to, mut depth) = (from, 0);
            loop {
                depth += measure(&lines[to]).1;
                to += 1;
                if depth <= 0 || to == lines.len() {
                    break;
                }
            }
            statements.push(self.statement(&lines[from..to]));
            from = to;
        }
        let total = statements.iter().map(|(_, size)| size).sum();
        if total <= PART_SIZE {
            return (statements.into_iter().flat_map(|(l, _)| l).collect(), total);
        }
        let (mut out, mut left) = (Vec::new(), 0);
        let (mut group, mut group_size) = (Vec::new(), 0);
        for (code, size) in statements {
            // `val` phải còn trong tầm nhìn của các lệnh sau nó
            let val = code[0].trim_start().starts_with("val ");
            if !group.is_empty() && (val || group_size + size > PART_SIZE) {
                out.extend(self.part(std::mem::take(&mut group), std::mem::take(&mut group_size)));
                left += PART_CALL;
            }
            if val {
                out.extend(code);
                left += size;
            } else {
                group.extend(code);
                group_size += size;
            }
        }
        if !group.is_empty() {
            out.extend(self.part(group, group_size));
            left += PART_CALL;
        }
        (out, left)
    }

    /// Một lệnh: các dòng đầu/nối (`if (…) {`, `} else {`, `}, footer = {`) và thân giữa chúng.
    fn statement(&mut self, lines: &[String]) -> (Vec<String>, usize) {
        // (dòng, cỡ, là thân)
        let mut pieces: Vec<(Vec<String>, usize, bool)> = Vec::new();
        let mut i = 0;
        while i < lines.len() {
            let head = &lines[i];
            pieces.push((vec![head.clone()], measure(head).0, false));
            i += 1;
            if !head.ends_with('{') && !head.ends_with("->") {
                continue;
            }
            let (from, mut depth) = (i, 0);
            while i < lines.len() && !(depth == 0 && lines[i].trim_start().starts_with('}')) {
                depth += measure(&lines[i]).1;
                i += 1;
            }
            let body = &lines[from..i];
            // thân `buildAnnotatedString` không phải composable
            let (body, size) = if head.ends_with("buildAnnotatedString {") { (body.to_vec(), body.iter().map(|l| measure(l).0).sum()) } else { self.block(body) };
            pieces.push((body, size, true));
        }
        // nhiều thân (chuỗi `if` theo bề rộng, các slot): mỗi thân vừa cỡ nhưng cộng lại thì không
        let total: usize = pieces.iter().map(|(_, size, _)| size).sum();
        if total > PART_SIZE && pieces.iter().filter(|(_, _, body)| *body).count() > 1 {
            for (code, size, _) in pieces.iter_mut().filter(|(_, size, body)| *body && *size > 10 * PART_CALL) {
                *code = self.part(std::mem::take(code), *size);
                *size = PART_CALL;
            }
        }
        let total = pieces.iter().map(|(_, size, _)| size).sum();
        (pieces.into_iter().flat_map(|(l, _, _)| l).collect(), total)
    }

    fn part(&mut self, code: Vec<String>, size: usize) -> Vec<String> {
        self.check(&code, size);
        self.parts += 1;
        let p = &code[0][..code[0].len() - code[0].trim_start().len()];
        let name = format!("__part{}", self.parts);
        let mut out = vec![format!("{p}@Composable"), format!("{p}fun {name}() {{")];
        let tail = [format!("{p}}}"), format!("{p}{name}()")];
        out.extend(indent(code));
        out.extend(tail);
        out
    }

    fn check(&mut self, code: &[String], size: usize) {
        if size > JVM_LIMIT && self.too_large.is_none() {
            let text = code.iter().find_map(|l| l.split('"').nth(1).filter(|t| !t.trim().is_empty())).unwrap_or_default();
            let text: String = text.chars().take(60).collect();
            self.too_large = Some(format!(
                "một khối (bắt đầu từ chữ \"{text}\") sinh ra hàm Kotlin khoảng {} KB, quá 64 KB mà JVM cho phép, và không tự tách được: chuyển một phần khối đó sang component riêng",
                size / 1000
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::SourceSplitter;

    fn kotlin(src: &str, css: &[&str]) -> R<SwiftOutput> {
        compile_compose_css(&SourceSplitter::default().split(src).unwrap(), "Demo", "demo.sao", "app.gen", None, css)
    }

    #[test]
    fn a_caught_error_keeps_message_status_errors_and_the_web_auth_client_works() {
        let src = "<template>\n<button @click(go())>{{ error }}</button>\n</template>\n<script setup lang=\"ts\">\n@state(error: string = '')\nasync function go(): Promise<void> {\n  try {\n    await App.Auth.client.login({ email: 'a' });\n    await App.Auth.client.refresh();\n  } catch (e) {\n    setError(e.message);\n  }\n}\n</script>";
        let k = kotlin(src, &[]).unwrap().code;
        assert!(k.contains("val e = saolaError(e)") && k.contains("SaolaAuth.session(\"login\", ") && k.contains("SaolaAuth.session(\"session\")"), "{k}");
        let s = super::super::compile_swiftui(&SourceSplitter::default().split(src).unwrap(), "Demo", "demo.sao", None).unwrap().code;
        assert!(s.contains("let e = saolaError(error)") && s.contains("try await SaolaAuth.session(\"login\", "), "{s}");
    }

    #[test]
    fn or_and_in_a_value_position_return_an_operand_like_js() {
        let c = kotlin("<template>\n<p>{{ next || 'home' }} {{ next && 'x' }}</p>\n</template>\n<script setup lang=\"ts\">\n@state(next: string = '')\n</script>", &[]).unwrap().code;
        assert!(c.contains("let { __v -> if (saolaTruthy(__v)) __v else SaolaValue(\"home\") }"), "{c}");
        assert!(c.contains("let { __v -> if (saolaTruthy(__v)) SaolaValue(\"x\") else __v }"), "{c}");
    }

    #[test]
    fn css_grid_columns_become_a_saola_grid() {
        let parts = SourceSplitter::default().split("<template>\n<div class=\"g\"><p>a</p><p>b</p></div>\n</template>").unwrap();
        let css = [".g { display: grid; grid-template-columns: repeat(2, 1fr) 80px; gap: 14px 4px }"];
        let out = compile_compose_css(&parts, "Home", "home.sao", "ai.example", None, &css).unwrap();
        assert!(out.code.contains("columns = listOf(1.0f, 1.0f, -80.0f), gap = 4.0.dp, rowGap = 14.0.dp"), "{}", out.code);
        assert!(!out.warnings.join("|").contains("display:grid"), "{:?}", out.warnings);
    }

    #[test]
    fn markdown_block_uses_the_runtime_renderer() {
        let c = kotlin("<template>\n<div class=\"markdown\" data-native-markdown>{!! text !!}</div>\n</template>\n<script setup lang=\"ts\">\n@state(text: string = '')\n</script>", &[]).unwrap().code;
        assert!(c.contains("SaolaMarkdown(saolaText("), "{c}");
    }

    /// Thẻ bọc từng bị bỏ cùng CSS của nó: câu trả lời chat mất cỡ chữ, dãn dòng và đệm đặt ở `.markdown`.
    #[test]
    fn a_markdown_block_keeps_the_style_of_its_element() {
        let src = "<template>\n<div class=\"markdown\" data-native-markdown>{!! 'a' !!}</div>\n</template>";
        let c = kotlin(src, &[".markdown { font-size: 15.5px; line-height: 1.7; padding: 12px }"]).unwrap().code;
        let (before, _) = c.split_once("SaolaMarkdown(saolaText(").unwrap_or_else(|| panic!("{c}"));
        assert!(before.contains("ProvideTextStyle(TextStyle(fontSize = 15.5.sp") && before.contains("lineHeight = 26.35.sp") && before.contains("top = 12"), "{c}");
        assert_eq!(c.matches("SaolaMarkdown(").count(), 1, "{c}");
    }

    #[test]
    fn a_loop_variable_named_like_the_page_model_is_renamed() {
        let c = kotlin("<template>\n<div #foreach=\"rows() as m\">{{ title(m) }}</div>\n</template>\n<script setup lang=\"ts\">\nfunction rows(): any[] { return []; }\nfunction title(m: any): string { return m['id']; }\n</script>", &[]).unwrap().code;
        assert!(c.contains("val m_ = row.value") && c.contains("m.title(m_)"), "{c}");
    }

    #[test]
    fn a_layout_style_reaches_the_compose_page() {
        let layout = SourceSplitter::default().split("<template>\n<div class=\"shell\">\n@useBlock('content')\n</div>\n</template>\n<style>.shell { padding: 24px }</style>").unwrap();
        super::super::register_layout_script("layouts.kstyled", &layout);
        let lview = parse_view(&layout.blade).unwrap();
        let load = |n: &str| (n == "layouts.kstyled").then(|| lview.clone());
        let page = "<template>\n@extends('layouts.kstyled')\n@block('content')\n<p>x</p>\n@endblock\n</template>";
        let out = compile_compose_css(&SourceSplitter::default().split(page).unwrap(), "P", "p.sao", "app.gen", Some(&load), &[]).unwrap();
        assert!(out.code.contains("top = 24"), "{}", out.code);
    }

    #[test]
    fn layout_state_and_props_become_page_fields_when_the_layout_is_flattened() {
        // layout dùng chung cho mọi trang: @state của nó (ngăn kéo mở/đóng) và @props (`drawer`) phải dịch được như SwiftUI
        let layout = SourceSplitter::default().split("@props drawer: boolean = false\n@state open: boolean = false\n<template>\n<nav><button #if=\"drawer\" @click(setOpen(true))>m</button></nav>\n<footer>\n@useBlock('content')\n</footer>\n</template>").unwrap();
        let (lparts, decls, _) = native_parts(&layout).unwrap();
        super::super::register_layout_vars("layouts.kshell", &decls);
        let lview = parse_view(&lparts.blade).unwrap();
        let load = |n: &str| (n == "layouts.kshell").then(|| lview.clone());
        let page = "<template>\n@extends('layouts.kshell', { drawer: true })\n@block('content')\n<p>x</p>\n@endblock\n</template>";
        let out = compile_compose_css(&SourceSplitter::default().split(page).unwrap(), "P", "p.sao", "app.gen", Some(&load), &[]).unwrap();
        assert!(out.code.contains("var open by mutableStateOf"), "{}", out.code);
        assert!(out.code.contains("open = true"), "{}", out.code);
    }

    #[test]
    fn include_args_follow_the_child_prop_types() {
        // `current: string` của con nhận `page.slug` (SaolaValue): Kotlin không tự đổi kiểu như JS, nên cha phải ép
        let child = SourceSplitter::default().split("@props { nav: any[] = [], current: string = '' }\n<template>\n<p>{{ current }}</p>\n</template>").unwrap();
        let (_, decls, _) = native_parts(&child).unwrap();
        crate::view::swift::register_component_props("ComponentsKnav", &decls);
        let c = kotlin("@props page: Record<string, any> = {}\n<template>\n@include('components.knav', { nav: [], current: page.slug, extra: 1 })\n</template>", &[]).unwrap();
        assert!(c.code.contains("ComponentsKnav(nav = ") && c.code.contains("current = saolaText(page[\"slug\"])"), "{}", c.code);
        assert!(!c.code.contains("extra ="), "{}", c.code);
    }

    #[test]
    fn a_route_screen_is_built_from_the_page_data() {
        // như `static func page` của SwiftUI: khoá có trong dữ liệu server thì dùng (ép kiểu prop), vắng thì giữ mặc định
        let c = kotlin("@props { title: string = 'x', seo: Record<string, any> = {} }\n<template>\n<p>{{ title }}</p>\n</template>", &[]).unwrap().code;
        assert!(c.contains("fun DemoPage(d: SaolaValue) {"), "{c}");
        assert!(c.contains("title = d[\"title\"].let { if (it is SaolaValue.Null) \"x\" else saolaText(it) }"), "{c}");
    }

    #[test]
    fn position_absolute_is_laid_over_its_positioned_parent() {
        let page = "@state open: boolean = true\n<template>\n<section class=\"m\"><button #if=\"open\" class=\"x\">X</button><h2>a</h2><p>b</p></section>\n</template>";
        let css = ".m { position: relative; padding: 9px; background: #fff } .x { position: absolute; top: 16px; right: 12px }";
        let o = kotlin(page, &[css]).unwrap();
        let at = |w: &str| o.code.find(w).unwrap_or_else(|| panic!("thiếu `{w}`:\n{}", o.code));
        // đệm thuộc cột nội dung, không thuộc hộp: mép neo tính từ mép hộp như CSS
        assert!(at("propagateMinConstraints = true) {") < at("Column(modifier = Modifier.padding(top = 9.0.dp") && at("\"b\"") < at("matchParentSize()"), "{}", o.code);
        assert!(o.code.contains("Box(modifier = Modifier.matchParentSize().padding(top = 16.0.dp, start = 0.0.dp, bottom = 0.0.dp, end = 12.0.dp), contentAlignment = Alignment.TopEnd) {"), "{}", o.code);
        assert!(!o.warnings.iter().any(|w| w.contains("position")), "{:?}", o.warnings);
        let o = kotlin(page, &[".x { position: absolute; top: 16px }"]).unwrap();
        assert!(!o.code.contains("matchParentSize") && o.warnings.iter().any(|w| w.contains("position:absolute")), "{:?}", o.warnings);
    }

    #[test]
    fn px_translate_and_negative_margin_become_an_offset() {
        let page = "<template>\n<div class=\"d\"><p>a</p></div>\n</template>";
        let code = |css: &str| kotlin(page, &[css]).unwrap().code;
        assert!(code(".d { transform: translateY(-12px) }").contains(".offset(x = 0.0.dp, y = -12.0.dp)"));
        // `Modifier.padding` âm làm Compose văng app
        let c = code(".d { margin: -8px 0 4px }");
        assert!(c.contains(".offset(x = 0.0.dp, y = -8.0.dp)") && c.contains("bottom = 4.0.dp") && !c.contains("top = -"), "{c}");
    }

    #[test]
    fn a_link_in_a_paragraph_flows_with_the_text() {
        let src = r#"<template><p class="note">AI may be wrong. <a #if="open" href="{{ href('web.privacy') }}"><u>Privacy</u></a></p></template><script setup>@state(open: boolean = true)</script>"#;
        let k = kotlin(src, &["a { color: inherit; text-decoration: none; } .note { color: #112233; text-align: center; }"]).unwrap().code;
        assert!(k.contains("if (saolaTruthy(m.open)) {"), "{k}");
        assert!(k.contains("withLink(LinkAnnotation.Clickable(\"link\", TextLinkStyles(SpanStyle(color = sao(17, 34, 51)))) { SaolaRouter.navigate(\"web.privacy\") }) {"), "{k}");
        assert!(k.contains("withStyle(SpanStyle(textDecoration = saoDeco(underline = true, strike = false))) {"), "{k}");
        assert!(!k.contains("clickable("), "một đoạn chữ, không xếp khối:\n{k}");
        // CSS không nói gì: dáng liên kết của hệ thống
        let bare = kotlin(src, &[".note { color: #112233; }"]).unwrap().code;
        assert!(bare.contains("SpanStyle(color = MaterialTheme.colorScheme.primary, textDecoration = TextDecoration.Underline)"), "{bare}");
        // liên kết có hộp riêng vẫn là một khối
        let chip = kotlin(src, &["a { background: #ff0000; padding: 4px; } .note { color: #112233; }"]).unwrap().code;
        assert!(!chip.contains("withLink") && chip.contains(".clickable("), "{chip}");
    }

    #[test]
    fn a_fixed_width_column_tile_centers_its_content() {
        let src = r#"<template><a class="tile" href="{{ href('web.a') }}"><span class="dot">1</span><span>Docs</span></a></template>"#;
        let css = |align: &str| format!(".tile {{ display: flex; flex-direction: column; align-items: {align}; width: 66px; }} .dot {{ width: 44px; }}");
        let k = kotlin(src, &[&css("center")]).unwrap().code;
        assert!(k.contains(".width(66.0.dp), contentAlignment = Alignment.Center)"), "{k}");
        let k = kotlin(src, &[&css("flex-end")]).unwrap().code;
        assert!(k.contains("contentAlignment = Alignment.CenterEnd)"), "{k}");
        let k = kotlin(src, &[&css("flex-start")]).unwrap().code;
        assert!(k.contains("contentAlignment = Alignment.CenterStart)"), "{k}");
    }

    #[test]
    fn looped_spans_are_one_text() {
        let src = "@props { spans: any[] = [] }\n<template>\n<span class=\"s\">@foreach(spans as s)<strong #if=\"s.k === 'b'\">{{ s.x }}</strong><a #elseif=\"s.k === 'a'\" href=\"{{ s.url }}\">{{ s.x }}</a><span #else>{{ s.x }}</span>@endforeach</span>\n</template>";
        let c = kotlin(src, &[".s { color: red }"]).unwrap().code;
        assert_eq!(c.matches(" Text(").count(), 1, "{c}");
        assert!(c.contains("buildAnnotatedString {") && c.contains("for (row in saolaRows(spans)) {") && !c.contains("key(row.key)"), "{c}");
        assert!(c.contains("withLink(") && c.contains("FontWeight.Bold"), "{c}");
    }

    #[test]
    fn a_growing_child_keeps_its_height_in_an_auto_height_column() {
        let css = ".card { display: flex; flex-direction: column } .list { flex: 1 } .num { display: flex; align-items: center; justify-content: center; width: 32px; height: 32px }";
        let c = kotlin("<template>\n<div class=\"card\"><div class=\"list\"><p>a</p></div><span class=\"num\">1</span></div>\n</template>", &[css]).unwrap().code;
        assert_eq!(c.matches(".saolaAutoHeight()").count(), 1, "{c}");
        assert!(c.contains(".width(32.0.dp).wrapContentSize(Alignment.Center)"), "{c}");
        let c = kotlin("<template>\n<div class=\"card\"><p>a</p></div>\n</template>", &[css]).unwrap().code;
        assert!(!c.contains("saolaAutoHeight") && !c.contains("wrapContentSize"), "{c}");
    }

    #[test]
    fn a_centered_inline_flex_in_a_row_hugs_its_content() {
        let page = "<template>\n<div class=\"row\"><a class=\"l\" href=\"https://a.b\"><b>x</b><i>y</i></a><p>next</p></div>\n</template>";
        let code = |css: &str| kotlin(page, &[css]).unwrap().code;
        let l = ".l { display: inline-flex; justify-content: center }";
        // `Spacer` nở hết hàng, phần tử sau còn 0
        assert!(!code(&format!(".row {{ display: flex }} {l}")).contains("Spacer("));
        assert!(code(&format!(".row {{ display: flex }} {l} .l {{ min-width: 90px }}")).contains("Spacer("));
        assert!(code(&format!(".row {{ display: flex; flex-direction: column }} {l}")).contains("Spacer("));
    }

    #[test]
    fn position_fixed_wraps_the_element_outside_its_modifiers() {
        let page = "@props { inline: boolean = false }\n<template>\n<div class=\"d\"><p>a</p></div>\n<div class=\"{{ inline ? 'pane' : 'backdrop' }}\"><p>b</p></div>\n</template>";
        let css = ".d { position: fixed; bottom: 10px; left: 12px; right: 12px } .pane { padding: 4px } .backdrop { position: fixed; inset: 0; display: flex; justify-content: center }";
        let c = kotlin(page, &[css]).unwrap().code;
        assert!(c.contains("SaolaFixed(alignment = Alignment.BottomStart, top = 0.0.dp, start = 12.0.dp, bottom = 10.0.dp, end = 12.0.dp, fillWidth = true, fillHeight = false) {"), "{c}");
        assert!(c.contains("fillWidth = true, fillHeight = true, enabled = "), "{c}");
        assert!(c.contains("Spacer(Modifier.saolaFlex(1f))"), "{c}");
        // không khai mép nào: giữ trong luồng và báo
        let o = kotlin(page, &[".d { position: fixed }"]).unwrap();
        assert!(!o.code.contains("SaolaFixed(") && o.warnings.iter().any(|w| w.contains("position:fixed")), "{:?}", o.warnings);
    }

    #[test]
    fn a_button_without_type_submits_its_form() {
        let c = kotlin("<template>\n<form @submit(send())><button>Gửi</button><button type=\"button\">Thôi</button></form>\n</template>\n<script setup>\nfunction send() { }\n</script>", &["button { color: red }"]).unwrap().code;
        assert_eq!(c.matches("onClick = { m.send() }").count(), 1, "{c}");
        assert!(c.contains("onClick = {  }"), "{c}");
    }

    #[test]
    fn a_styled_checkbox_keeps_its_css_size() {
        let src = "@state on: boolean = false\n<template>\n<label><input type=\"checkbox\" @bind(on)><span>a</span></label>\n</template>";
        assert!(kotlin(src, &["input { width: 18px }"]).unwrap().code.contains("SaolaCheckbox(checked = m.on"));
        assert!(kotlin(src, &[]).unwrap().code.contains("Switch(checked = m.on"));
    }

    #[test]
    fn label_text_toggles_its_checkbox() {
        let page = |label: &str| format!("@state ok: boolean = false\n@props {{ rows: any = null }}\n<template>\n<div>{label}</div>\n</template>");
        let css: &[&str] = &["label { display: flex; margin: 9px }"];
        let label = "<label><input type=\"checkbox\" @bind(ok)><span>Đồng ý</span></label>";
        for css in [css, &[]] {
            // cả nhãn là một ô tích: trình đọc màn hình gộp chữ với trạng thái, ô bên trong chỉ còn để vẽ
            let k = kotlin(&page(label), css).unwrap().code;
            assert!(k.contains(".toggleable(value = m.ok, enabled = true, role = Role.Checkbox, onValueChange = { __v -> m.ok = __v })"), "{k}");
            assert!(k.contains("checked = m.ok, onCheckedChange = null"), "{k}");
        }
        // vùng chạm không gồm margin
        let k = kotlin(&page(label), css).unwrap().code;
        assert!(k.find(".padding(9").or(k.find(".padding(top = 9")).expect(&k) < k.find(".toggleable(").expect(&k), "{k}");
        let k = kotlin(&page("<label><input type=\"checkbox\" checked=\"{{ rows.on }}\" disabled=\"{{ rows.khoa }}\" @change(setOk(!ok))>Chọn</label>"), css).unwrap().code;
        assert!(k.contains(".toggleable(value = saolaTruthy(") && k.contains("enabled = !saolaTruthy("), "{k}");
        // nhãn của ô chữ: như cũ
        assert!(!kotlin(&page("<label>Tên <input name=\"a\"></label>"), css).unwrap().code.contains("toggleable"));
    }

    #[test]
    fn disabled_attribute_disables_like_the_directive() {
        let page = |d: &str| format!("@props {{ rows: any = null }}\n<template>\n<button type=\"button\" {d} @click(App.Router.go('web.home'))>a</button>\n</template>");
        for css in [&["button { color: red }"] as &[&str], &[]] {
            let same = kotlin(&page("@disabled(rows.khoa)"), css).unwrap().code;
            assert!(same.contains("enabled = !saolaTruthy("), "{same}");
            assert_eq!(kotlin(&page("disabled=\"{{ rows.khoa }}\""), css).unwrap().code, same);
            assert!(kotlin(&page("disabled"), css).unwrap().code.contains("enabled = !true"));
        }
    }

    #[test]
    fn flex_grow_under_a_max_height_box_only_takes_its_content() {
        // hộp thoại `max-height: 88dvh`: phần thân `flex: 1` cao theo nội dung, không kéo hộp tới trần
        let page = "<template>\n<div class=\"modal\"><div class=\"pane\"><div class=\"body\"><p>a</p></div></div></div>\n</template>";
        let css = |size: &str| format!(".modal {{ {size}; display: flex; flex-direction: column }} .pane {{ display: flex; flex-direction: column; flex: 1 }} .body {{ flex: 1; overflow-y: auto }}");
        let c = kotlin(page, &[&css("max-height: 500px")]).unwrap().code;
        assert_eq!(c.matches(".weight(1f, fill = false)").count(), 2, "{c}");
        assert!(c.contains(".saolaScrollY("), "{c}");
        let c = kotlin(page, &[&css("height: 500px; max-height: 500px")]).unwrap().code;
        assert_eq!(c.matches(".weight(1f)").count(), 2, "{c}");
    }

    #[test]
    fn a_textarea_is_multiline_and_enter_does_not_submit() {
        let c = kotlin("@state a: string = ''\n@state b: string = ''\n<template>\n<form @submit(send())><textarea @bind(a)></textarea><input @bind(b)><textarea value=\"x\"></textarea></form>\n</template>\n<script setup>\nfunction send() { a = ''; }\n</script>", &[]).unwrap().code;
        let fields: Vec<&str> = c.lines().filter(|l| l.contains("SaolaTextField(")).collect();
        assert_eq!(fields.len(), 3, "{c}");
        for (i, multi) in [(0, true), (1, false), (2, true)] {
            assert_eq!(fields[i].contains("multiline = true"), multi, "{}", fields[i]);
            assert_eq!(fields[i].contains("onSubmit = "), !multi, "{}", fields[i]);
        }
    }

    #[test]
    fn data_native_enter_submits_the_form() {
        let c = kotlin("@state a: string = ''\n<template>\n<form @submit(send())><textarea @bind(a) data-native-enter=\"submit\"></textarea></form>\n</template>\n<script setup>\nfunction send() { a = ''; }\n</script>", &[]).unwrap().code;
        assert!(c.contains("multiline = true, onSubmit = {"), "{c}");
    }

    /// Cùng một view cho hai nền tảng; so từng dòng quan trọng.
    fn both(src: &str) -> (SwiftOutput, SwiftOutput) {
        let ios = compile_swiftui_css(&SourceSplitter::default().split(src).unwrap(), "Demo", "demo.sao", None, &[]).unwrap();
        (ios, kotlin(src, &[]).unwrap())
    }

    #[test]
    fn a_field_without_bind_keeps_what_the_user_types() {
        let (ios, android) = both("@state q: string = 'a'\n<template>\n<div><input name=\"title\" value=\"{{ q }}\"><textarea>x {{ q }}</textarea><input @input(pick(event.target.value))><input value=\"{{ q }}\" @input(pick(event.target.value))></div>\n</template>\n<script setup lang=\"ts\">\nfunction pick(v: string) { q = v; }\n</script>");
        // không ai nghe, hoặc view không khai giá trị: ô tự giữ chữ
        for x in ["SaolaField(name: \"title\", value: ", "SaolaField(value: \"x \\(saolaText(q))\") {", "SaolaField(value: \"\", onInput: { __v in ", "text: __text"] {
            assert!(ios.code.contains(x), "{x}\n{}", ios.code);
        }
        for x in [", name = \"title\") { __text, __type -> SaolaTextField(value = __text, onValueChange = __type", "SaolaField(value = \"x ${saolaText(", "SaolaField(value = \"\", onInput = { __v -> "] {
            assert!(android.code.contains(x), "{x}\n{}", android.code);
        }
        // có cả giá trị lẫn hàm nghe: view điều khiển, như trước
        assert_eq!(ios.code.matches("SaolaField(").count(), 3, "{}", ios.code);
        assert_eq!(android.code.matches("SaolaField(").count(), 3, "{}", android.code);
        assert!(!ios.code.contains("SaolaFormScope") && !android.code.contains("SaolaFormValue"));
    }

    #[test]
    fn a_form_that_reads_event_gets_every_named_field() {
        let form = |submit: &str| format!("@state a: string = ''\n@state on: boolean = false\n<template>\n<form @submit({submit})><input name=\"t\" value=\"1\"><input type=\"hidden\" name=\"id\" value=\"7\"><input name=\"a\" @bind(a)><input type=\"checkbox\" name=\"on\" @bind(on)><input type=\"checkbox\" name=\"k\" value=\"yes\" checked><select name=\"s\"><option value=\"1\">1</option></select><button>ok</button></form>\n</template>\n<script setup lang=\"ts\">\nfunction save(e: any) {{ a = ''; }}\nfunction plain() {{ a = ''; }}\n</script>");
        let (ios, android) = both(&form("save(event)"));
        for x in ["SaolaFormScope { __form in", "JSBridge.event(form: __form)", "SaolaField(name: \"t\"", "SaolaFormValue(name: \"id\", value: \"7\")", ".saolaFormValue(\"a\", a)", ".saolaFormValue(\"on\", (on) ? \"on\" : nil)", "\"yes\" : nil)", ".saolaFormValue(\"s\", "] {
            assert!(ios.code.contains(x), "{x}\n{}", ios.code);
        }
        for x in ["SaolaFormScope { __form ->", "JSBridge.event(form = __form)", ", name = \"t\")", "SaolaFormValue(name = \"id\") { \"7\" }", "SaolaFormValue(name = \"a\") { m.a }", "SaolaFormValue(name = \"on\") { if (m.on) \"on\" else null }", "\"yes\" else null }", "SaolaFormValue(name = \"s\") {"] {
            assert!(android.code.contains(x), "{x}\n{}", android.code);
        }
        // ô ẩn không vẽ ra ô chữ; `<select>` không khai giá trị thì báo
        assert_eq!(android.code.matches("SaolaTextField(").count(), 2, "{}", android.code);
        for o in [&ios, &android] {
            assert!(o.warnings.iter().any(|w| w.contains("<select name>")), "{:?}", o.warnings);
        }
        // form dài: phần thân tách thành hàm riêng vẫn thấy `__form`
        let (ios, _) = both(&form("save(event)").replace("<button>", &format!("<div>{}<input name=\"z\"></div><button>", "<p>x</p>".repeat(90))));
        assert!(ios.code.contains("(_ __form: SaolaForm) -> AnyView") && ios.code.contains("(__form)"), "{}", ios.code);
        // `@submit` không đọc form: không thêm gì quanh form
        let (ios, android) = both(&form("plain()"));
        for c in [&ios.code, &android.code] {
            assert!(!c.contains("SaolaFormScope") && !c.contains("aolaFormValue(") && !c.contains("__form"), "{c}");
        }
    }

    #[test]
    fn css_flex_row_shrinks_like_css() {
        // hàng có con flex-grow: Row + weight ép con đó về 0 khi các nút chiếm hết chỗ (màn Thiết bị ở 320dp)
        let src = "<template>\n<header class=\"bar\"><div class=\"meta\"><h1>Thiết bị</h1></div><button type=\"button\">A</button><span class=\"push\">x</span></header>\n</template>";
        let css = ".bar { display: flex; flex-direction: row; flex-wrap: wrap; gap: 8px 12px; justify-content: space-between; } .meta { display: flex; flex-direction: column; flex-grow: 1; } .push { flex-grow: 2; }";
        let c = kotlin(src, &[css]).unwrap().code;
        assert!(c.contains("SaolaFlexRow(modifier = Modifier.fillMaxWidth(), gap = 12.0.dp, verticalAlignment = Alignment.CenterVertically, wrap = true, rowGap = 8.0.dp)"), "{c}");
        assert!(c.contains(".saolaFlex(1.0f)") && c.contains(".saolaFlex(2.0f)") && !c.contains("Spacer("), "con giãn nhận hết chỗ thừa: {c}");
        assert!(!c.contains(".weight(") && !c.contains(" Row("), "không còn RowScope.weight trong SaolaFlexRow: {c}");
        let fixed = kotlin(src, &[&css.replace("flex-grow", "order")]).unwrap().code;
        assert!(fixed.contains("Spacer(Modifier.saolaFlex(1f))") && !fixed.contains(".weight("), "{fixed}");
        // hàng cuộn dòng căn giữa: khoảng giãn hai đầu thành một mục, đẩy lệch hàng
        let centered = css.replace("space-between", "center").replace("flex-grow", "order");
        let c = kotlin(src, &[&centered]).unwrap().code;
        assert!(c.contains("wrap = true") && c.contains("center = true") && !c.contains("Spacer(Modifier.saolaFlex(1f))"), "{c}");
    }

    #[test]
    fn app_http_is_the_same_service_as_get_http_service() {
        let old = include_str!("../../../tests/fixtures/native_todo.sao");
        let new = old.replace("App.API.getHttpService()", "App.Http");
        assert_eq!(kotlin(&new, &[]).unwrap().code, kotlin(old, &[]).unwrap().code);
    }

    #[test]
    fn the_todo_fixture_lowers_to_compose() {
        let out = kotlin(include_str!("../../../tests/fixtures/native_todo.sao"), &[]).unwrap();
        let c = &out.code;
        for want in [
            "package app.gen",
            "internal class DemoModel(var todos: SaolaValue, var total: Double, var completed: Double) {",
            "var error by mutableStateOf<String>(\"\")",
            "var busy by mutableStateOf<Boolean>(false)",
            "fun Demo(todos: SaolaValue = SaolaValue.Arr(listOf()), total: Double = 0.0, completed: Double = 0.0) {",
            "val m = remember { DemoModel(todos, total, completed) }",
            "m.todos = todos",
            "SaolaShell(title = \"Việc cần làm\") {",
            "SaolaTextField(value = m.title, onValueChange = { m.title = it }, placeholder = \"Ví dụ: Đọc tài liệu Saola\", plain = false, onSubmit = { scope.launch { runCatching { m.add() } } })",
            "for (row in saolaRows(m.items, key = { item: SaolaValue -> saolaKey(item[\"id\"]) })) {",
            "key(row.key) {",
            "val item = row.value",
            "TextButton(onClick = { scope.launch { runCatching { m.toggle(item) } } }, enabled = !saolaTruthy(m.busy)",
            "if (saolaTruthy((saolaLength(m.items) == 0.0))) {",
            "Text(text = \"${saolaText(m.done)}/${saolaText(m.count)} đã xong\")",
            // script → suspend fun trong model; try/catch, đoản mạch, closure
            "suspend fun change(method: String, route: String, params: SaolaValue = SaolaValue.Null, payload: SaolaValue = SaolaValue.Null): Boolean {",
            "this.busy = true",
            "val __t1 = http.get(SaolaRoutes.href(\"api.todos.index\"))",
            "saolaFilter(next, { t: SaolaValue -> saolaTruthy(t[\"done\"]) })",
            "} catch (e: Exception) {",
            "var __t2 = saolaTruthy(value)",
            "if (__t2) {",
                        "val __live = SaolaLive()",
            "__live.listen(SaolaRoutes.href(\"api.todos.stream\")) { __v -> show(__v) }",
            "SaolaLiveEffect(m.__live)",
"suspend fun toggle(item: SaolaValue) {",
            "LaunchedEffect(Unit) { m.mounted() }",
        ] {
            assert!(c.contains(want), "thiếu `{want}` trong:\n{c}");
        }
        assert!(!c.contains("Color.sao") && !c.contains("saolaTruthy(m.busy) ?"), "không lẫn cú pháp Swift:\n{c}");
    }

    #[test]
    fn email_input_emits_email_input_type() {
        let src = "<template>\n<input type=\"email\" placeholder=\"a@b.c\" @bind(email) />\n</template>\n<script setup lang=\"ts\">\n@state(email: string = '')\n</script>";
        let c = kotlin(src, &[]).unwrap().code;
        assert!(c.contains("inputType = \"email\""), "{c}");
    }

    #[test]
    fn kotlin_syntax_differs_where_it_must() {
        let src = "<template>\n<p>{{ price }} $ {{ ok ? 'có' : 'không' }}</p>\n</template>\n<script setup lang=\"ts\">\n@vars(price: number = 3)\n@state(ok: boolean = true)\n</script>";
        let c = kotlin(src, &[]).unwrap().code;
        assert!(c.contains("internal class DemoModel(var price: Double)"), "{c}");
        assert!(c.contains("fun Demo(price: Double = 3.0)"), "số Kotlin cần .0: {c}");
        assert!(c.contains("\\$"), "`$` trong chữ phải thoát: {c}");
        assert!(c.contains("(if (m.ok) \"có\" else \"không\")"), "{c}");
    }

    #[test]
    fn css_becomes_a_modifier_chain_in_compose_order() {
        let css = "p { color: #123456; padding: 4px 8px; background: #fff; border-radius: 8px; font-size: 20px }";
        let c = kotlin("<template>\n<p>xin chào</p>\n</template>", &[css]).unwrap().code;
        // trong→ngoài của SwiftUI bị đảo: nền bọc ngoài padding
        let line = c.lines().find(|l| l.contains("Text(text = \"xin chào\"")).unwrap_or_else(|| panic!("{c}"));
        let (bg, pad) = (line.find(".background(").unwrap(), line.rfind(".padding(").unwrap());
        assert!(bg < pad, "background phải đứng trước padding trong của chuỗi Compose: {line}");
        assert!(line.contains("color = sao(18, 52, 86)") && line.contains("fontSize = 20.0.sp") && line.contains("RoundedCornerShape(8.0.dp)"), "{line}");
    }

    #[test]
    fn a_transparent_color_has_a_double_alpha() {
        let c = kotlin("<template>\n<button aria-pressed=\"{{ on ? 'true' : 'false' }}\">A</button>\n</template>\n<script setup lang=\"ts\">\n@state(on: boolean = true)\n</script>", &["button { background: transparent } button[aria-pressed=\"true\"] { background: #000 }"]).unwrap().code;
        assert!(c.contains("sao(0, 0, 0, 0.0)") && !c.contains("sao(0, 0, 0, 0)"), "{c}");
    }

    #[test]
    fn dynamic_css_conditions_use_kotlin_if() {
        let src = "<template>\n<ul>\n<li #foreach=\"xs as x\" #key=\"x\">{{ x }}</li>\n</ul>\n</template>\n<script setup lang=\"ts\">\n@vars(xs: any[] = [1, 2])\n</script>";
        let c = kotlin(src, &["li + li { color: red }"]).unwrap().code;
        assert!(c.contains("(if (row.index > 0) sao(255, 0, 0)"), "{c}");
        assert!(!c.contains(" ? "), "{c}");
    }

    #[test]
    fn unsupported_constructs_are_named_for_compose_too() {
        let e = kotlin("<template>\n<canvas></canvas>\n</template>", &[]).unwrap_err().to_string();
        assert!(e.contains("<canvas>") && e.contains("Compose"), "{e}");
    }

    #[test]
    fn routes_table_is_kotlin() {
        let json = r#"{"web":{"routes":[{"name":"web.todos","path":"/","component":"web.todo"}],"href":{"links":{"api.todos.index":["api","/api/todos"]},"primary":"http://x"}}}"#;
        let k = routes_kotlin(json, "web", "dist-runtime.json", "app.gen").unwrap();
        for want in ["package app.gen", "val initial = \"web.todos\"", "SaolaRoutes.apiURL = apiURL", "\"api.todos.index\" to (\"api\" to \"/api/todos\")", "\"web.todos\" -> SaolaPageData(route) { d -> TodoPage(d) }", "fun Screen(route: SaolaRoute)"] {
            assert!(k.contains(want), "thiếu `{want}`:\n{k}");
        }
        assert!(!k.contains("i18nJSON"), "không có bảng ngôn ngữ thì không nạp:\n{k}");
    }

    #[test]
    fn routes_kotlin_boots_the_embedded_language_table() {
        let json = r#"{"m":{"routes":[{"name":"m.home","path":"/","component":"m.home"}],"href":{"primary":"http://x"},"i18n":{"locale":"vi","fallbackLocale":"en","catalogs":{"vi":{"revision":0,"messages":{"json":{"Giá":"$5"}}}}}}}"#;
        let k = routes_kotlin(json, "m", "dist-runtime.json", "app.gen").unwrap();
        assert!(k.contains("SaolaApp.i18n.applyLanguageConfig(SaolaValue.parse(i18nJSON))"), "{k}");
        assert!(k.contains("private val i18nJSON = \"") && k.contains("\\\"locale\\\":\\\"vi\\\""), "{k}");
        assert!(k.contains("\\$5") && !k.contains(":\\\"$5"), "`$` trong chuỗi Kotlin phải escape:\n{k}");
    }

    #[test]
    fn the_language_flag_never_leaks_into_the_next_swift_compile() {
        kotlin("<template>\n<p>a</p>\n</template>", &[]).unwrap();
        assert!(!kt(), "KtGuard phải trả cờ về Swift");
    }

    /// Bỏ các hàm `__partN` (đưa thân về chỗ gọi), và cỡ lớn nhất còn lại của một hàm.
    fn inline_parts(lines: &[String]) -> (Vec<String>, usize) {
        fn walk(lines: &[String], i: &mut usize, out: &mut Vec<String>, max: &mut usize) {
            let (mut size, mut depth) = (0, 0);
            while *i < lines.len() {
                let line = lines[*i].trim().to_string();
                if depth == 0 && line == "}" {
                    break;
                }
                *i += 1;
                if line == "@Composable" {
                    let name = lines[*i].trim().strip_prefix("fun ").and_then(|l| l.strip_suffix("() {")).unwrap().to_string();
                    *i += 1;
                    walk(lines, i, out, max);
                    assert_eq!((lines[*i].trim(), lines[*i + 1].trim()), ("}", format!("{name}()").as_str()), "gọi ngay sau khi khai");
                    *i += 2;
                    continue;
                }
                let (s, d) = measure(&line);
                (size, depth) = (size + s, depth + d);
                out.push(line);
            }
            *max = (*max).max(size);
        }
        let (mut i, mut out, mut max) = (0, Vec::new(), 0);
        walk(lines, &mut i, &mut out, &mut max);
        assert_eq!(i, lines.len());
        (out, max)
    }

    fn texts(n: usize) -> Vec<String> {
        (0..n).map(|i| format!("    Text(text = \"}} {{ ( ${{saolaText(x[\"}}\"])}} {i}\", color = {})", "a + ".repeat(80))).collect()
    }

    fn wrapped(head: &str, body: Vec<String>, tail: &str) -> Vec<String> {
        [vec![head.to_string()], body, vec![tail.to_string()]].concat()
    }

    #[test]
    fn a_long_screen_is_split_into_local_composables() {
        // phần tách nằm đúng chỗ cũ nên vẫn thấy `m`, biến vòng lặp và ColumnScope
        let cards = "<div class=\"col\"><p class=\"grow\">{{ row.name }}</p><b>{{ title }}</b></div>".repeat(120);
        let page = format!("@props {{ rows: any[] = [], title: string = '' }}\n<template>\n<section class=\"col\" #foreach=\"rows as row\" #key=\"row.id\">{cards}</section>\n</template>");
        let css = ".col { display: flex; flex-direction: column; height: 200px } .grow { flex: 1; color: red }";
        let code = kotlin(&page, &[css]).unwrap().code;
        let body: Vec<String> = code.split_once("SaolaShell(").unwrap().1.split_once("\n    }\n}\n").unwrap().0.lines().skip(1).map(str::to_string).collect();
        let (plain, max) = inline_parts(&body);
        assert!(body.iter().any(|l| l.contains("fun __part2()")) && max <= PART_SIZE + 2_000, "hàm lớn nhất: {max}");
        assert_eq!(plain.iter().filter(|l| l.contains(".weight(1f)")).count(), 120);
        let at = |w: &str| body.iter().position(|l| l.contains(w)).unwrap();
        assert!(at("for (row in") < at("val row = row.value") && at("val row = row.value") < at("fun __part1()"), "{code}");
        // màn ngắn không đổi
        assert!(!kotlin(&page.replace(&cards, &cards[..cards.len() / 20]), &[css]).unwrap().code.contains("__part"));
    }

    #[test]
    fn splitting_only_moves_lines() {
        let many = |n: usize| -> Vec<String> { (0..n).flat_map(|i| wrapped(&format!("Column(modifier = m{i}) {{"), texts(20), "}")).collect() };
        let widths = [wrapped("if (__w >= 900) {", many(2), "} else if (__w >= 600) {"), many(2), wrapped("} else {", many(2), "}")].concat();
        let slots = wrapped("SUIScaffold(header = {\n    Text(text = \"a\")\n}, footer = {\n    Text(text = \"b\")\n}) {", many(4), "}");
        let keyed = wrapped("for (row in rows) {", [vec!["val item = row.value".to_string()], many(4)].concat(), "}");
        for lines in [many(6), [vec!["val __w = 1".to_string()], widths].concat(), slots, keyed] {
            let flat: Vec<String> = lines.iter().flat_map(|l| l.split('\n')).map(|l| l.trim().to_string()).collect();
            assert!(flat.iter().map(|l| measure(l).0).sum::<usize>() > PART_SIZE);
            let out = split_large(lines, &mut Vec::new()).unwrap();
            let (plain, max) = inline_parts(&out);
            assert_eq!(plain, flat);
            assert!(max <= PART_SIZE + 2_000, "{max}");
            // `val` không bị nhốt trong phần đứng trước chỗ dùng nó
            for (i, l) in out.iter().enumerate().filter(|(_, l)| l.trim().starts_with("val ")) {
                assert!(i == 0 || !out[i - 1].contains("fun __part"), "{l}");
            }
        }
    }

    #[test]
    fn a_block_that_cannot_be_split_is_an_error() {
        let spans = "<b>đậm</b> và <i>nghiêng</i> ".repeat(900);
        let err = kotlin(&format!("<template>\n<div class=\"a\"><p>Mở đầu {spans}</p></div>\n</template>"), &[".a { color: red } b { color: blue }"]).err().unwrap().to_string();
        assert!(err.contains("Mở đầu") && err.contains("64 KB") && err.contains("component riêng"), "{err}");
        // tách được từng hàm nhưng cả tệp quá nhiều khối: báo trước
        let mut warnings = Vec::new();
        for (n, warned) in [(FILE_LAMBDAS, 0), (FILE_LAMBDAS + 1, 1)] {
            split_large(vec!["SaolaFlexRow(gap = 0.0.dp) {\n}".to_string(); n], &mut warnings).unwrap();
            assert_eq!(warnings.len(), warned);
        }
    }
}
