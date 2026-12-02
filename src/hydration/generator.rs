//! Bộ sinh id hydrate theo ngăn xếp scope. Port của `HydrateIdGenerator.php`.
//!
//! Compiler duyệt cây `.sao` một lần cho mỗi đích (blade, js); hai lần duyệt chỉ
//! ra cùng id nhờ cùng một dãy push/pop.

use super::scope::HydrateIdScope;

#[derive(Clone, Debug)]
pub struct HydrateIdGenerator {
    stack: Vec<HydrateIdScope>,
}

impl Default for HydrateIdGenerator {
    fn default() -> Self {
        Self::new()
    }
}

impl HydrateIdGenerator {
    pub fn new() -> Self {
        Self { stack: vec![HydrateIdScope::default()] }
    }

    pub fn current_scope(&self) -> &HydrateIdScope {
        self.stack.last().expect("scope gốc luôn tồn tại")
    }

    fn current(&mut self) -> &mut HydrateIdScope {
        self.stack.last_mut().expect("scope gốc luôn tồn tại")
    }

    pub fn reset(&mut self) {
        self.stack = vec![HydrateIdScope::default()];
    }

    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    pub fn push_block(&mut self, name: &str) -> String {
        let prefix = format!("block-{name}");
        self.stack.push(HydrateIdScope::new(prefix.clone()));
        prefix
    }

    pub fn next_element(&mut self, tag: &str) -> String {
        self.current().next_element_id(tag)
    }

    pub fn push_element(&mut self, tag: &str) -> String {
        let id = self.current().next_element_id(tag);
        self.stack.push(HydrateIdScope::new(id.clone()));
        id
    }

    pub fn push_reactive(&mut self, kind: &str) -> String {
        let id = self.current().next_reactive_id(kind);
        self.stack.push(HydrateIdScope::new(id.clone()));
        id
    }

    pub fn push_case(&mut self, number: i64) -> String {
        let prefix = format!("{}-case_{number}", self.current_scope().prefix);
        self.stack.push(HydrateIdScope::new(prefix.clone()));
        prefix
    }

    /// Mỗi vòng lặp giữ nguyên tiền tố; chỉ mang theo tên biến lặp (JS và Blade).
    pub fn push_loop_iteration(&mut self, js: &str, blade: Option<&str>) -> String {
        let prefix = self.current_scope().prefix.clone();
        self.stack.push(HydrateIdScope::loop_iteration(prefix.clone(), js, blade));
        prefix
    }

    pub fn next_output(&mut self) -> String {
        self.current().next_output_id()
    }

    pub fn next_component(&mut self) -> String {
        self.current().next_component_id()
    }

    pub fn push_component(&mut self) -> String {
        let id = self.current().next_component_id();
        self.stack.push(HydrateIdScope::new(id.clone()));
        id
    }

    pub fn next_block_outlet(&mut self) -> String {
        self.current().next_block_outlet_id()
    }

    pub fn next_yield(&mut self) -> String {
        self.current().next_yield_id()
    }

    /// Không bao giờ bỏ scope gốc: ở độ sâu 1 trả `None`.
    pub fn pop_scope(&mut self) -> Option<HydrateIdScope> {
        if self.stack.len() <= 1 { None } else { self.stack.pop() }
    }

    pub fn format_js_id(&self, base_id: &str) -> String {
        format!("`{base_id}`")
    }
}
