//! `mrz-core` — pure-logic core for the Rust rewrite of 墨水屏阅读器点对点适配.
//!
//! Node 1 (see `Rust版重写-方案与进度.md`) only establishes the crate
//! skeleton and the `--selftest` hook. Engine modules (targets, verdicts,
//! scan, novel/comic rewrite, ...) are ported node by node and compared
//! against the Python baseline.

pub mod archive_prep;
pub mod calib_page;
pub mod calib_shot;
pub mod catalog;
pub mod catalog_data;
pub mod comic;
pub mod comic_scan;
pub mod config;
pub mod config_store;
pub mod env_tools;
pub mod epub_process;
pub mod error;
pub mod file_ops;
pub mod html_util;
pub mod image_backend;
pub mod image_probe;
pub mod kf8_process;
pub mod novel;
pub mod novel_process;
pub mod novel_rewrite;
pub mod novel_scan;
pub mod pdf_backend;
pub mod pdf_process;
pub mod pipeline;
pub mod progress;
pub mod rewrite;
pub mod selftest;
pub mod task_engine;
pub mod zip_epub;
pub mod zip_process;

/// Product display name shared by CLI reports and, later, the GUI.
pub const APP_NAME: &str = "墨水屏阅读器点对点适配";

/// Crate version taken from `Cargo.toml`.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
