//! mfl-core: the fast, memory-safe core of MyFileLab.
//!
//! Used by the `mfl` command-line tool, which the Python app (and later a
//! Tauri UI) can call. Every module mirrors a feature of the Python app and
//! keeps the same rules and error messages.

pub mod fsutil;
pub mod images;
pub mod office;
pub mod pages;
pub mod pdf;
