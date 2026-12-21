//! Tray context menu structure matching `src/GlassFolders.App/Services/TrayService.cs`.

use gf_ui::menu::GlassMenuItem;

pub const TRAY_CMD_NEW_FOLDER: u32 = 2001;
pub const TRAY_CMD_TOGGLE_HIDE: u32 = 2002;
pub const TRAY_CMD_TOGGLE_PAUSE: u32 = 2003;
pub const TRAY_CMD_SETTINGS: u32 = 2004;
pub const TRAY_CMD_RECOVER_NOW: u32 = 2005;
pub const TRAY_CMD_ABOUT: u32 = 2006;
pub const TRAY_CMD_EXIT: u32 = 2007;

/// Builds the exact glass context menu shown on right-clicking the system tray icon
/// (`TrayService.cs` lines 153–209).
pub fn build_tray_menu(folders_hidden: bool, is_paused: bool) -> Vec<GlassMenuItem> {
    vec![
        GlassMenuItem::action(TRAY_CMD_NEW_FOLDER, "New Folder..."),
        GlassMenuItem::checkable(
            TRAY_CMD_TOGGLE_HIDE,
            if folders_hidden {
                "Show Desktop Folders"
            } else {
                "Hide Desktop Folders"
            },
            folders_hidden,
        ),
        GlassMenuItem::checkable(
            TRAY_CMD_TOGGLE_PAUSE,
            if is_paused {
                "Resume GlassFolders"
            } else {
                "Pause GlassFolders"
            },
            is_paused,
        ),
        GlassMenuItem::Separator,
        GlassMenuItem::action(TRAY_CMD_SETTINGS, "Settings..."),
        GlassMenuItem::submenu(
            "Explorer Recovery",
            vec![GlassMenuItem::action(
                TRAY_CMD_RECOVER_NOW,
                "Recover Now (Reattach)",
            )],
        ),
        GlassMenuItem::Separator,
        GlassMenuItem::action(TRAY_CMD_ABOUT, "About GlassFolders"),
        GlassMenuItem::action(TRAY_CMD_EXIT, "Exit GlassFolders"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tray_menu_matches_csharp_labels_checks_and_recovery_submenu() {
        let normal = build_tray_menu(false, false);
        assert_eq!(normal.len(), 9);
        assert_eq!(
            normal[0],
            GlassMenuItem::action(TRAY_CMD_NEW_FOLDER, "New Folder...")
        );
        assert_eq!(
            normal[1],
            GlassMenuItem::checkable(TRAY_CMD_TOGGLE_HIDE, "Hide Desktop Folders", false)
        );
        assert_eq!(
            normal[2],
            GlassMenuItem::checkable(TRAY_CMD_TOGGLE_PAUSE, "Pause GlassFolders", false)
        );
        assert_eq!(normal[3], GlassMenuItem::Separator);
        assert_eq!(
            normal[4],
            GlassMenuItem::action(TRAY_CMD_SETTINGS, "Settings...")
        );
        assert_eq!(
            normal[5],
            GlassMenuItem::submenu(
                "Explorer Recovery",
                vec![GlassMenuItem::action(
                    TRAY_CMD_RECOVER_NOW,
                    "Recover Now (Reattach)"
                )]
            )
        );
        assert_eq!(normal[6], GlassMenuItem::Separator);
        assert_eq!(
            normal[7],
            GlassMenuItem::action(TRAY_CMD_ABOUT, "About GlassFolders")
        );
        assert_eq!(
            normal[8],
            GlassMenuItem::action(TRAY_CMD_EXIT, "Exit GlassFolders")
        );

        let hidden_paused = build_tray_menu(true, true);
        assert_eq!(
            hidden_paused[1],
            GlassMenuItem::checkable(TRAY_CMD_TOGGLE_HIDE, "Show Desktop Folders", true)
        );
        assert_eq!(
            hidden_paused[2],
            GlassMenuItem::checkable(TRAY_CMD_TOGGLE_PAUSE, "Resume GlassFolders", true)
        );
    }
}
