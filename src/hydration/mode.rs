/// Chế độ mã hoá hydrate id. Giá trị lạ rơi về `Md5` như `IdMode::fromString` (PHP).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdMode {
    Terse,
    Compact,
    Md5,
    Raw,
}

impl IdMode {
    pub fn parse(value: &str) -> Self {
        match value {
            "terse" => Self::Terse,
            "compact" => Self::Compact,
            "raw" => Self::Raw,
            _ => Self::Md5,
        }
    }
}
