//! The right-click menu of a desktop folder and the question it asks before
//! deleting one. The app and `--render-samples` both build them here, so the
//! sample pictures always show the real wording and order.

use gf_core::layout::MonitorDescriptor;
use gf_core::model::{FolderDef, FolderSize};
use gf_ui::dialogs::{GlassMessageBoxOptions, GlassMessageButtons, GlassMessageKind};
use gf_ui::menu::{GlassMenuItem, MenuPicture};

use crate::tile::FolderIconView;

pub const MENU_CMD_OPEN: u32 = 1;
pub const MENU_CMD_RENAME: u32 = 2;
pub const MENU_CMD_ADD_APPLICATION: u32 = 3;
pub const MENU_CMD_ADD_FILES: u32 = 4;
pub const MENU_CMD_ADD_FOLDERS: u32 = 5;
pub const MENU_CMD_APPEARANCE: u32 = 6;
pub const MENU_CMD_DELETE: u32 = 7;
pub const MENU_CMD_SETTINGS: u32 = 8;
pub const MENU_CMD_SIZE_SMALL: u32 = 10;
pub const MENU_CMD_SIZE_MEDIUM: u32 = 11;
pub const MENU_CMD_SIZE_LARGE: u32 = 12;
pub const MENU_CMD_CHOOSE_PICTURE: u32 = 20;
pub const MENU_CMD_REMOVE_PICTURE: u32 = 21;
pub const MENU_CMD_EXIT: u32 = 99;
pub const MENU_CMD_GLYPH_BASE: u32 = 500;
pub const MENU_CMD_MOVE_MONITOR_BASE: u32 = 1000;

pub const FOLDER_GLYPHS: &[&str] = &[
    "Folder",
    "Briefcase",
    "Gamepad",
    "Play",
    "Gear",
    "Code",
    "Palette",
    "Document",
];

/// Builds the menu for `folder`; `home_monitor` is the key of the monitor it
/// belongs to.
pub fn build_tile_menu(
    folder: &FolderDef,
    monitors: &[MonitorDescriptor],
    home_monitor: Option<&str>,
) -> Vec<GlassMenuItem> {
    let has_picture = folder
        .custom_icon_path
        .as_deref()
        .is_some_and(|p| !p.is_empty());
    let mut icon_items: Vec<GlassMenuItem> = FOLDER_GLYPHS
        .iter()
        .zip(MENU_CMD_GLYPH_BASE..)
        .map(|(&glyph, id)| {
            let label = if glyph == "Folder" {
                "Plain folder"
            } else {
                glyph
            };
            let preview = FolderIconView::from_folder(&FolderDef {
                color_a: folder.color_a.clone(),
                color_b: folder.color_b.clone(),
                style: folder.style,
                glyph: glyph.to_owned(),
                ..FolderDef::default()
            });
            GlassMenuItem::checkable(id, label, !has_picture && folder.glyph == glyph).with_picture(
                MenuPicture::new(move |canvas, rect| {
                    preview.paint(canvas, rect);
                }),
            )
        })
        .collect();
    icon_items.push(GlassMenuItem::Separator);
    icon_items.push(GlassMenuItem::action(
        MENU_CMD_CHOOSE_PICTURE,
        "Choose Picture...",
    ));
    icon_items.push(GlassMenuItem::action_enabled(
        MENU_CMD_REMOVE_PICTURE,
        "Remove Picture",
        has_picture,
    ));
    let size_items = [
        (MENU_CMD_SIZE_SMALL, "Small", FolderSize::Small),
        (MENU_CMD_SIZE_MEDIUM, "Medium", FolderSize::Medium),
        (MENU_CMD_SIZE_LARGE, "Large", FolderSize::Large),
    ]
    .into_iter()
    .map(|(id, label, size)| GlassMenuItem::checkable(id, label, folder.size == size))
    .collect();
    let monitor_items = monitors
        .iter()
        .zip(MENU_CMD_MOVE_MONITOR_BASE..)
        .map(|(monitor, id)| {
            let is_home = home_monitor.is_some_and(|key| key.eq_ignore_ascii_case(&monitor.key));
            GlassMenuItem::checkable(id, &monitor.name, is_home)
        })
        .collect();
    vec![
        GlassMenuItem::action(MENU_CMD_OPEN, "Open"),
        GlassMenuItem::action(MENU_CMD_RENAME, "Rename..."),
        GlassMenuItem::submenu("Change Icon", icon_items),
        GlassMenuItem::action(MENU_CMD_ADD_APPLICATION, "Add Application..."),
        GlassMenuItem::submenu(
            "Add File or Folder",
            vec![
                GlassMenuItem::action(MENU_CMD_ADD_FILES, "Files..."),
                GlassMenuItem::action(MENU_CMD_ADD_FOLDERS, "Folder..."),
            ],
        ),
        GlassMenuItem::action(MENU_CMD_APPEARANCE, "Appearance..."),
        GlassMenuItem::submenu("Size", size_items),
        GlassMenuItem::submenu("Move to Monitor", monitor_items),
        GlassMenuItem::action(MENU_CMD_DELETE, "Delete Folder"),
        GlassMenuItem::Separator,
        GlassMenuItem::action(MENU_CMD_SETTINGS, "Settings..."),
        GlassMenuItem::action(MENU_CMD_EXIT, "Exit GlassFolders"),
    ]
}

/// The text of the question asked before a folder is deleted.
pub fn delete_folder_message(folder_name: &str) -> String {
    format!(
        "Remove \"{folder_name}\" from GlassFolders?\n\nYour files and applications are not deleted."
    )
}

/// The question itself, with `message` from [`delete_folder_message`].
pub fn delete_folder_question(message: &str) -> GlassMessageBoxOptions<'_> {
    GlassMessageBoxOptions::new("Delete folder", message)
        .with_buttons(GlassMessageButtons::YesNo)
        .with_kind(GlassMessageKind::Warning)
        .with_labels("Delete", "Cancel")
        .with_danger_yes(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_icon_lists_the_plain_folder_first_with_a_picture_of_each_choice() {
        let folder = FolderDef {
            glyph: "Gear".to_owned(),
            ..FolderDef::default()
        };
        let menu = build_tile_menu(&folder, &[], None);
        let choices: Vec<_> = menu
            .iter()
            .filter_map(|item| match item {
                GlassMenuItem::Submenu { items, .. } => Some(items),
                _ => None,
            })
            .flatten()
            .filter_map(|item| match item {
                GlassMenuItem::Action {
                    id,
                    label,
                    checked,
                    picture: Some(_),
                    ..
                } => Some((*id, label.as_str(), *checked)),
                _ => None,
            })
            .collect();
        assert_eq!(choices.len(), FOLDER_GLYPHS.len());
        assert_eq!(choices[0], (MENU_CMD_GLYPH_BASE, "Plain folder", false));
        assert_eq!(choices[4], (MENU_CMD_GLYPH_BASE + 4, "Gear", true));
        assert_eq!(FOLDER_GLYPHS[4], "Gear");
    }
}
