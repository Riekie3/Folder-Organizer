//! Pictures shown in place of a drawn folder (`PocController.ChooseFolderPicture`).
//! The chosen file is only ever decoded as an image; the app keeps its own copy.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gf_core::log::DiagnosticService;
use gf_ui::appearance::AppearanceService;
use gf_ui::dialogs::{GlassMessageBox, GlassMessageBoxOptions, GlassMessageKind};
use gf_win::wic::max_frame_dimension;
use windows::Win32::Foundation::HWND;

const BYTES_PER_MB: u64 = 1024 * 1024;
/// C# `MaxPictureBytes`.
const MAX_PICTURE_MB: u64 = 10;

/// Checks that `source` is small enough and really is a picture.
pub fn check(source: &Path) -> Result<(), String> {
    let size = std::fs::metadata(source).map_err(|e| e.to_string())?.len();
    if size > MAX_PICTURE_MB * BYTES_PER_MB {
        return Err(format!(
            "The picture is {} MB; the limit is {MAX_PICTURE_MB} MB.",
            size / BYTES_PER_MB
        ));
    }
    match max_frame_dimension(source) {
        Ok(pixels) if pixels > 0 => Ok(()),
        _ => Err("The file has no picture in it.".to_owned()),
    }
}

/// Copies `source` into `dir` for `folder_id` and returns the copy's path.
pub fn store(source: &Path, folder_id: &str, dir: &Path) -> Result<PathBuf, String> {
    check(source)?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let extension = source
        .extension()
        .and_then(|s| s.to_str())
        .map_or_else(|| "png".to_owned(), str::to_ascii_lowercase);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let copy = dir.join(format!("{folder_id}-{stamp}.{extension}"));
    std::fs::copy(source, &copy).map_err(|e| e.to_string())?;
    Ok(copy)
}

/// Tells the user why a picture was not used.
pub fn report_rejected(
    owner: Option<HWND>,
    appearance: &AppearanceService,
    log: Option<&DiagnosticService>,
    reason: &str,
) {
    if let Some(log) = log {
        log.log_warn(&format!("Folder picture rejected: {reason}"), None);
    }
    let message = format!("That picture can't be used.\n\n{reason}");
    GlassMessageBox::show(
        owner,
        appearance,
        &GlassMessageBoxOptions::new("Change icon", &message).with_kind(GlassMessageKind::Warning),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use gf_win::com::ComApartment;
    use gf_win::wic::encode_png_pbgra;

    #[test]
    fn only_real_pictures_within_the_limit_are_copied() {
        let _com = ComApartment::init_apartment().unwrap();
        let root = std::env::temp_dir().join(format!("gf-folder-picture-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let dir = root.join("folder-icons");

        let good = root.join("Good.PNG");
        encode_png_pbgra(&good, &[0xFF; 4 * 4 * 4], 4, 4).unwrap();
        let copy = store(&good, "work", &dir).unwrap();
        assert!(copy.starts_with(&dir) && copy.extension().is_some_and(|e| e == "png"));
        assert_eq!(std::fs::read(&copy).unwrap(), std::fs::read(&good).unwrap());

        let text = root.join("notes.png");
        std::fs::write(&text, "not a picture").unwrap();
        let reason = store(&text, "work", &dir).unwrap_err();
        assert!(reason.contains("no picture"), "{reason}");

        let big = root.join("big.png");
        let file = std::fs::File::create(&big).unwrap();
        file.set_len(11 * BYTES_PER_MB).unwrap();
        let reason = store(&big, "work", &dir).unwrap_err();
        assert!(reason.contains("limit is 10 MB"), "{reason}");

        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
