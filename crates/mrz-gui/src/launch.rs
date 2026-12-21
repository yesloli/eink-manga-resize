//! Command-line parsing for the native GUI binary (node 33).
//!
//! Kept in the library so tests can cover every branch without spawning a
//! window: `mrz-gui [--] [PATH ...]` opens the window and loads the paths
//! (files or folders) immediately; `--selftest` / `--version` / `--help`
//! keep their node-27 behaviour.

use std::path::PathBuf;

/// What the binary was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    /// Start (or hand off to) the GUI window with optional files/folders.
    Window {
        paths: Vec<PathBuf>,
    },
    Selftest,
    Version,
    Help,
    /// Unknown flag / bad usage (exit code 2).
    Error(String),
}

/// Parse `args` (without the program name).
pub fn parse_args(args: &[String]) -> Launch {
    if args.is_empty() {
        return Launch::Window { paths: Vec::new() };
    }
    if args.len() == 1 {
        match args[0].as_str() {
            "--selftest" => return Launch::Selftest,
            "--version" | "-V" => return Launch::Version,
            "--help" | "-h" => return Launch::Help,
            _ => {}
        }
    }
    let mut paths = Vec::new();
    let mut literal = false;
    for a in args {
        if !literal && a == "--" {
            literal = true;
            continue;
        }
        if !literal && a == "--selftest" {
            return Launch::Error("--selftest cannot be combined with other arguments".to_owned());
        }
        if !literal && a.starts_with('-') {
            return Launch::Error(format!("unknown argument: {a}"));
        }
        paths.push(PathBuf::from(a));
    }
    if paths.is_empty() {
        return Launch::Error("no paths given after `--`".to_owned());
    }
    Launch::Window { paths }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn parses_flags_paths_and_errors() {
        assert_eq!(parse_args(&[]), Launch::Window { paths: vec![] });
        assert_eq!(parse_args(&s(&["--selftest"])), Launch::Selftest);
        assert_eq!(parse_args(&s(&["--version"])), Launch::Version);
        assert_eq!(parse_args(&s(&["-V"])), Launch::Version);
        assert_eq!(parse_args(&s(&["--help"])), Launch::Help);
        assert_eq!(parse_args(&s(&["-h"])), Launch::Help);

        assert_eq!(
            parse_args(&s(&["D:\\books\\a.epub", "D:\\books\\b.mobi"])),
            Launch::Window {
                paths: vec![
                    PathBuf::from("D:\\books\\a.epub"),
                    PathBuf::from("D:\\books\\b.mobi")
                ]
            }
        );
        // `--` allows a path that starts with a dash.
        assert_eq!(
            parse_args(&s(&["--", "-weird-name.epub"])),
            Launch::Window {
                paths: vec![PathBuf::from("-weird-name.epub")]
            }
        );
        assert!(matches!(parse_args(&s(&["--bogus"])), Launch::Error(_)));
        assert!(matches!(
            parse_args(&s(&["a.epub", "--bogus"])),
            Launch::Error(_)
        ));
        assert!(matches!(
            parse_args(&s(&["--selftest", "a.epub"])),
            Launch::Error(_)
        ));
        assert!(matches!(
            parse_args(&s(&["--version", "x"])),
            Launch::Error(_)
        ));
        assert!(matches!(parse_args(&s(&["--"])), Launch::Error(_)));
    }
}
