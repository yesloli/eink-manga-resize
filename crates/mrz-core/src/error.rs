//! Unified error type and readable-message taxonomy (node 26).
//!
//! The module-level error enums (`ArchiveError`, `PdfError`, `ImageError`,
//! `ConfigError`, `PdfProbeError`) keep their existing messages so the Python
//! parity baselines stay byte-identical; they all convert into [`MrzError`]
//! so callers (CLI / GUI / tests) can classify an error without parsing
//! Chinese text. New robustness helpers (file collection warnings, output
//! planning, the worker panic guard, simulated disk-full writes) return or
//! construct `MrzError` directly.
//!
//! Kinds (`ErrorKind::code()`): `io`, `archive`, `xml`, `pdf`, `image`,
//! `config`, `tool`, `unsupported`, `occupied`, `internal`.

use std::any::Any;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::archive_prep::PdfProbeError;
use crate::config_store::ConfigError;
use crate::image_backend::ImageError;
use crate::pdf_backend::PdfError;
use crate::zip_epub::ArchiveError;

/// Coarse error category shared by CLI reports, logs and tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorKind {
    /// File read/write, permissions, long paths, disk full, sharing violations.
    Io,
    /// Damaged / invalid ZIP / EPUB container.
    Archive,
    /// XML parse / invalid container metadata.
    Xml,
    /// PDFium load or page render failure.
    Pdf,
    /// Image decode / encode failure.
    Image,
    /// Invalid configuration or output directory settings.
    Config,
    /// Missing or failing external tool (ffmpeg, Calibre, PDFium library).
    Tool,
    /// Unsupported file type / feature.
    Unsupported,
    /// Destination is locked, read-only or otherwise not replaceable.
    Occupied,
    /// Unexpected internal failure (worker panic, invariant break).
    Internal,
}

impl ErrorKind {
    /// Stable ASCII code for JSON fields, logs and tests.
    pub fn code(self) -> &'static str {
        match self {
            Self::Io => "io",
            Self::Archive => "archive",
            Self::Xml => "xml",
            Self::Pdf => "pdf",
            Self::Image => "image",
            Self::Config => "config",
            Self::Tool => "tool",
            Self::Unsupported => "unsupported",
            Self::Occupied => "occupied",
            Self::Internal => "internal",
        }
    }

    /// Short readable Chinese label.
    pub fn label(self) -> &'static str {
        match self {
            Self::Io => "文件读写",
            Self::Archive => "压缩包",
            Self::Xml => "XML 解析",
            Self::Pdf => "PDF",
            Self::Image => "图片处理",
            Self::Config => "配置",
            Self::Tool => "外部工具",
            Self::Unsupported => "不支持的格式",
            Self::Occupied => "输出被占用",
            Self::Internal => "内部错误",
        }
    }

    /// Every kind in declaration order (for tests / UI legends).
    pub const ALL: [ErrorKind; 10] = [
        Self::Io,
        Self::Archive,
        Self::Xml,
        Self::Pdf,
        Self::Image,
        Self::Config,
        Self::Tool,
        Self::Unsupported,
        Self::Occupied,
        Self::Internal,
    ];
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

/// Unified error: readable Chinese `message` plus optional structured context.
///
/// `Display` is exactly `message` (so existing logs / CLI output stay
/// readable without extra decoration). `path`, `detail` and `io_kind` carry
/// the machine-readable parts for callers that need them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MrzError {
    kind: ErrorKind,
    message: String,
    path: Option<PathBuf>,
    detail: Option<String>,
    io_kind: Option<io::ErrorKind>,
}

impl MrzError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            path: None,
            detail: None,
            io_kind: None,
        }
    }

    /// Configuration / output-location error (e.g. `请选择输出目录。`).
    pub fn config(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Config, message)
    }

    /// Unsupported file type / feature.
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Unsupported, message)
    }

    /// Unexpected internal failure (worker panic, invariant break).
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Internal, message)
    }

    /// File I/O error formatted as `"{action}（{path}）：{source}"`, carrying
    /// the path, the source text and the `io::ErrorKind` classification.
    pub fn io(path: &Path, action: &str, source: &io::Error) -> Self {
        Self {
            kind: ErrorKind::Io,
            message: format!("{action}（{}）：{source}", path.display()),
            path: Some(path.to_path_buf()),
            detail: Some(source.to_string()),
            io_kind: Some(source.kind()),
        }
    }

    pub fn with_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.path = Some(path.into());
        self
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn with_io_kind(mut self, kind: io::ErrorKind) -> Self {
        self.io_kind = Some(kind);
        self
    }

    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }

    pub fn io_kind(&self) -> Option<io::ErrorKind> {
        self.io_kind
    }

    pub fn is_permission_denied(&self) -> bool {
        self.io_kind == Some(io::ErrorKind::PermissionDenied)
    }

    pub fn is_storage_full(&self) -> bool {
        self.io_kind == Some(io::ErrorKind::StorageFull)
    }

    pub fn is_not_found(&self) -> bool {
        self.io_kind == Some(io::ErrorKind::NotFound)
    }

    /// Convert a caught panic payload into a readable internal error.
    pub fn from_panic(payload: &(dyn Any + Send)) -> Self {
        let msg = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "未知原因".to_owned());
        Self::internal(format!("内部错误：{msg}"))
    }
}

impl fmt::Display for MrzError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for MrzError {}

impl From<ArchiveError> for MrzError {
    fn from(err: ArchiveError) -> Self {
        let message = err.to_string();
        match &err {
            ArchiveError::Io { path, source } | ArchiveError::Write { path, source } => {
                Self::new(ErrorKind::Io, message)
                    .with_path(path.clone())
                    .with_detail(source.to_string())
                    .with_io_kind(source.kind())
            }
            ArchiveError::WriteZip { path, .. } | ArchiveError::Zip { path, .. } => {
                Self::new(ErrorKind::Archive, message).with_path(path.clone())
            }
            ArchiveError::Xml(detail) => {
                Self::new(ErrorKind::Xml, message).with_detail(detail.clone())
            }
            ArchiveError::InvalidEpub(_)
            | ArchiveError::MissingEntry(_)
            | ArchiveError::UnsafeEntry(_) => Self::new(ErrorKind::Archive, message),
            ArchiveError::Commit { dst, source } => Self::new(ErrorKind::Occupied, message)
                .with_path(dst.clone())
                .with_detail(source.to_string())
                .with_io_kind(source.kind()),
        }
    }
}

impl From<PdfError> for MrzError {
    fn from(err: PdfError) -> Self {
        let message = err.to_string();
        match &err {
            PdfError::MissingLibrary => Self::new(ErrorKind::Tool, message),
            PdfError::Other(detail) => {
                Self::new(ErrorKind::Pdf, message).with_detail(detail.clone())
            }
        }
    }
}

impl From<ImageError> for MrzError {
    fn from(err: ImageError) -> Self {
        let message = err.to_string();
        match &err {
            ImageError::Io { path, source } => Self::new(ErrorKind::Io, message)
                .with_path(path.clone())
                .with_detail(source.to_string())
                .with_io_kind(source.kind()),
            ImageError::Decode { path, source } => Self::new(ErrorKind::Image, message)
                .with_path(path.clone())
                .with_detail(source.to_string()),
            ImageError::Encode {
                path,
                message: detail,
            } => Self::new(ErrorKind::Image, message)
                .with_path(path.clone())
                .with_detail(detail.clone()),
            ImageError::Ffmpeg { message: detail } => {
                Self::new(ErrorKind::Tool, message).with_detail(detail.clone())
            }
        }
    }
}

impl From<ConfigError> for MrzError {
    fn from(err: ConfigError) -> Self {
        let message = err.to_string();
        match &err {
            ConfigError::Io { path, source } => Self::new(ErrorKind::Config, message)
                .with_path(path.clone())
                .with_detail(source.to_string())
                .with_io_kind(source.kind()),
        }
    }
}

impl From<PdfProbeError> for MrzError {
    fn from(err: PdfProbeError) -> Self {
        let message = err.to_string();
        match err {
            PdfProbeError::Unsupported => Self::new(ErrorKind::Unsupported, message),
        }
    }
}

impl From<io::Error> for MrzError {
    fn from(err: io::Error) -> Self {
        let kind = err.kind();
        Self::new(ErrorKind::Io, err.to_string()).with_io_kind(kind)
    }
}

/// Convenience alias for APIs that return the unified error.
pub type MrzResult<T> = Result<T, MrzError>;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::ErrorKind as IoKind;

    fn assert_kind(err: &MrzError, kind: ErrorKind, code: &str) {
        assert_eq!(err.kind(), kind, "kind of {err}");
        assert_eq!(err.kind().code(), code, "code of {err}");
    }

    fn denied() -> io::Error {
        io::Error::new(IoKind::PermissionDenied, "拒绝访问（测试）")
    }

    #[test]
    fn error_kind_codes_and_labels_are_unique() {
        let mut codes: Vec<&str> = ErrorKind::ALL.iter().map(|k| k.code()).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), ErrorKind::ALL.len(), "codes must be unique");
        let mut labels: Vec<&str> = ErrorKind::ALL.iter().map(|k| k.label()).collect();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!(labels.len(), ErrorKind::ALL.len(), "labels must be unique");
        for k in ErrorKind::ALL {
            assert_eq!(k.to_string(), k.label());
        }
    }

    #[test]
    fn module_errors_convert_with_readable_messages_and_kinds() {
        let dir = std::env::temp_dir();

        // ArchiveError variants
        let e: MrzError = ArchiveError::Io {
            path: dir.join("a.epub"),
            source: denied(),
        }
        .into();
        assert_kind(&e, ErrorKind::Io, "io");
        assert!(e.is_permission_denied());
        assert!(e.to_string().starts_with("读取失败（"));
        assert_eq!(e.path(), Some(dir.join("a.epub").as_path()));

        let e: MrzError = ArchiveError::Write {
            path: dir.join("b.epub.mrz_tmp"),
            source: io::Error::new(IoKind::StorageFull, "磁盘已满（测试）"),
        }
        .into();
        assert_kind(&e, ErrorKind::Io, "io");
        assert!(e.is_storage_full());
        assert!(e.to_string().starts_with("写入失败（"));
        assert!(e.detail().unwrap().contains("磁盘已满"));

        let e: MrzError = ArchiveError::WriteZip {
            path: dir.join("b.epub.mrz_tmp"),
            source: zip::result::ZipError::UnsupportedArchive("测试"),
        }
        .into();
        assert_kind(&e, ErrorKind::Archive, "archive");
        assert!(e.to_string().contains("写入压缩包失败"));

        let e: MrzError = ArchiveError::InvalidEpub("测试".to_owned()).into();
        assert_kind(&e, ErrorKind::Archive, "archive");
        assert_eq!(e.to_string(), "不是有效的 EPUB：测试");

        let e: MrzError = ArchiveError::UnsafeEntry("../x".to_owned()).into();
        assert_kind(&e, ErrorKind::Archive, "archive");
        assert_eq!(e.to_string(), "压缩包条目路径不安全：../x");

        let e: MrzError = ArchiveError::Xml("坏 XML".to_owned()).into();
        assert_kind(&e, ErrorKind::Xml, "xml");
        assert_eq!(e.to_string(), "XML 解析失败：坏 XML");

        let e: MrzError = ArchiveError::Commit {
            dst: dir.join("out.epub"),
            source: denied(),
        }
        .into();
        assert_kind(&e, ErrorKind::Occupied, "occupied");
        assert!(e.is_permission_denied());
        assert!(e.to_string().contains("无法覆盖「out.epub」"));

        // PdfError
        let e: MrzError = PdfError::MissingLibrary.into();
        assert_kind(&e, ErrorKind::Tool, "tool");
        assert_eq!(e.to_string(), "缺少 PDF 组件");
        let e: MrzError =
            PdfError::Other("Failed to load document (PDFium: Data format error).".to_owned())
                .into();
        assert_kind(&e, ErrorKind::Pdf, "pdf");
        assert!(e.to_string().contains("Data format error"));

        // ImageError
        let e: MrzError = ImageError::Io {
            path: dir.join("x.png"),
            source: denied(),
        }
        .into();
        assert_kind(&e, ErrorKind::Io, "io");
        let e: MrzError = ImageError::Ffmpeg {
            message: "退出码 1".to_owned(),
        }
        .into();
        assert_kind(&e, ErrorKind::Tool, "tool");
        assert_eq!(e.to_string(), "ffmpeg 处理失败：退出码 1");

        // ConfigError
        let e: MrzError = ConfigError::Io {
            path: dir.join("config.json"),
            source: denied(),
        }
        .into();
        assert_kind(&e, ErrorKind::Config, "config");
        assert!(e.to_string().contains("无法写入配置"));

        // PdfProbeError
        let e: MrzError = PdfProbeError::Unsupported.into();
        assert_kind(&e, ErrorKind::Unsupported, "unsupported");

        // io::Error
        let e: MrzError = io::Error::new(IoKind::NotFound, "missing").into();
        assert_kind(&e, ErrorKind::Io, "io");
        assert!(e.is_not_found());
    }

    #[test]
    fn constructors_set_structured_fields_and_panic_text_is_readable() {
        let e = MrzError::io(Path::new("D:/x/out.epub"), "写入失败", &denied());
        assert_eq!(e.kind(), ErrorKind::Io);
        assert_eq!(e.message(), "写入失败（D:/x/out.epub）：拒绝访问（测试）");
        assert_eq!(e.to_string(), e.message());
        assert_eq!(e.path(), Some(Path::new("D:/x/out.epub")));
        assert_eq!(e.detail(), Some("拒绝访问（测试）"));
        assert_eq!(e.io_kind(), Some(IoKind::PermissionDenied));
        assert!(e.is_permission_denied());

        let e = MrzError::config("请选择输出目录。")
            .with_path("D:/out")
            .with_detail("missing");
        assert_eq!(e.kind(), ErrorKind::Config);
        assert_eq!(e.to_string(), "请选择输出目录。");
        assert_eq!(e.path(), Some(Path::new("D:/out")));
        assert_eq!(e.detail(), Some("missing"));

        assert_eq!(
            MrzError::unsupported("不支持的格式").kind().code(),
            "unsupported"
        );
        assert_eq!(MrzError::internal("坏了").kind().code(), "internal");

        let s: &str = "扫描线程爆炸";
        let e = MrzError::from_panic(&s);
        assert_eq!(e.kind(), ErrorKind::Internal);
        assert_eq!(e.to_string(), "内部错误：扫描线程爆炸");
        let owned = String::from("处理线程爆炸");
        let e = MrzError::from_panic(&owned);
        assert_eq!(e.to_string(), "内部错误：处理线程爆炸");
        let other: u8 = 7;
        let e = MrzError::from_panic(&other);
        assert_eq!(e.to_string(), "内部错误：未知原因");
    }
}
