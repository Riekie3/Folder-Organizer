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
    /// `--tray`: launched from Windows startup; waits for Explorer shell +
    /// `startupDelaySeconds` before creating desktop tiles.
    pub tray: bool,
    /// `--reset`: deletes the saved tile layout file before placing folders.
    pub reset: bool,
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
            } else if arg == "--tray" {
                parsed.tray = true;
            } else if arg == "--reset" {
                parsed.reset = true;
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
        assert_eq!(parse(&[]), Ok(CommandLine::default()));
    }

    #[test]
    fn data_dir_takes_the_following_argument() {
        assert_eq!(
            parse(&["--data-dir", r"C:\temp\gf-test"]),
            Ok(CommandLine {
                data_dir: Some(PathBuf::from(r"C:\temp\gf-test")),
                ..CommandLine::default()
            })
        );
        assert_eq!(
            parse(&["--render-samples", r"C:\temp\shots"]),
            Ok(CommandLine {
                render_samples: Some(PathBuf::from(r"C:\temp\shots")),
                ..CommandLine::default()
            })
        );
        assert_eq!(
            parse(&["--gallery"]),
            Ok(CommandLine {
                gallery: true,
                ..CommandLine::default()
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
    fn tray_reset_and_host_flags_parse_and_unknown_flags_are_ignored() {
        assert_eq!(
            parse(&[
                "--tray",
                "--reset",
                "--unknown-flag",
                "--host=owned",
                "--data-dir",
                r"C:\gf",
            ]),
            Ok(CommandLine {
                data_dir: Some(PathBuf::from(r"C:\gf")),
                host_kind: DesktopHostKind::Owned,
                tray: true,
                reset: true,
                ..CommandLine::default()
            })
        );
        assert_eq!(
            parse(&["--host=child-defview"]),
            Ok(CommandLine {
                host_kind: DesktopHostKind::ChildDefView,
                ..CommandLine::default()
            })
        );
        assert_eq!(
            parse(&["--host=child-progman"]),
            Ok(CommandLine {
                host_kind: DesktopHostKind::ChildProgman,
                ..CommandLine::default()
            })
        );
    }

    #[test]
    fn the_last_data_dir_wins() {
        assert_eq!(
            parse(&["--data-dir", r"C:\first", "--data-dir", r"C:\second"]),
            Ok(CommandLine {
                data_dir: Some(PathBuf::from(r"C:\second")),
                ..CommandLine::default()
            })
        );
    }
}
