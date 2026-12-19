//! Port of `Models/FolderPalette.cs`.

/// A folder colour: the front face and the darker back with its tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderColor {
    pub name: &'static str,
    pub front: &'static str,
    pub back: &'static str,
}

/// Folder colours. The first four are measured from the reference's Work, Games,
/// Media and Utilities folders.
pub struct FolderPalette;

impl FolderPalette {
    pub const BLUE: FolderColor = FolderColor {
        name: "Blue",
        front: "#64D5FD",
        back: "#1F9DFB",
    };
    pub const PURPLE: FolderColor = FolderColor {
        name: "Purple",
        front: "#A364FC",
        back: "#771EF0",
    };
    pub const CORAL: FolderColor = FolderColor {
        name: "Coral",
        front: "#FC8590",
        back: "#F13B45",
    };
    pub const GREEN: FolderColor = FolderColor {
        name: "Green",
        front: "#90DB4D",
        back: "#54B92C",
    };
    pub const AMBER: FolderColor = FolderColor {
        name: "Amber",
        front: "#FFC94D",
        back: "#F59E0B",
    };
    pub const TEAL: FolderColor = FolderColor {
        name: "Teal",
        front: "#5EE0D6",
        back: "#0FA3A3",
    };
    pub const PINK: FolderColor = FolderColor {
        name: "Pink",
        front: "#FF8AC8",
        back: "#E83E8C",
    };
    pub const VIOLET: FolderColor = FolderColor {
        name: "Violet",
        front: "#7FB2FF",
        back: "#5B5CF2",
    };

    pub const DEFAULT: FolderColor = Self::BLUE;

    pub const ALL: [FolderColor; 8] = [
        Self::BLUE,
        Self::PURPLE,
        Self::CORAL,
        Self::GREEN,
        Self::AMBER,
        Self::TEAL,
        Self::PINK,
        Self::VIOLET,
    ];

    /// Colours given to new folders in turn, so a fresh column reads like the reference.
    pub fn for_new_folder(existing_folders: i32) -> FolderColor {
        let index = existing_folders.max(0) as usize % 4;
        Self::ALL[index]
    }
}
