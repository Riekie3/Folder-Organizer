//! Port of `Folders/FolderManager.cs`.
//!
//! Domain service for managing desktop folders and items. Modifying or deleting
//! folders/items never deletes the original apps or files.
//!
//! The C# `Changed` event becomes a list of change callbacks
//! ([`FolderManager::add_changed_listener`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::config::{AppPaths, ConfigurationManager};
use crate::icons::ItemIconFiles;
use crate::model::{FolderDef, FolderItem, FolderPalette, FolderSize, FolderStyle, new_id};

pub struct FolderManager {
    config_manager: Arc<ConfigurationManager>,
    config: crate::config::FoldersConfiguration,
    item_icons_directory: PathBuf,
    changed_listeners: Vec<Box<dyn Fn()>>,
}

impl FolderManager {
    pub fn new(config_manager: Arc<ConfigurationManager>) -> Self {
        let config = config_manager.load_folders();
        let item_icons_directory = config_manager
            .folders_path()
            .parent()
            .map(|dir| dir.join("item-icons"))
            .unwrap_or_else(|| AppPaths::resolve().item_icons_dir());
        Self {
            config_manager,
            config,
            item_icons_directory,
            changed_listeners: Vec::new(),
        }
    }

    pub fn folders(&self) -> &[FolderDef] {
        &self.config.folders
    }

    pub fn get_folder(&self, id: &str) -> Option<&FolderDef> {
        self.config.folders.iter().find(|folder| folder.id == id)
    }

    /// Where the app keeps copies of item icons. Tests point this at a
    /// temporary folder.
    pub fn item_icons_directory(&self) -> &Path {
        &self.item_icons_directory
    }

    pub fn set_item_icons_directory(&mut self, directory: impl Into<PathBuf>) {
        self.item_icons_directory = directory.into();
    }

    /// Registers a callback run after every change is saved and after
    /// [`FolderManager::reload`]. Replaces C#'s `Changed` event; subscribe
    /// before changing anything.
    pub fn add_changed_listener(&mut self, listener: impl Fn() + 'static) {
        self.changed_listeners.push(Box::new(listener));
    }

    pub fn reload(&mut self) {
        self.config = self.config_manager.load_folders();
        self.notify_changed();
    }

    /// Adds a folder with a new short id (the first 8 hex digits of a v4 UUID,
    /// like C#'s `Guid.NewGuid().ToString("N")[..8]`). Returns a copy of the
    /// stored folder, including its generated id.
    pub fn create_folder(
        &mut self,
        name: &str,
        color_a: Option<&str>,
        color_b: Option<&str>,
        glyph: &str,
        x: i32,
        y: i32,
    ) -> FolderDef {
        let folder = FolderDef {
            id: new_id()[..8].to_owned(),
            name: name.to_owned(),
            color_a: color_a.unwrap_or(FolderPalette::DEFAULT.front).to_owned(),
            color_b: color_b.unwrap_or(FolderPalette::DEFAULT.back).to_owned(),
            glyph: glyph.to_owned(),
            x,
            y,
            is_visible: true,
            ..FolderDef::default()
        };
        self.config.folders.push(folder.clone());
        self.save();
        folder
    }

    pub fn rename_folder(&mut self, id: &str, new_name: &str) -> bool {
        let Some(folder) = self.folder_mut(id) else {
            return false;
        };
        folder.name = new_name.to_owned();
        self.save();
        true
    }

    pub fn set_folder_appearance(
        &mut self,
        id: &str,
        color_a: &str,
        color_b: &str,
        glyph: &str,
    ) -> bool {
        let Some(folder) = self.folder_mut(id) else {
            return false;
        };
        folder.color_a = color_a.to_owned();
        folder.color_b = color_b.to_owned();
        folder.glyph = glyph.to_owned();
        self.save();
        true
    }

    pub fn set_folder_size(&mut self, id: &str, size: FolderSize) -> bool {
        let Some(folder) = self.folder_mut(id) else {
            return false;
        };
        folder.size = size;
        self.save();
        true
    }

    pub fn set_folder_style(&mut self, id: &str, style: FolderStyle) -> bool {
        let Some(folder) = self.folder_mut(id) else {
            return false;
        };
        folder.style = style;
        self.save();
        true
    }

    /// Sets the folder's glyph and goes back to the drawn folder. The app's
    /// copy of a custom picture is left for the caller to remove.
    pub fn set_folder_glyph(&mut self, id: &str, glyph: &str) -> bool {
        let Some(folder) = self.folder_mut(id) else {
            return false;
        };
        folder.glyph = glyph.to_owned();
        folder.custom_icon_path = None;
        self.save();
        true
    }

    /// Shows a picture instead of the drawn folder; `None` goes back to the
    /// drawn folder.
    pub fn set_custom_icon(&mut self, id: &str, path: Option<&str>) -> bool {
        let Some(folder) = self.folder_mut(id) else {
            return false;
        };
        folder.custom_icon_path = path.map(str::to_owned);
        self.save();
        true
    }

    pub fn set_folder_position(&mut self, id: &str, x: i32, y: i32) -> bool {
        let Some(folder) = self.folder_mut(id) else {
            return false;
        };
        folder.x = x;
        folder.y = y;
        self.save();
        true
    }

    pub fn set_folder_visibility(&mut self, id: &str, is_visible: bool) -> bool {
        let Some(folder) = self.folder_mut(id) else {
            return false;
        };
        folder.is_visible = is_visible;
        self.save();
        true
    }

    pub fn delete_folder(&mut self, id: &str) -> bool {
        let Some(index) = self
            .config
            .folders
            .iter()
            .position(|folder| folder.id == id)
        else {
            return false;
        };
        let folder = self.config.folders.remove(index);
        self.save();
        for item in &folder.items {
            ItemIconFiles::delete_copy(
                item.custom_icon_path.as_deref(),
                &self.item_icons_directory,
            );
        }
        true
    }

    pub fn add_item(&mut self, folder_id: &str, item: FolderItem) -> bool {
        let Some(folder) = self.folder_mut(folder_id) else {
            return false;
        };
        folder.items.push(item);
        self.save();
        true
    }

    pub fn remove_item(&mut self, folder_id: &str, item_id: &str) -> bool {
        let Some(folder) = self.folder_mut(folder_id) else {
            return false;
        };
        let Some(index) = folder.items.iter().position(|item| item.id == item_id) else {
            return false;
        };
        let item = folder.items.remove(index);
        self.save();
        ItemIconFiles::delete_copy(item.custom_icon_path.as_deref(), &self.item_icons_directory);
        true
    }

    /// Shows a picture in place of the item's Windows icon. `path` must already
    /// be the app's own copy (see `ItemIconFiles::store`); the copy it replaces
    /// is removed. `None` goes back to the Windows icon.
    pub fn set_item_icon(&mut self, folder_id: &str, item_id: &str, path: Option<&str>) -> bool {
        let Some(item) = self
            .folder_mut(folder_id)
            .and_then(|folder| folder.find_item_mut(item_id))
        else {
            return false;
        };

        let old = item.custom_icon_path.clone();
        if optional_eq_ignore_case(old.as_deref(), path) {
            return true;
        }

        item.custom_icon_path = path
            .filter(|path| !path.trim().is_empty())
            .map(str::to_owned);
        self.save();
        ItemIconFiles::delete_copy(old.as_deref(), &self.item_icons_directory);
        true
    }

    /// Changes only the name shown inside the folder. The target file or app
    /// is never renamed.
    pub fn rename_item(&mut self, folder_id: &str, item_id: &str, new_name: Option<&str>) -> bool {
        let trimmed = new_name.map(str::trim).unwrap_or("");
        let Some(item) = self
            .folder_mut(folder_id)
            .and_then(|folder| folder.find_item_mut(item_id))
        else {
            return false;
        };
        if trimmed.is_empty() {
            return false;
        }
        if item.display_name == trimmed {
            return true;
        }

        item.display_name = trimmed.to_owned();
        self.save();
        true
    }

    pub fn reorder_item(&mut self, folder_id: &str, old_index: usize, new_index: usize) -> bool {
        let Some(folder) = self.folder_mut(folder_id) else {
            return false;
        };
        if old_index >= folder.items.len() || new_index >= folder.items.len() {
            return false;
        }

        let item = folder.items.remove(old_index);
        folder.items.insert(new_index, item);
        self.save();
        true
    }

    fn folder_mut(&mut self, id: &str) -> Option<&mut FolderDef> {
        self.config
            .folders
            .iter_mut()
            .find(|folder| folder.id == id)
    }

    fn save(&self) {
        // C# lets an IOException escape Save(); gf-core has no logger yet, so
        // a failed write is swallowed here and listeners are still told.
        let _ = self.config_manager.save_folders(&self.config);
        self.notify_changed();
    }

    fn notify_changed(&self) {
        for listener in &self.changed_listeners {
            listener();
        }
    }
}

/// `string.Equals(a, b, StringComparison.OrdinalIgnoreCase)` on nullable paths.
fn optional_eq_ignore_case(a: Option<&str>, b: Option<&str>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => a.to_lowercase() == b.to_lowercase(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FolderItemType;
    use std::cell::Cell;
    use std::fs;
    use std::rc::Rc;

    fn setup() -> (tempfile::TempDir, Arc<ConfigurationManager>, FolderManager) {
        let temp = tempfile::tempdir().unwrap();
        let config = Arc::new(ConfigurationManager::new(Some(temp.path())));
        let manager = FolderManager::new(Arc::clone(&config));
        (temp, config, manager)
    }

    #[test]
    fn initial_load_seeds_default_folders() {
        let (_temp, _config, manager) = setup();
        let folders = manager.folders();
        assert_eq!(folders.len(), 4);
        for (id, name) in [
            ("work", "Work"),
            ("games", "Games"),
            ("media", "Media"),
            ("utilities", "Utilities"),
        ] {
            assert!(
                folders
                    .iter()
                    .any(|folder| folder.id == id && folder.name == name),
                "missing {id}"
            );
        }
    }

    #[test]
    fn work_folder_contains_default_items() {
        let (_temp, _config, manager) = setup();
        let work = manager.get_folder("work").unwrap();
        assert!(!work.items.is_empty());
        assert!(
            work.items
                .iter()
                .any(|item| item.display_name == "File Explorer")
        );
    }

    #[test]
    fn create_folder_persists_and_can_be_retrieved() {
        let (_temp, config, mut manager) = setup();
        let folder = manager.create_folder(
            "Development",
            Some("#4ADE80"),
            Some("#16A34A"),
            "Code",
            250,
            350,
        );
        assert_eq!(folder.name, "Development");
        assert_eq!(folder.id.len(), 8);
        assert!(folder.is_visible);

        let fresh_manager = FolderManager::new(config);
        let loaded = fresh_manager.get_folder(&folder.id).unwrap();
        assert_eq!(loaded.name, "Development");
        assert_eq!(loaded.x, 250);
        assert_eq!(loaded.y, 350);
    }

    #[test]
    fn new_folder_uses_the_default_palette_and_glyph() {
        let (_temp, _config, mut manager) = setup();
        let folder = manager.create_folder("New", None, None, "Folder", 100, 100);
        assert_eq!(folder.color_a, FolderPalette::DEFAULT.front);
        assert_eq!(folder.color_b, FolderPalette::DEFAULT.back);
        assert_eq!(folder.glyph, "Folder");
        assert_eq!(folder.style, FolderStyle::Solid);
        assert_eq!(folder.size, FolderSize::Medium);
        assert_eq!(folder.items.len(), 0);
        assert_eq!((folder.x, folder.y), (100, 100));
        // Ids are 8 lowercase hex digits and unique.
        assert!(
            folder
                .id
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        let second = manager.create_folder("Other", None, None, "Folder", 100, 100);
        assert_ne!(folder.id, second.id);
    }

    #[test]
    fn rename_folder_updates_name() {
        let (_temp, config, mut manager) = setup();
        let folder = manager.create_folder("OldName", None, None, "Folder", 100, 100);
        let renamed = manager.rename_folder(&folder.id, "NewName");
        assert!(renamed);
        assert_eq!(manager.get_folder(&folder.id).unwrap().name, "NewName");

        let fresh_manager = FolderManager::new(config);
        assert_eq!(
            fresh_manager.get_folder(&folder.id).unwrap().name,
            "NewName"
        );
    }

    #[test]
    fn delete_folder_removes_from_list_without_affecting_others() {
        let (_temp, _config, mut manager) = setup();
        let folder = manager.create_folder("ToDelete", None, None, "Folder", 100, 100);
        assert!(manager.get_folder(&folder.id).is_some());

        let deleted = manager.delete_folder(&folder.id);
        assert!(deleted);
        assert!(manager.get_folder(&folder.id).is_none());
        assert!(manager.get_folder("work").is_some());
        assert!(!manager.delete_folder(&folder.id));
    }

    #[test]
    fn add_and_remove_item_manages_folder_contents() {
        let (_temp, _config, mut manager) = setup();
        let item = FolderItem {
            display_name: "Test App".to_owned(),
            target_path: r"C:\Windows\test.exe".to_owned(),
            item_type: FolderItemType::Executable,
            ..FolderItem::default()
        };
        let item_id = item.id.clone();

        assert!(manager.add_item("work", item));

        let work = manager.get_folder("work").unwrap();
        assert!(work.items.iter().any(|item| item.id == item_id));

        assert!(manager.remove_item("work", &item_id));
        let work = manager.get_folder("work").unwrap();
        assert!(!work.items.iter().any(|item| item.id == item_id));
        assert!(!manager.add_item("missing", FolderItem::default()));
        assert!(!manager.remove_item("work", &item_id));
    }

    #[test]
    fn changed_callbacks_fire_on_add_rename_and_remove() {
        let (_temp, _config, mut manager) = setup();
        let changed_count = Rc::new(Cell::new(0));
        let counter = Rc::clone(&changed_count);
        manager.add_changed_listener(move || counter.set(counter.get() + 1));
        let second_count = Rc::new(Cell::new(0));
        let second_counter = Rc::clone(&second_count);
        manager.add_changed_listener(move || second_counter.set(second_counter.get() + 1));

        let item = FolderItem {
            display_name: "New App".to_owned(),
            target_path: r"C:\test.exe".to_owned(),
            ..FolderItem::default()
        };
        let item_id = item.id.clone();
        assert!(manager.add_item("work", item));
        assert_eq!((changed_count.get(), second_count.get()), (1, 1));

        assert!(manager.rename_folder("work", "Office"));
        assert_eq!((changed_count.get(), second_count.get()), (2, 2));

        assert!(manager.remove_item("work", &item_id));
        assert_eq!((changed_count.get(), second_count.get()), (3, 3));

        // A call that changes nothing does not notify.
        assert!(!manager.rename_folder("missing", "Nope"));
        assert_eq!((changed_count.get(), second_count.get()), (3, 3));
    }

    #[test]
    fn reorder_item_swaps_positions() {
        let (_temp, _config, mut manager) = setup();
        let items: Vec<(String, String)> = manager
            .get_folder("work")
            .unwrap()
            .items
            .iter()
            .map(|item| (item.id.clone(), item.display_name.clone()))
            .collect();
        assert!(items.len() >= 2);
        let (first_id, first_name) = items[0].clone();
        let (second_id, second_name) = items[1].clone();

        let reordered = manager.reorder_item("work", 0, 1);
        assert!(reordered);
        let work = manager.get_folder("work").unwrap();
        assert_eq!(work.items[0].id, second_id);
        assert_eq!(work.items[0].display_name, second_name);
        assert_eq!(work.items[1].id, first_id);
        assert_eq!(work.items[1].display_name, first_name);
    }

    #[test]
    fn reorder_item_rejects_out_of_range_indices() {
        let (_temp, _config, mut manager) = setup();
        let count = manager.get_folder("work").unwrap().items.len();
        assert!(!manager.reorder_item("work", 0, count));
        assert!(!manager.reorder_item("work", count, 0));
        assert!(!manager.reorder_item("missing", 0, 1));
        assert!(!manager.reorder_item("games", 0, 0)); // no items at all
    }

    #[test]
    fn rename_item_changes_only_the_display_name_and_persists() {
        let (_temp, config, mut manager) = setup();
        let (item_id, original_target) = {
            let item = &manager.get_folder("work").unwrap().items[0];
            (item.id.clone(), item.target_path.clone())
        };

        let renamed = manager.rename_item("work", &item_id, Some("  Renamed App  "));
        assert!(renamed);
        let item = manager
            .get_folder("work")
            .unwrap()
            .find_item(&item_id)
            .unwrap();
        assert_eq!(item.display_name, "Renamed App");
        assert_eq!(item.target_path, original_target);

        let fresh_manager = FolderManager::new(config);
        let reloaded = fresh_manager
            .get_folder("work")
            .unwrap()
            .find_item(&item_id)
            .unwrap();
        assert_eq!(reloaded.display_name, "Renamed App");
        assert_eq!(reloaded.target_path, original_target);
    }

    #[test]
    fn rename_item_rejects_blank_names_and_unknown_items() {
        let (_temp, _config, mut manager) = setup();
        let item_id = manager.get_folder("work").unwrap().items[0].id.clone();

        assert!(!manager.rename_item("work", &item_id, Some("   ")));
        assert!(!manager.rename_item("work", &item_id, None));
        assert!(!manager.rename_item("work", "missing", Some("Name")));
        assert!(!manager.rename_item("missing", &item_id, Some("Name")));
        assert!(!manager.rename_item("work", "missing", None));
        let item = manager
            .get_folder("work")
            .unwrap()
            .find_item(&item_id)
            .unwrap();
        assert_eq!(item.display_name, "File Explorer");

        // Same name (after trim) is a no-op that still reports success.
        assert!(manager.rename_item("work", &item_id, Some(" File Explorer ")));
    }

    #[test]
    fn set_folder_position_updates_coordinates() {
        let (_temp, config, mut manager) = setup();
        assert!(manager.set_folder_position("games", 450, 600));
        let games = manager.get_folder("games").unwrap();
        assert_eq!((games.x, games.y), (450, 600));

        let fresh_manager = FolderManager::new(config);
        let loaded = fresh_manager.get_folder("games").unwrap();
        assert_eq!((loaded.x, loaded.y), (450, 600));
        assert!(!manager.set_folder_position("missing", 1, 2));
    }

    #[test]
    fn set_folder_appearance_updates_colors_and_glyph() {
        let (_temp, _config, mut manager) = setup();
        assert!(manager.set_folder_appearance("media", "#123456", "#654321", "Play"));
        let media = manager.get_folder("media").unwrap();
        assert_eq!(media.color_a, "#123456");
        assert_eq!(media.color_b, "#654321");
        assert_eq!(media.glyph, "Play");
        assert!(!manager.set_folder_appearance("missing", "#000000", "#000000", "Gear"));
    }

    #[test]
    fn size_style_and_visibility_persist() {
        let (_temp, config, mut manager) = setup();
        assert!(manager.set_folder_size("work", FolderSize::Large));
        assert!(manager.set_folder_style("work", FolderStyle::Glass));
        assert!(manager.set_folder_visibility("utilities", false));
        assert!(!manager.set_folder_size("missing", FolderSize::Small));
        assert!(!manager.set_folder_style("missing", FolderStyle::Glass));
        assert!(!manager.set_folder_visibility("missing", false));

        let fresh_manager = FolderManager::new(config);
        let work = fresh_manager.get_folder("work").unwrap();
        assert_eq!(work.size, FolderSize::Large);
        assert_eq!(work.style, FolderStyle::Glass);
        assert!(!fresh_manager.get_folder("utilities").unwrap().is_visible);
    }

    #[test]
    fn glyph_selection_clears_a_custom_picture_and_custom_icon_round_trips() {
        let (_temp, config, mut manager) = setup();
        assert!(manager.set_custom_icon("media", Some(r"C:\icons\media.png")));
        assert_eq!(
            manager
                .get_folder("media")
                .unwrap()
                .custom_icon_path
                .as_deref(),
            Some(r"C:\icons\media.png")
        );

        assert!(manager.set_folder_glyph("media", "Play"));
        let media = manager.get_folder("media").unwrap();
        assert_eq!(media.glyph, "Play");
        assert_eq!(media.custom_icon_path, None);

        assert!(manager.set_custom_icon("media", Some(r"C:\icons\media.png")));
        assert!(manager.set_custom_icon("media", None));
        assert_eq!(manager.get_folder("media").unwrap().custom_icon_path, None);
        assert!(!manager.set_folder_glyph("missing", "Gear"));
        assert!(!manager.set_custom_icon("missing", None));

        let fresh_manager = FolderManager::new(config);
        assert_eq!(
            fresh_manager.get_folder("media").unwrap().custom_icon_path,
            None
        );
    }

    #[test]
    fn reload_rereads_folders_from_disk_and_notifies() {
        let (_temp, config, mut manager) = setup();
        let changed_count = Rc::new(Cell::new(0));
        let counter = Rc::clone(&changed_count);
        manager.add_changed_listener(move || counter.set(counter.get() + 1));

        let mut stored = config.load_folders();
        stored.folders[0].name = "Studio".to_owned();
        config.save_folders(&stored).unwrap();
        assert_eq!(manager.get_folder("work").unwrap().name, "Work");

        manager.reload();
        assert_eq!(manager.get_folder("work").unwrap().name, "Studio");
        assert_eq!(changed_count.get(), 1);
    }

    fn icon_copy(dir: &Path, name: &str) -> String {
        fs::create_dir_all(dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, [1, 2, 3]).unwrap();
        path.to_str().unwrap().to_owned()
    }

    #[test]
    fn set_item_icon_switches_copies_and_reset_removes_only_the_copy() {
        let (temp, config, mut manager) = setup();
        let icons = temp.path().join("item-icons");
        manager.set_item_icons_directory(&icons);
        assert_eq!(manager.item_icons_directory(), icons.as_path());

        let folder = manager.create_folder("Tools", None, None, "Folder", 100, 100);
        let item = FolderItem {
            display_name: "Editor".to_owned(),
            target_path: r"C:\Tools\edit.exe".to_owned(),
            ..FolderItem::default()
        };
        let item_id = item.id.clone();
        assert!(manager.add_item(&folder.id, item));

        let first = icon_copy(&icons, "a.png");
        assert!(manager.set_item_icon(&folder.id, &item_id, Some(&first)));
        let item = manager
            .get_folder(&folder.id)
            .unwrap()
            .find_item(&item_id)
            .unwrap();
        assert_eq!(item.custom_icon_path.as_deref(), Some(first.as_str()));

        // Setting the same icon again (same path, any case) deletes nothing.
        assert!(manager.set_item_icon(&folder.id, &item_id, Some(&first.to_uppercase())));
        assert!(Path::new(&first).is_file());

        let outside = temp.path().join("original.png");
        fs::write(&outside, [9, 9]).unwrap();
        let second = icon_copy(&icons, "b.png");
        assert!(manager.set_item_icon(&folder.id, &item_id, Some(&second)));
        assert!(!Path::new(&first).exists());
        assert!(Path::new(&second).is_file());
        assert!(outside.is_file());

        let fresh_manager = FolderManager::new(config);
        let reloaded = fresh_manager
            .get_folder(&folder.id)
            .unwrap()
            .find_item(&item_id)
            .unwrap();
        assert_eq!(reloaded.custom_icon_path.as_deref(), Some(second.as_str()));

        // Reset to the Windows icon removes the copy; blank paths act as None.
        assert!(manager.set_item_icon(&folder.id, &item_id, None));
        assert!(!Path::new(&second).exists());
        let item = manager
            .get_folder(&folder.id)
            .unwrap()
            .find_item(&item_id)
            .unwrap();
        assert_eq!(item.custom_icon_path, None);

        let third = icon_copy(&icons, "c.png");
        assert!(manager.set_item_icon(&folder.id, &item_id, Some(&third)));
        assert!(manager.set_item_icon(&folder.id, &item_id, Some("   ")));
        assert!(!Path::new(&third).exists());

        let fourth = icon_copy(&icons, "d.png");
        assert!(manager.set_item_icon(&folder.id, &item_id, Some(&fourth)));
        assert!(!manager.set_item_icon("missing", &item_id, Some(&fourth)));
        assert!(!manager.set_item_icon(&folder.id, "missing", Some(&fourth)));
        assert!(Path::new(&fourth).is_file());
    }

    #[test]
    fn removing_an_item_removes_its_copy_but_never_a_file_outside_the_icons_folder() {
        let (temp, _config, mut manager) = setup();
        let icons = temp.path().join("item-icons");
        manager.set_item_icons_directory(&icons);
        let folder = manager.create_folder("Tools", None, None, "Folder", 100, 100);

        let original = temp.path().join("original.png");
        fs::write(&original, [5, 5]).unwrap();
        let copy = icon_copy(&icons, "item-1.png");
        let item = FolderItem {
            display_name: "Tool".to_owned(),
            target_path: r"C:\Tools\tool.exe".to_owned(),
            custom_icon_path: Some(copy.clone()),
            ..FolderItem::default()
        };
        let item_id = item.id.clone();
        manager.add_item(&folder.id, item);

        assert!(manager.remove_item(&folder.id, &item_id));
        assert!(!Path::new(&copy).exists());
        assert!(original.is_file());

        // A path that is not inside the icons folder is left alone on delete.
        let stray = temp.path().join("stray.png");
        fs::write(&stray, [7]).unwrap();
        let item = FolderItem {
            custom_icon_path: Some(stray.to_str().unwrap().to_owned()),
            ..FolderItem::default()
        };
        manager.add_item(&folder.id, item);
        let folder_copy = manager.get_folder(&folder.id).unwrap().clone();
        assert!(manager.delete_folder(&folder.id));
        assert!(manager.get_folder(&folder_copy.id).is_none());
        assert!(stray.is_file());
    }

    #[test]
    fn deleting_a_folder_removes_the_copies_of_all_its_items() {
        let (temp, _config, mut manager) = setup();
        let icons = temp.path().join("item-icons");
        manager.set_item_icons_directory(&icons);
        let folder = manager.create_folder("Tools", None, None, "Folder", 100, 100);
        let first = icon_copy(&icons, "one.png");
        let second = icon_copy(&icons, "two.png");
        let item1 = FolderItem {
            display_name: "One".to_owned(),
            target_path: r"C:\Tools\one.exe".to_owned(),
            custom_icon_path: Some(first.clone()),
            ..FolderItem::default()
        };
        let item2 = FolderItem {
            display_name: "Two".to_owned(),
            target_path: r"C:\Tools\two.exe".to_owned(),
            custom_icon_path: Some(second.clone()),
            ..FolderItem::default()
        };
        manager.add_item(&folder.id, item1);
        manager.add_item(&folder.id, item2);

        assert!(manager.delete_folder(&folder.id));
        assert!(!Path::new(&first).exists());
        assert!(!Path::new(&second).exists());
    }
}
