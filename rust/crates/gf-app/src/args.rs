//! Command line parsing.
//!
//! Wires `--data-dir <dir>` (dev override) and `--host=<kind>` (section 5.5).
//! The remaining flags (`--tray`, `--reset`, `--render-samples <dir>`) are
//! wired by the steps that implement them.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::desktop::DesktopHostKind;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct CommandLine {
    /// `--data-dir <dir>`: overrides the roaming data root (`<dir>`) and the
    /// local data root (`<dir>\local`) through `AppPaths::with_data_dir`.
    pub data_dir: Option<PathBuf>,
    /// `--host=owned|child-defview|child-progman`: desktop host kind (default `Owned`).
    pub host_kind: DesktopHostKind,
    /// `--render-samples <dir>`: renders the synthetic sample scene off-screen
    /// into `<dir>` and exits cleanly without showing any window.
    pub render_samples: Option<PathBuf>,
    /// `--gallery`: dev-only interactive window showing every R3.5 control in
    /// Dark and Light themes.
    pub gallery: bool,
}

impl CommandLine {
    /// Parses the arguments after the executable name. Unknown arguments are
    /// ignored for now, like the C# app ignores arguments it does not know.
    pub fn parse(args: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let mut parsed = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            if arg == "--data-dir" {
                let value = args
                    .next()
                    .ok_or_else(|| "--data-dir needs a directory".to_string())?;
                if value.is_empty() {
                    return Err("--data-dir needs a directory".to_string());
                }
                parsed.data_dir = Some(PathBuf::from(value));
            } else if arg == "--render-samples" {
                let value = args
                    .next()
                    .ok_or_else(|| "--render-samples needs a directory".to_string())?;
                if value.is_empty() {
                    return Err("--render-samples needs a directory".to_string());
                }
                parsed.render_samples = Some(PathBuf::from(value));
            } else if arg == "--gallery" {
                parsed.gallery = true;
            } else if let Some(text) = arg.to_str()
                && let Some(value) = text.strip_prefix("--host=")
            {
                parsed.host_kind = DesktopHostKind::parse(Some(value));
            }
        }
        Ok(parsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<CommandLine, String> {
        CommandLine::parse(args.iter().map(OsString::from))
    }

    #[test]
    fn no_arguments_means_default_data_paths() {
        assert_eq!(
            parse(&[]),
            Ok(CommandLine {
                data_dir: None,
                host_kind: DesktopHostKind::Owned,
                render_samples: None,
                gallery: false,
            })
        );
    }

    #[test]
    fn data_dir_takes_the_following_argument() {
        assert_eq!(
            parse(&["--data-dir", r"C:\temp\gf-test"]),
            Ok(CommandLine {
                data_dir: Some(PathBuf::from(r"C:\temp\gf-test")),
                host_kind: DesktopHostKind::Owned,
                render_samples: None,
                gallery: false,
            })
        );
        assert_eq!(
            parse(&["--render-samples", r"C:\temp\shots"]),
            Ok(CommandLine {
                data_dir: None,
                host_kind: DesktopHostKind::Owned,
                render_samples: Some(PathBuf::from(r"C:\temp\shots")),
                gallery: false,
            })
        );
        assert_eq!(
            parse(&["--gallery"]),
            Ok(CommandLine {
                data_dir: None,
                host_kind: DesktopHostKind::Owned,
                render_samples: None,
                gallery: true,
            })
        );
    }

    #[test]
    fn missing_or_empty_data_dir_is_an_error() {
        assert_eq!(
            parse(&["--data-dir"]),
            Err("--data-dir needs a directory".to_string())
        );
        assert_eq!(
            parse(&["--data-dir", ""]),
            Err("--data-dir needs a directory".to_string())
        );
        assert_eq!(
            parse(&["--render-samples"]),
            Err("--render-samples needs a directory".to_string())
        );
    }

    #[test]
    fn flags_not_yet_wired_are_ignored() {
        assert_eq!(
            parse(&["--tray", "--reset", "--host=owned", "--data-dir", r"C:\gf",]),
            Ok(CommandLine {
                data_dir: Some(PathBuf::from(r"C:\gf")),
                host_kind: DesktopHostKind::Owned,
                render_samples: None,
                gallery: false,
            })
        );
        assert_eq!(
            parse(&["--host=child-defview"]),
            Ok(CommandLine {
                data_dir: None,
                host_kind: DesktopHostKind::ChildDefView,
                render_samples: None,
                gallery: false,
            })
        );
        assert_eq!(
            parse(&["--host=child-progman"]),
            Ok(CommandLine {
                data_dir: None,
                host_kind: DesktopHostKind::ChildProgman,
                render_samples: None,
                gallery: false,
            })
        );
    }

    #[test]
    fn the_last_data_dir_wins() {
        assert_eq!(
            parse(&["--data-dir", r"C:\first", "--data-dir", r"C:\second"]),
            Ok(CommandLine {
                data_dir: Some(PathBuf::from(r"C:\second")),
                host_kind: DesktopHostKind::Owned,
                render_samples: None,
                gallery: false,
            })
        );
    }
}
