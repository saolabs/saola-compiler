use super::Symbol;
use std::collections::BTreeMap;

/// Bảng ký hiệu có phân tầng scope. Tầng gốc là khai báo cấp tệp; các tầng chồng lên là biến
/// vòng lặp của `@foreach`. Tra từ tầng TRONG CÙNG ra ngoài (biến vòng lặp che ký hiệu cùng tên).
/// `BTreeMap` cho thứ tự khoá theo byte, khớp `ksort(SORT_STRING)` của gate.
#[derive(Default, Debug, Clone)]
pub struct SymbolTable {
    symbols: BTreeMap<String, Symbol>,
    scopes: Vec<BTreeMap<String, Symbol>>,
}

impl SymbolTable {
    pub fn reset(&mut self) {
        self.symbols.clear();
        self.scopes.clear();
    }
    pub fn add(&mut self, name: &str, symbol: Symbol) {
        self.symbols.insert(name.to_string(), symbol);
    }
    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }
    pub fn get(&self, name: &str) -> Option<&Symbol> {
        if let Some(s) = self.symbols.get(name) {
            return Some(s);
        }
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }
    pub fn push_scope(&mut self) {
        self.scopes.push(BTreeMap::new());
    }
    pub fn pop_scope(&mut self) {
        self.scopes.pop();
    }
    /// Thêm vào scope trong cùng; chưa có scope nào thì rơi về tầng gốc.
    pub fn add_scoped(&mut self, name: &str, symbol: Symbol) {
        match self.scopes.last_mut() {
            Some(scope) => {
                scope.insert(name.to_string(), symbol);
            }
            None => self.add(name, symbol),
        }
    }
    /// Tầng gốc theo thứ tự khoá (dùng cho gate và gỡ lỗi).
    pub fn root_entries(&self) -> impl Iterator<Item = (&String, &Symbol)> {
        self.symbols.iter()
    }
}
