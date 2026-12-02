//! Bộ đếm id theo scope. Port của `HydrateIdScope.php`.

/// Mỗi loại node có BỘ ĐẾM RIÊNG trong cùng một scope.
#[derive(Clone, Debug, Default)]
pub struct HydrateIdScope {
    pub prefix: String,
    pub loop_var: Option<String>,
    pub loop_var_blade: Option<String>,
    element: u32,
    reactive: u32,
    output: u32,
    component: u32,
    yield_: u32,
    block_outlet: u32,
}

/// Tên thẻ không được trùng loại id đặc biệt; không hợp lệ thì dùng `el`.
/// Tương đương `/^(?!(?:output|component|yield|block|foreach|for|while|rc)$)[a-zA-Z][a-zA-Z0-9]*$/`
/// (PCRE cho `$` khớp trước một `\n` cuối, nên bỏ đúng một `\n` khi kiểm).
fn valid_tag(tag: &str) -> bool {
    let t = tag.strip_suffix('\n').unwrap_or(tag);
    const RESERVED: [&str; 8] = ["output", "component", "yield", "block", "foreach", "for", "while", "rc"];
    let mut bytes = t.bytes();
    matches!(bytes.next(), Some(b) if b.is_ascii_alphabetic())
        && bytes.all(|b| b.is_ascii_alphanumeric())
        && !RESERVED.contains(&t)
}

impl HydrateIdScope {
    pub fn new(prefix: impl Into<String>) -> Self {
        Self { prefix: prefix.into(), ..Self::default() }
    }

    pub fn loop_iteration(prefix: impl Into<String>, js: &str, blade: Option<&str>) -> Self {
        Self {
            prefix: prefix.into(),
            loop_var: Some(js.to_string()),
            loop_var_blade: blade.map(str::to_string),
            ..Self::default()
        }
    }

    pub fn next_element_id(&mut self, tag: &str) -> String {
        self.element += 1;
        let tag = if valid_tag(tag) { tag } else { "el" };
        self.with_prefix(&format!("{tag}-{}", self.element))
    }

    pub fn next_reactive_id(&mut self, kind: &str) -> String {
        self.reactive += 1;
        let segment = if kind == "if" || kind == "switch" {
            format!("rc-{kind}-{}", self.reactive)
        } else {
            format!("{kind}-{}", self.reactive)
        };
        self.with_prefix(&segment)
    }

    pub fn next_output_id(&mut self) -> String {
        self.output += 1;
        self.with_prefix(&format!("output-{}", self.output))
    }

    pub fn next_component_id(&mut self) -> String {
        self.component += 1;
        self.with_prefix(&format!("component-{}", self.component))
    }

    pub fn next_block_outlet_id(&mut self) -> String {
        self.block_outlet += 1;
        self.with_prefix(&format!("block-outlet-{}", self.block_outlet))
    }

    pub fn next_yield_id(&mut self) -> String {
        self.yield_ += 1;
        self.with_prefix(&format!("yield-{}", self.yield_))
    }

    fn with_prefix(&self, segment: &str) -> String {
        if self.prefix.is_empty() { segment.to_string() } else { format!("{}-{segment}", self.prefix) }
    }
}
