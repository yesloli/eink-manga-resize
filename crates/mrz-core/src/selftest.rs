//! Self-test skeleton.
//!
//! The report type is intentionally independent from the CLI so that the
//! future GUI (node 27+) and the CLI can both embed the same checks. Real
//! checks (tool probing, engine grid comparison, ...) are added as the
//! corresponding nodes land; node 1 only proves the report pipeline works.

use std::fmt::Write as _;

use crate::env_tools::ToolEnv;
use crate::{APP_NAME, APP_VERSION};

/// One check line in a self-test report.
#[derive(Debug, Clone)]
pub struct Check {
    pub name: &'static str,
    pub passed: bool,
    pub detail: String,
}

/// Aggregated self-test result.
#[derive(Debug, Clone)]
pub struct Report {
    pub app_name: String,
    pub app_version: String,
    pub checks: Vec<Check>,
    /// External tool environment (node 8), rendered like Python bootstrap env:
    /// `ffmpeg` / `calibre` path strings ("" = missing) and `pdf` bool.
    pub env: Option<ToolEnv>,
}

impl Report {
    /// Create an empty report bound to the built-in app identity.
    pub fn new() -> Self {
        Self {
            app_name: APP_NAME.to_string(),
            app_version: APP_VERSION.to_string(),
            checks: Vec::new(),
            env: None,
        }
    }

    /// Append one check result.
    pub fn record(&mut self, name: &'static str, passed: bool, detail: impl Into<String>) {
        self.checks.push(Check {
            name,
            passed,
            detail: detail.into(),
        });
    }

    /// Number of passed checks.
    pub fn passed(&self) -> usize {
        self.checks.iter().filter(|c| c.passed).count()
    }

    /// Number of failed checks.
    pub fn failed(&self) -> usize {
        self.checks.iter().filter(|c| !c.passed).count()
    }

    /// A report is OK only when it has at least one check and none failed.
    pub fn ok(&self) -> bool {
        !self.checks.is_empty() && self.failed() == 0
    }

    /// Render the report as plain text (UTF-8, LF line endings).
    pub fn render_text(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "{} · selftest", self.app_name);
        let _ = writeln!(out, "version: {}", self.app_version);
        let _ = writeln!(
            out,
            "platform: {}/{} (pointer width {} bits)",
            std::env::consts::OS,
            std::env::consts::ARCH,
            std::mem::size_of::<usize>() * 8
        );
        if let Some(env) = &self.env {
            let ffmpeg = if env.ffmpeg.is_empty() {
                "(未找到)"
            } else {
                env.ffmpeg.as_str()
            };
            let calibre = if env.calibre.is_empty() {
                "(未找到)"
            } else {
                env.calibre.as_str()
            };
            let _ = writeln!(out, "environment:");
            let _ = writeln!(out, "  ffmpeg: {}", ffmpeg);
            let _ = writeln!(out, "  calibre: {}", calibre);
            let _ = writeln!(out, "  pdf: {}", env.pdf);
        }
        let _ = writeln!(out, "checks:");
        for check in &self.checks {
            let mark = if check.passed { "PASS" } else { "FAIL" };
            let _ = writeln!(out, "  [{}] {} — {}", mark, check.name, check.detail);
        }
        let _ = writeln!(
            out,
            "result: {} passed, {} failed",
            self.passed(),
            self.failed()
        );
        out
    }
}

impl Default for Report {
    fn default() -> Self {
        Self::new()
    }
}

/// Run the built-in self-test checks and return the report.
///
/// Environment probing never fails the self-test when tools are missing:
/// missing ffmpeg / Calibre / PDFium is a supported fallback state (node 8).
pub fn run() -> Report {
    let mut report = Report::new();

    report.record("core.app_name", !APP_NAME.is_empty(), APP_NAME.to_string());
    report.record("core.version", !APP_VERSION.is_empty(), APP_VERSION);
    report.record(
        "core.platform",
        !std::env::consts::ARCH.is_empty(),
        format!("{}/{}", std::env::consts::OS, std::env::consts::ARCH),
    );

    let env = ToolEnv::detect(None, None);
    let summary = env.summary();
    report.env = Some(env);
    report.record("env.detect", true, summary);

    let rendered = report.render_text();
    report.record(
        "core.report_render",
        rendered.contains("result:") && rendered.contains("core.version"),
        format!("{} bytes rendered", rendered.len()),
    );

    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skeleton_report_passes() {
        let report = run();
        assert!(report.ok(), "selftest must pass");
        assert!(report.passed() >= 5);
        assert!(report.env.is_some());
        let text = report.render_text();
        assert!(text.contains("result:"));
        assert!(text.contains("environment:"));
        assert!(text.contains("  ffmpeg: "));
        assert!(text.contains("  calibre: "));
        assert!(text.contains("  pdf: "));
    }
}
