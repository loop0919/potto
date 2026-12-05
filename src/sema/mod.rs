//! 意味解析。名前解決は resolve.rs、組み込みの名前は builtins.rs、型推論は infer/、f 文字列の書式は
//! format.rs。

pub mod builtins;
pub mod checked;
pub mod format;
pub mod infer;
pub mod resolve;
pub mod types;

pub use checked::*;
pub use infer::check;
