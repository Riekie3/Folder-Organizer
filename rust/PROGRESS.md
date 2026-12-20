# Rust rebuild progress

Branch: rust-rebuild · Plan: docs/PLAN-RUST-REBUILD.md

## Status
| Step | Status | Commit | Tests (total) | Notes |
|------|--------|--------|---------------|-------|
| R0.1 | done | 4c6f052 | 0 | Four-crate workspace under `rust/`, release profile from §4.3, `rust/.gitignore`, `rust/README.md`. Crate dependencies are added as phases first use them (Cargo 1.100 warns on unused manifest dependencies). |
| R0.2 | done | 784f2bd | 0 | `rust/rust-toolchain.toml` pins `stable-x86_64-pc-windows-msvc` (rustc 1.100.1 on this PC) with `rustfmt` and `clippy`. |
| R0.3 | done | f149c79 | 0 | `.github/workflows/rust.yml`: fmt, clippy, test, release build, upload `GlassFolders.exe`; `contents: read`, no release/tag steps. Run 50517205349 passed; artifact `GlassFolders-rust-windows-x64`. |
| R0.4 | done | 46927cf | 0 | This progress log. |
| R0.5 | done | 34c2671 | 1 | `gf-core::identity` with the names from §5.4 behind the `final-identity` feature (off by default). Default test checks the RustDev names; `--features final-identity` checks the C# names. Dev data folders sit inside the app folders as subfolders (see Deviations). |
| R1.1 | done | eba4524 | 21 | `gf-core::model`: all seven `Models/*.cs` files. Enums are numbers and keep unknown integers as `Unknown(n)` like C# accepts; structs default like C# and keep unknown properties in `extra`. Fixtures `folders_v2`, `settings_v2`, `folders_v1`, `settings_v1` + 7 fixture tests (round trips, defaults, unknown fields, numeric enums). `PopupMetrics::CELL_HEIGHT` and `FrostSettings::DEFAULT_BLUR_RADIUS` live in their planned modules early because `GlassAppearanceTests` refers to them; those modules are filled in R1.5 / R1.6. |
| R1.2 | done | 9cdf66a | 58 | `gf-core::storage` (`FileReplacer` trait + `StdFileReplacer`, atomic temp/flush/swap keeping `.bak`, fallback read with BOM detection) and `gf-core::config` (`AppPaths`, `ConfigurationManager`, `FoldersConfiguration`): v1→v2 folder/settings migrations, default four folders, corrupt-file fallback. `--data-dir` maps to `AppPaths::with_data_dir` (base `<dir>`, local `<dir>\local`); the CLI flag is wired in R2.1. `gf-win` gets the `ReplaceFileW` `FileReplacer` when the `windows` crate enters in R2.1; the app constructs `ConfigurationManager::with_replacer` then. |
| R1.3 | done | 6f94748 | 82 | `gf-core::folders::FolderManager`: constructor over `Arc<ConfigurationManager>`, folder create/rename/appearance/size/style/glyph/custom icon/position/visibility/delete, item add/remove/reorder/icon/rename, `reload`, item-icons directory, and `add_changed_listener` callback list in place of the C# `Changed` event. `gf-core::icons::ItemIconFiles::delete_copy` (with `GetFullPath`-style lexical normalization and case-insensitive directory prefix check) lands here because `FolderManager` calls it; the rest of `icons` comes in R1.7. C# lets `SaveFolders` IO errors escape; for now Rust ignores a failed write and still notifies listeners (logging comes with the app). |
| R1.4 | done | b112403 | 137 | `gf-core::layout`: `RectInt`; `DesktopGrid`; `FolderTileMetrics` (the C# static `DesktopIconSize` lives in an `AtomicU64`, default 48, getter/setter `desktop_icon_size`/`set_desktop_icon_size`; `.NET` ties-to-even rounding via `round_ties_even` and a tenths helper); `PositionMath`; `MonitorDescriptor`, `FolderPlacement`, `MonitorDisplacementManager` (case-insensitive folder-id map; `register_folder` returns a snapshot, tests re-fetch through `get_placement`; 8-argument methods keep C# signatures with `#[allow(clippy::too_many_arguments)]`; an empty monitor list leaves placements untouched where C# throws); `TileLayout`, `TilePlacement` (unknown JSON properties kept in `extra`), `TileLayoutStore` (`poc-layout-*.json`, camelCase, schema >= 1 validation, `.bak` fallback, explicit `FileReplacer`). The layout v1→v2 centre-preserving position move is `PocController.MigrateLayoutToV2` (needs DPI scale, grid metrics and folder sizes) and is ported with the controller in Phase 2. |
| R1.5 | done | b582bd7 | 184 | `gf-core::popup`: `PopupGrid` (`DEFAULT`, `page_size`, `expanded`, `from_settings` clamping to 3–6 columns and 2–5 rows), `PopupMetrics` (constants, `card_width`, `card_height`, `fit_scale`), `PopupPaging` (`total_pages`, `clamp_page`, `page_of_item`, `drop_index`, `visible_rows`), `PopupPlacement::place` (ties-to-even rounding), `PopupMove` + `PopupNavigation::move_focus` (C# `Move` is a Rust keyword; same parameters and edge rules), `PopupDragPaging::target` (C#'s optional `edgeZone = 56` is an explicit parameter; callers pass `EDGE_ZONE`), `Turn { page, zone }` and `reflow_slots`. `FrostSettings::DEFAULT_BLUR_RADIUS` stays in the `glass` placeholder until R1.6. |
| R1.6 | done | e9a2d74 | 240 | `gf-core::glass`: `FrostFilter`/`FrostSettings`/`FrostedImage` (downsample with every-second-pixel sampling from a factor of 6, running-sum box blur, saturation), `TintColor`/`BackdropLight`/`GlassTint` (scrim selection for white text, light-panel white scrim, deep-blue stops above strength 1), `BackdropAnalyzer` (linear-light histogram percentiles, clamped regions), `LabelContrast`, `WallpaperFit`/`ImageRegion`/`WallpaperMapping`. `FrostSettings::DEFAULT_BLUR_RADIUS` moves from the R1.1 placeholder into `frost_filter`. `FrostFilter::apply` panics on invalid width/height/stride or a short buffer where C# throws (see Deviations). |
| R1.7 | done | 79eb5b2 | 278 | `gf-core::icons`: `IconAnalysis` (straight/premultiplied alpha, solid content ignoring faint frames, median edge width on every fourth row, padded and low-resolution flags), `IconCacheFiles` (`key` with C# `ToString()` enum names and empty strings for null fields, `path_for` as `v2-<key>[-low].png`, `adopt_version_130_icon`), `ItemIconFiles::store` with `MAX_BYTES`/recommendation constants and `ItemIconStoreError` (`InvalidData` mirrors C# `InvalidDataException`, `Io` the copy errors). sha2 enters as specified in §4.2 (`sha2 = "0.10"`). The §5.3 key test pins the exact C# value `4600D49FA70EF154` for the no-picture item. `ItemIconFolderManagerTests` pass against the R1.3 `FolderManager`; `ItemIconBackupTests` wait for `backup` in R1.8. |
| R1.8 | done | 21d4211 | 322 | `gf-core::backup`: `BackupService` (export of `folders.json`, `settings.json`, optional icon-cache `icons/*.png`, `folder-icons/<key><ext>`, `item-icons/<key><ext>` and `manifest.json`; `key` is the first 16 lowercase hex chars of the SHA-256 of the folder/item id; schema 1 unless item icons are present, then 2; `pre-<reason>-<yyyyMMdd-HHmmss>.zip` auto-backups pruned to the 10 newest by creation time; Replace and Merge import with the C# collision, picture and icon rules), `ImportPlanner` (`ImportPlan`, `ImportMode`, `FolderPicture`), `BackupManifest`, `ZipSafety` (allowed root entries, blocked executable/script extensions, size/ratio/entry-count limits, streaming SHA-256 and limited reads), `PathRelinker::try_relink` and `CaseInsensitiveMap`. `zip = { version = "9.10", default-features = false, features = ["deflate"] }` per §4.2 (`Cargo.lock` updated). Ports `BackupRestoreTests` 12 of 12 and `ItemIconBackupTests` 10 of 10; hand-built schema 1 and 2 fixture zips and a Rust-made zip check the archive entry names and manifest keys. Cross-app restore with C# v1.4.0 is a `needs-owner-check` for Gate B (see below). |
| R1.9 | done | 4d7ba91 | 340 | `gf-core::launch`: `LaunchRequest` (`file_name`, `arguments`, `working_directory`), `Launcher` trait (`launch(&mut self, &LaunchRequest) -> bool`), `FakeLauncher` (records requests; `new`/`failing`/`with_result`), `launch_request` (C# rule order: existing shortcut → Store app/AUMID via `explorer.exe shell:AppsFolder\<aumid>` → URL or `http(s)://` target → target with arguments and existing working directory), `launch_item`, `resolve_location_candidate` with `find_in_path_or_system` (Windows dir, System32, PATH with `.exe` suffix), `open_location_request` (open the folder itself, or `explorer.exe /select,"<path>"` for a file) and `open_item_location`. No test starts a process; the Win32 `ShellExecuteExW` side lands in `gf-win::shell::launch` in R2.9. Ports `ShellLauncherTests` 5 of 5. |
| R1.10 | done | 29ce209 | 353 | `gf-core::updates`: `ReleaseInfo` (`version`, `page`, `installer`, `checksums`, `installer_size`), `Version` (`.NET System.Version` subset: 2–4 components, `build`/`revision` `-1` when absent, `Display` and `ToString(3)`), `ReleaseInfo::parse` (draft/prerelease/tag/installer+SHA256SUMS asset rules, size 1..=200 MB, links restricted to `https://github.com/Riekie3/Folder-Organizer/releases/`), `parse_tag`, `is_newer_than`, `matches` (first line naming the installer decides; SHA-256 read from the current stream position). Ports `ReleaseInfoTests` 5 of 5 (9 xUnit cases). |
| R1.11 | done | (this commit) | 378 | `gf-core::log`: `DiagnosticLogLevel` (numeric order, tags `DBG`/`INF`/`WRN`/`ERR`, `level_for` via `LogLevelSetting::normalize`, `CurrentLogLevel` default Info), `TimestampClock` and `DiagnosticService` (appends `[yyyy-MM-dd HH:mm:ss.fff] [TAG] message\r\n` plus optional error text as UTF-8 without BOM, rolls `glassfolders.log` at 1 MB to `glassfolders.1..4.log` keeping at most 5 files, IO errors ignored). `gf-core::recovery`: `RecoveryState`, `RecoveryHost` (clock, log, state change), `RecoveryWait { delay_ms, token }`, `RecoveryMachine` with `set_paused`, `notify_shell_lost`/`notify_shell_ready`/`notify_system_resume`/`recover_now`/`verify_or_recover`, `record_event`, `on_wait_elapsed(token, reattach, verify)` and `dispose`; backoff 100 ms (immediate) or 250 ms doubling to 8 s, 2 minute timeout. Phase 1 complete; `MemoryTrimmingTests` not ported (see table). |
| R2.1 | todo |  | 0 |  |
| R2.2 | todo |  | 0 |  |
| R2.3 | todo |  | 0 |  |
| R2.4 | todo |  | 0 |  |
| R2.5 | todo |  | 0 |  |
| R2.6 | todo |  | 0 |  |
| R2.7 | todo |  | 0 |  |
| R2.8 | todo |  | 0 |  |
| R2.9 | todo |  | 0 |  |
| R2.10 | todo |  | 0 |  |
| Gate A | todo |  | 0 |  |
| R3.1 | todo |  | 0 |  |
| R3.2 | todo |  | 0 |  |
| R3.3 | todo |  | 0 |  |
| R3.4 | todo |  | 0 |  |
| R3.5 | todo |  | 0 |  |
| R3.6 | todo |  | 0 |  |
| R3.7 | todo |  | 0 |  |
| R3.8 | todo |  | 0 |  |
| R4.1 | todo |  | 0 |  |
| R4.2 | todo |  | 0 |  |
| R4.3 | todo |  | 0 |  |
| R4.4 | todo |  | 0 |  |
| R4.5 | todo |  | 0 |  |
| R4.6 | todo |  | 0 |  |
| R4.7 | todo |  | 0 |  |
| R4.8 | todo |  | 0 |  |
| R5.1 | todo |  | 0 |  |
| R5.2 | todo |  | 0 |  |
| R5.3 | todo |  | 0 |  |
| R5.4 | todo |  | 0 |  |
| R5.5 | todo |  | 0 |  |
| R5.6 | todo |  | 0 |  |
| R5.7 | todo |  | 0 |  |
| R6.1 | todo |  | 0 |  |
| R6.2 | todo |  | 0 |  |
| R6.3 | todo |  | 0 |  |
| R6.4 | todo |  | 0 |  |
| R7.1 | todo |  | 0 |  |
| R7.2 | todo |  | 0 |  |
| R7.3 | todo |  | 0 |  |
| R7.4 | todo |  | 0 |  |
| R8.1 | todo |  | 0 |  |
| R8.2 | todo |  | 0 |  |
| R8.3 | todo |  | 0 |  |
| R8.4 | todo |  | 0 |  |
| R8.5 | todo |  | 0 |  |
| R9.1 | todo |  | 0 |  |
| R9.2 | todo |  | 0 |  |
| R9.3 | todo |  | 0 |  |
| R10.1 | todo |  | 0 |  |
| R10.2 | todo |  | 0 |  |
| R10.3 | todo |  | 0 |  |
| R10.4 | todo |  | 0 |  |
| R10.5 | todo |  | 0 |  |
| Gate B | todo |  | 0 |  |

Status values: todo · in-progress · done · needs-owner-check · blocked · waiting-for-owner

## Phase 1 test port
Each C# test class, how many of its tests are ported, and where they live. Theories become one Rust test that loops over the same inline cases, so the number of Rust `#[test]` functions is smaller than the xUnit case count.

| C# test class | Ported | Rust location | Notes |
|---------------|--------|---------------|-------|
| `GlassAppearanceTests` | 7 of 7 tests (16 xUnit cases) | `gf-core::model::glass_appearance::tests` | Five facts and two theories (5 + 3 cases). |
| `LogLevelSettingTests` | 3 of 3 tests (11 xUnit cases) | `gf-core::model::glass_appearance::tests` | Same C# file as `GlassAppearanceTests`; two theories (7 + 3 cases) and one fact. |
| `AnimationSettingsTests` | 3 of 3 tests | `gf-core::model::animation_settings::tests` | |
| `ConfigurationManagerTests` | 16 of 16 tests | `gf-core::config::configuration_manager::tests` | |
| `AppPathsTests` | 3 of 3 tests | `gf-core::config::app_paths::tests` | |
| `StorageTests` | 10 of 10 tests | `gf-core::storage::tests` (5) and `gf-core::layout::tile_layout::tests` (5) | The five `AtomicFile` tests are in `storage`; the five `TileLayoutStore` tests (`Layout_round_trips`, `Corrupt_layout_recovers_from_backup`, `Corrupt_layout_without_valid_backup_returns_empty_layout`, `Layout_with_zero_schema_version_is_rejected_and_falls_back`, `Missing_layout_gives_empty`) moved here in R1.4 as planned. |
| `FolderManagerTests` | 12 of 12 tests | `gf-core::folders::folder_manager::tests` | `Changed_event_fires_on_add_rename_and_remove` becomes `changed_callbacks_fire_on_add_rename_and_remove` (callback list replaces the event). `CreateFolder` returns a copy of the stored folder in Rust, so the rename test re-reads the stored folder. |
| `ItemIconFilesTests` | 8 of 8 tests (11 xUnit cases) | `gf-core::icons::item_icon_files::tests` | `DeleteCopy_removes_only_files_inside_the_directory` was ported in R1.3 with `ItemIconFiles::delete_copy`; the `Store` tests and recommendation constants landed in R1.7. `Store_rejects_files_that_are_not_pictures` is a theory over four names. The same C# file holds `ItemIconFolderManagerTests` (below) and `ItemIconBackupTests` (ported in R1.8, below). |
| `ItemIconFolderManagerTests` | 9 of 9 tests | `gf-core::icons::item_icon_files::folder_manager_tests` | Lives in `ItemIconTests.cs`. Uses `ItemIconFiles::store` to make copies and drives `FolderManager::set_item_icon` / `remove_item` / `delete_folder` / `rename_item`. Rust returns copies, so the tests re-read the stored item after each change. |
| `DesktopGridTests` | 11 of 11 tests (14 xUnit cases) | `gf-core::layout::desktop_grid::tests` | `SpanRoundsUpPastAFewPixels` is one test looping over the four theory cases. |
| `FolderTileMetricsTests` | 4 of 4 tests | `gf-core::layout::folder_tile_metrics::tests` | Lives in `DesktopGridTests.cs` in C#. |
| `PositionMathTests` | 6 of 6 tests | `gf-core::layout::position_math::tests` | |
| `MonitorDisplacementTests` | 9 of 9 tests | `gf-core::layout::monitor::tests` | C# returns the stored `FolderPlacement` reference from `RegisterFolder`, so the tests watch that object change after `UpdateMonitors`/`SetPosition`. Rust returns a snapshot copy, so the ported tests re-fetch with `get_placement` after each change; same assertions otherwise. |
| `TileLayoutTests` | 2 of 2 tests | `gf-core::layout::tile_layout::tests` | |
| `PopupLayoutTests` | 21 of 21 tests (44 xUnit cases: `PopupDropIndexTests` 2, `PopupGridTests` 2, `PopupMetricsTests` 4, `PopupPagingTests` 4, `PopupPlacementTests` 9) | `gf-core::popup::layout::tests` | Theories loop over the same cases. |
| `PopupNavigationTests` | 5 of 5 tests (18 xUnit cases) | `gf-core::popup::navigation::tests` | `Move` becomes `move_focus` (`move` is a keyword). |
| `PopupDragPagingTests` | 18 of 18 tests (22 xUnit cases) | `gf-core::popup::drag_paging::tests` | Theories loop over the same cases; `target` takes the default edge zone explicitly. |
| `FrostFilterTests` | 17 of 17 tests (20 xUnit cases) | `gf-core::glass::frost_filter::tests` | `DownsampleScalesWithTheDisplay` loops over the four theory cases; `BufferTooSmallIsRejected` expects the panic from `FrostFilter::apply`. |
| `GlassTintTests` | 6 of 6 tests (14 xUnit cases) | `gf-core::glass::glass_tint::tests` | `WhiteTextStaysReadableOnAnyBackdrop` loops over the nine luminance cases. |
| `BackdropAnalyzerTests` | 12 of 12 tests (24 xUnit cases) | `gf-core::glass::glass_tint::tests` | Same C# file as `GlassTintTests`; the three theories loop over their cases. |
| `WallpaperMappingTests` | 7 of 7 tests | `gf-core::glass::wallpaper::tests` | |
| `LabelContrastTests` | 4 of 4 tests | `gf-core::glass::label_contrast::tests` | Same C# file as `WallpaperMappingTests`. |
| `IconAnalysisTests` | 9 of 9 tests | `gf-core::icons::icon_analysis::tests` | `BufferTooSmallIsRejected` expects the panic from `IconAnalysis::analyze`. |
| `IconCacheFilesTests` | 6 of 6 tests | `gf-core::icons::icon_cache_files::tests` | `Key_WithoutAChosenPicture_KeepsTheNamingUsedBefore130` asserts the literal key `4600D49FA70EF154` (the C# `Hash("Url:steam://rungameid/1:C:\\Desktop\\Game.url:::0")`). |
| `BackupRestoreTests` | 12 of 12 tests | `gf-core::backup::tests` | Export/import round trip, the four `ZipSafety` cases, folder pictures, missing picture, auto-backup rotation (15 iterations), Merge collisions, newer schema, relinker environment expansion. |
| `ItemIconBackupTests` | 10 of 10 tests | `gf-core::backup::tests` | Lives in `ItemIconTests.cs`. Schema 2 rule, Replace/Merge icon restore and replaced-copy removal, missing file export, oversized archive icon skipped, checksum mismatch. |
| `ShellLauncherTests` | 5 of 5 tests (decision parts) | `gf-core::launch::tests` | `ResolveLocationCandidate` for `explorer.exe`, `notepad.exe`, the System32 directory, a shortcut fallback and the missing case. The `Process.Start` side is replaced by the `Launcher` trait/`FakeLauncher` and its Win32 implementation comes in R2.9. |
| `ReleaseInfoTests` | 5 of 5 tests (9 xUnit cases) | `gf-core::updates::release_info::tests` | Two theories (`Parse_ATagThatIsNotAPlainVersion_IsNotOffered` 3 cases, `IsNewerThan_ComparesVersions` 3 cases) loop over the same cases; the remaining three are single tests. |
| `MemoryTrimmingTests` | 0 of 1 tests | - | Not ported: the C# test only calls `GC.Collect(2, GCCollectionMode.Aggressive, blocking: true, compacting: true)` and asserts no runtime exception; it covers no GlassFolders code. Rust memory trimming (working set) is a Win32 call in a later phase. |

New tests that are not ports: 7 fixture tests in `model_fixtures.rs` (R1.1); 10 tests in R1.2 (4 storage extras, 3 AppPaths extras, `load_folders_maps_every_v1_preset_and_keeps_unknown_colours`, `data_dir_override_keeps_all_data_under_the_override_dir`) + 4 fixture migration tests in `config_fixtures.rs`; R1.3: 8 `FolderManager` extras (`new_folder_uses_the_default_palette_and_glyph`, `reorder_item_rejects_out_of_range_indices`, `size_style_and_visibility_persist`, `glyph_selection_clears_a_custom_picture_and_custom_icon_round_trips`, `reload_rereads_folders_from_disk_and_notifies`, `set_item_icon_switches_copies_and_reset_removes_only_the_copy`, `removing_an_item_removes_its_copy_but_never_a_file_outside_the_icons_folder`, `deleting_a_folder_removes_the_copies_of_all_its_items`) and 3 `delete_copy` extras; R1.4: 18 extras (3 `RectInt`, 2 `DesktopGrid` phase/tie-break, 2 `FolderTileMetrics` unknown-size/default checks, 4 `PositionMath` clamping/no-op/give-up/tie checks, 3 `MonitorDisplacementManager` default-home/case-insensitive/unknown-id checks, 4 `TileLayoutStore` JSON shape, missing schema, unknown properties, path checks); R1.5: 3 extras (`drop_index_returns_zero_for_empty_or_invalid_inputs`, `current_index_and_page_start_are_clamped_into_the_page`, `a_custom_edge_zone_width_is_respected`), plus extra cases inside `default_is_four_by_two_and_expands_to_four_by_three` (6x5), `expanding_keeps_the_first_visible_item_on_screen` (negative index), `card_draws_only_the_rows_its_items_use` (4x3 grid) and `a_dot_outside_the_page_range_is_ignored` (falls through to the edge zones); R1.6: 10 extras (`blank_ignores_dark_pixels_above_the_capture_noise_floor`; `tint_colour_rounds_half_to_even_and_clamps`, `light_panel_strength_scales_the_white_tint_up_to_the_cap`, `light_panel_tints_are_lighter_at_the_top_than_the_bottom`; `label_styles_carry_the_shadow_values_from_the_reference`, `plate_luminance_clamps_the_wallpaper_brightness`; `placement_reports_the_drawn_picture_rectangle`, `source_region_rejects_empty_images_and_targets`, `tile_region_wraps_negative_targets_into_the_picture`, `target_inside_the_picture_is_not_partial`); R1.7: 7 extras (`non_positive_dimensions_are_rejected`; `path_for_uses_the_v2_prefix_and_low_suffix`, `empty_or_missing_chosen_picture_uses_the_plain_source`, `adopt_with_a_chosen_picture_leaves_version_130_files_alone`, `unknown_item_type_uses_its_number_like_csharp_tostring`; `store_uses_fallback_name_and_extension_rules`, `store_reports_io_errors_separately_from_invalid_files`), plus the three R1.3 `delete_copy` extras now living beside the full `ItemIconFilesTests` port; R1.8: 44 backup tests = the 22 ports above + 22 new ones: 4 integration extras (`schema_1_fixture_zip_restores_folders_settings_and_folder_picture`, `schema_2_fixture_zip_restores_item_icon_and_allows_missing_settings`, `a_rust_made_zip_uses_the_csharp_entry_names_and_manifest_keys`, `missing_parts_bad_json_and_schema_zero_report_csharp_messages`) and 18 module extras in the new modules that have no C# test class (6 `zip_safety`, 4 `path_relinker`, 3 `clock`, 2 `manifest`, 3 `case_insensitive_map`); R1.9: 18 launch tests = 5 ports + 13 extras (`existing_shortcut_is_launched_through_the_shortcut_path`, `missing_shortcut_falls_through_to_the_target`, `store_app_runs_through_explorer_with_the_shell_apps_folder`, `store_app_without_an_aumid_strips_the_shell_prefix_from_the_target`, `a_non_store_item_with_an_aumid_also_runs_through_explorer`, `url_items_and_http_prefixes_launch_the_target`, `regular_item_carries_arguments_and_an_existing_working_directory`, `missing_working_directory_and_empty_arguments_are_dropped`, `fake_launcher_records_requests_and_reports_its_result`, `open_location_opens_a_folder_itself_and_selects_a_file_in_explorer`, `open_item_location_runs_through_the_launcher_or_reports_false`, `path_lookup_trims_entries_skips_empty_ones_and_tries_the_exe_suffix`, `path_helpers_follow_dotnet_combine_and_file_name_rules`); R1.10: 13 update tests = 5 ports + 8 extras (`parse_tag_requires_exactly_three_non_negative_components`, `version_text_display_and_constants_match_csharp`, `links_must_be_https_github_and_inside_the_repository_releases`, `installer_size_boundaries_and_checksum_name_case`, `malformed_json_shapes_are_not_offered`, `null_download_url_is_skipped_like_csharp`, `matches_handles_binary_marker_lines_upper_case_and_first_match_wins`, `is_newer_than_treats_an_unspecified_current_build_as_zero`); R1.11: 25 tests = 8 log extras (`level_for_maps_setting_names_through_log_level_setting`, `new_creates_the_directory_and_defaults_to_info_level`, `log_writes_csharp_lines_with_crlf_and_optional_error_text`, `level_threshold_drops_lower_messages_before_reading_the_clock`, `unwritable_log_folder_is_silently_ignored`, `main_log_rolls_when_it_reaches_one_megabyte_and_not_before`, `roll_shifts_older_files_and_removes_the_oldest`, `repeated_rolls_keep_only_five_log_files`) and 17 recovery tests (`new_starts_healthy_with_initialized_event_and_state_names`, `shell_lost_records_the_event_and_arms_the_250ms_timer`, `record_event_updates_message_time_and_logs`, `shell_ready_arms_the_100ms_immediate_timer`, `recover_now_arms_the_immediate_loop_and_only_shutdown_blocks_it`, `pause_cancels_the_timer_and_resume_restarts_the_loop`, `successful_reattach_verifies_and_counts_the_recovery`, `failed_reattach_skips_verify_and_doubles_the_backoff`, `failed_verify_also_doubles_the_backoff`, `backoff_sequence_times_out_after_two_minutes_and_twenty_attempts`, `a_timer_armed_before_the_deadline_still_runs_its_attempt`, `timeout_is_checked_after_a_failed_attempt_at_exactly_two_minutes`, `immediate_recovery_doubles_from_100ms_to_the_8s_cap`, `system_resume_logs_and_verifies_or_recovers`, `verify_or_recover_checks_guards_and_recovers_when_verification_fails`, `dispose_cancels_the_loop_and_blocks_recovery_entry_points`, `stale_timer_ticks_are_ignored_and_restarting_resets_the_backoff`).

## Deviations from the plan
- **R0.5 — development data folders are subfolders of the app folders.** At the owner's request (2026-12-20), the development build uses `%APPDATA%\GlassFolders\RustDev` and `%LOCALAPPDATA%\GlassFolders\RustDev` instead of the sibling folders `%APPDATA%\GlassFolders-RustDev` and `%LOCALAPPDATA%\GlassFolders-RustDev` in §5.4. The subfolders are still separate from the owner's real files in the parent folders.
- **R1.6 — `glass` input errors and optional parameters.** C# `FrostFilter.Apply` throws `ArgumentOutOfRangeException` for a non-positive width or height or a stride below `width * 4`, and `ArgumentException` for a short buffer. Rust `FrostFilter::apply` cannot return a different error type without changing its return shape, so it panics with a clear message instead (`assert!`, documented on the method); callers in `gf-win` only pass the size of the DIB they captured. C# optional parameters become explicit Rust entry points: `FrostSettings.for_scale` / `for_scale_with_blur(dpi_scale, blur_radius)`, `GlassTint::for_backdrop(light, strength)` and `for_light_panel(light, strength)` (callers pass `1.0` for the C# default), `BackdropLight::new(mean, bright)` with `dark = 0.0` and `with_dark(dark)`, `ImageRegion::new(...)` with `partial = false` and `with_partial(partial)`.
- **R1.7 — `icons` error handling.** `ItemIconFiles::store` returns `Result<PathBuf, ItemIconStoreError>` instead of throwing: `InvalidData` carries the messages of C#'s `InvalidDataException` for a missing, empty, oversized or unsupported file, and `Io` carries copy/directory failures. `IconAnalysis::analyze` panics on a non-positive width or height or a short buffer, the same choice as `FrostFilter::apply` in R1.6; `gf-win` passes the size of its decoded bitmap. `IconCacheFiles::path_for` takes `&Path` and returns `PathBuf`; `adopt_version_130_icon` takes `&FolderItem` and `&Path` and swallows filesystem errors as C# does. The C# test `ItemIconFolderManagerTests` reads back the same `FolderItem` instance the manager mutates; in Rust `FolderManager` stores copies, so the ported tests re-read the item.
- **R1.8 — `backup` error handling, case comparison and API shape.** C# throws `InvalidOperationException` for rejected archives, unsupported schemas, bad checksums and missing entries, `JsonException` for unparsable JSON, and IO exceptions for filesystem problems; Rust returns `Result<_, BackupError>` with `BackupError::{InvalidOperation(String), Io(io::Error)}`. `InvalidOperation` keeps the C# messages (e.g. `"Backup archive is missing 'manifest.json'."`, `"Backup schema version {n} is not supported by this version of GlassFolders."`, `"Checksum mismatch for entry ..."`) and also covers parse failures as `"Failed to parse '<file>' from backup archive."` and zip decode errors (`io` errors inside a zip error stay `Io`). `OrdinalIgnoreCase` goes through `eq_ignore_case` (lowercase compare): correct for the ASCII ids, hex checksums, archive names and test folder names, an approximation for non-ASCII folder/item names. The manifest's `createdAt` is kept as text (ISO 8601 UTC written as `yyyy-MM-ddTHH:mm:ss.fffffffZ`) so any C# timestamp survives a round trip. `BackupManifest.app_version` defaults to `"0.6.0"` and `export` writes `env!("CARGO_PKG_VERSION")` (`0.1.0` today) where C# writes its assembly version (`1.4.0`). Optional C# parameters and overloads become explicit Rust entry points: `BackupService::new(Option<&Path>)`, `export(&Path, &ConfigurationManager, Option<&[String]>, Option<&Path>)`, `create_auto_backup(&ConfigurationManager, reason: &str)` (no `"auto"` default), `apply_import(&mut ImportPlan, ImportMode, &ConfigurationManager, &mut FolderManager)` (the plan is taken by `&mut` because Replace/Merge rewrite it as C# mutates its `ImportPlan`), and `ImportPlanner::create_plan_from_reader` requires `Read + Seek`. Icon-cache files are written in sorted file-name order (C# uses `Directory.GetFiles` filesystem order; entry set and manifest are identical). `PathRelinker` has no Windows dependency in `gf-core`: it reads `USERPROFILE`, `ProgramFiles`, `ProgramFiles(x86)` and `SystemRoot`/`windir` from the process environment instead of `Environment.GetFolderPath`, skipping a step when the variable is absent, and `BackupManifest.machine_name` reads `COMPUTERNAME` (then `HOSTNAME`) instead of `Environment.MachineName`.
- **R1.9 — `launch` split into decision and side effect.** `ShellLauncher.cs` lives in `GlassFolders.Native`, but Phase 1 is `gf-core` (no `windows` dependency), so the pure decision part moves to `gf-core::launch` and the `Process.Start` part sits behind `Launcher` (Win32 `ShellExecuteExW` in `gf-win::shell::launch`, R2.9). C# `Launch`/`OpenLocation` wrap `Process.Start` in `try/catch` and return `bool`; Rust `Launcher::launch` returns that `bool`, and `launch_item`/`open_item_location` run the decision then the launcher. `ResolveLocationCandidate` and `FindInPathOrSystem` stay in `gf-core::launch` because `ShellLauncherTests` calls the former directly; existence checks use `std::fs` (`Path::is_file`/`is_dir`), `Path.GetFullPath` uses `std::path::absolute` (both call `GetFullPathNameW` on Windows), and the Windows/System32/PATH directories come from the `SystemRoot`/`windir`/`PATH` environment variables instead of `Environment.GetFolderPath`/`GetEnvironmentVariable`. `full_path` returns `None` when the path cannot be made absolute where C# lets `Path.GetFullPath` throw. C# never sets a `Verb`, so `LaunchRequest` has only `file_name`, `arguments` and `working_directory` (`None` where C# leaves `ProcessStartInfo` unset). `FakeLauncher` is compiled into `gf-core::launch` (not test-only) so later crates' tests can use it.
- **R1.10 — `updates` link text, version parsing and case comparison.** C# `ReleaseInfo` stores `Uri` values (`Page`, `Installer`, `Checksums`), and `ReleaseLink` returns the `Uri` that `Uri.TryCreate(..., UriKind.Absolute)` accepted, so `AbsoluteUri` is canonical (lower-case host, default `:443` dropped, dot-segments removed, IDN/escaping normalised). Rust keeps links as the original text after the same checks (`https`, host `github.com`, path prefix `/{Repository}/releases/` case-insensitive, userinfo/port/query/fragment handled) and adds no URL crate, so the stored string is the text from JSON rather than `Uri.AbsoluteUri`; `UpdateService` only feeds it to the HTTP client. `Version` is a small `gf-core` type (`ReleaseInfoTests` uses `System.Version.Parse`/`TryParse` and `ToString(3)`): it parses 2–4 dot-separated non-negative `Int32` components with per-component trimming and optional leading sign like `Version.TryParse`, keeps `build`/`revision` as `-1` when absent, and compares/prints like `System.Version`. `OrdinalIgnoreCase` uses the same lowercase-compare helper as R1.8. `Matches` reads the stream to its end from the current position with `Read`; I/O errors surface as `io::Result::Err` where C# lets the `IOException` escape. `parse_tag(None)` is `Option::None` in Rust (C# accepts a nullable `string?`). Optional parameters become methods (`is_newer_than(&Version)`, `matches(&str, &mut impl Read)`).
- **R1.11 — `log` and `recovery` host seams.** `DiagnosticService` uses `&self` methods with an `AtomicI32` level and a `Mutex` around the roll/append, takes the log directory and an injected `TimestampClock` instead of reading `AppPaths.LogsDir`/`DateTime.Now` (no date crate in §4.2 and no Windows dependency in `gf-core`; `gf-app` supplies a Win32 local-time clock in R2.1), and has no static `Instance` (the app owns one instance). Error text is passed as `Option<&str>` (the app formats exceptions), writes use Windows `\r\n` like `Environment.NewLine`, and log/roll IO failures are silently ignored as in C#. `ExplorerRecoveryService`'s async task becomes a pure state machine: timers are returned as `RecoveryWait { delay_ms, token }` (the driver arms a timer, ignores wrong or stale tokens, and calls `on_wait_elapsed(token, reattach, verify)` when it fires), callbacks are closures (the caller applies C#'s `?? false` for the loop and `?? true` for `verify_or_recover`/`notify_system_resume`, and handles exceptions as `false`), `DiagnosticService` calls and `Dispatcher.BeginInvoke(StateChanged)` go through `RecoveryHost::{log, state_changed}`, and the clock is injected via `RecoveryHost::now_ms` (wall-clock milliseconds; only differences drive the 2 minute timeout). `Dispose` (with `PocController`'s prior `IsShuttingDown = true`) is `dispose()`; `RecordEvent` is `record_event`. The C# `catch (OperationCanceledException)` and fatal-task `catch (Exception)` blocks have no separate Rust path: cancellation clears the pending timer/token, and panics abort in release (`panic = "abort"`). `MemoryTrimmingTests` is not ported: it only calls .NET's `GC.Collect(2, Aggressive, blocking: true, compacting: true)` and asserts the runtime accepts it; no GlassFolders code is covered.

## Blocked
(none)

## Needs owner check
- **R1.8 — cross-app backup restore (Gate B).** Rust tests cover hand-built schema 1/2 fixture zips and Rust↔Rust round trips, and a Rust-made zip is checked against the C# entry names and manifest keys, but the executor never launches the C# v1.4.0 app or touches its data. Check at Gate B: export from C# v1.4.0 (with and without item icons), import in the Rust dev app in Replace and Merge mode; export from the Rust dev app, import in C# v1.4.0; expect folders, settings, folder pictures and item icons to come back and no schema or checksum error. How to check: the Backups/Import feature in the Rust dev app and the installed C# v1.4.0 app on the owner's PC.

## Answers to questions the plan asked
- **R1.2 — §5.2: which of `FolderDef.x/y` and `poc-layout-{hostKind}.json` is authoritative for desktop positions?** The **layout file is authoritative**. In `PocController.CreateAllTiles` (`src/GlassFolders.App/Poc/PocController.cs` ~544-553), each visible folder is first looked up with `_layout.Find(f.Id)`; if found, the tile is created at the layout's X/Y. `folders.json` X/Y is used only when the layout has no entry for that folder **and** `HasRestoredPosition(f)` is true (~556-560): `!(x == 0 && y == 0) && !(x == 100 && y == 100)`, because `(0,0)` and `(100,100)` were the old defaults for a folder not yet placed. That fallback covers a backup that restored `folders.json` without the layout file; everything else is placed in a free desktop cell. On every move, `SavePosition` (~507-512) writes both: `_layout.Set` + `_store.Save(_layout)` and `_folderManager.SetFolderPosition(id, x, y)`, which updates `folders.json` and saves it. Rust must keep writing both and port `HasRestoredPosition` with the controller.
- **R1.2 — `--data-dir <dir>` layout (dev-only flag).** `AppPaths::with_data_dir(dir)` sets the base data dir to `<dir>` and the local data dir to `<dir>\local`, so `folders.json`, `settings.json`, layout, icons and backups sit in `<dir>` and logs, `IconCache` and `Updates` sit in `<dir>\local`. The CLI flag itself is parsed in `gf-app` (R2.1).

## Ideas for later
(none)

## Measurements
| When | Private MB | Working set MB | Startup ms | Exe MB | Installer MB |
|------|-----------|----------------|------------|--------|--------------|

## Parity checklist (section 13 of the plan)

**Data and process**
- [ ] (A) Reads C#-written `folders.json`, `settings.json`, layout file; writes files C# v1.4.0 reads back unchanged.
- [ ] (A) Migrations v1→v2 for folders, settings, layout.
- [ ] (A) `.bak` fallback on a corrupt main file.
- [ ] (A) Icon cache names identical (section 5.3).
- [ ] (A) Backup zips interchangeable with C# in both directions; all ZipSafety limits.
- [ ] Single instance; second launch opens Settings; installer-style exit event closes cleanly.
- [ ] Start with Windows, `--tray` waits for the shell, startup delay.
- [ ] Portable mode.
- [ ] Rolling logs with levels.

**Desktop folders**
- [ ] On the desktop layer, below app windows, not in taskbar or Alt+Tab, not activated by clicks.
- [ ] Sizes Small/Medium/Large follow the desktop icon size; Solid and Glass styles; custom picture.
- [ ] Frosted plate on hover and while open; label contrast on bright and dark wallpapers.
- [ ] Item count badge setting; missing-target badge setting.
- [ ] Drag with lift, snap to free grid cell, never over desktop icons.
- [ ] Multi-monitor: home monitor, displacement to primary when unplugged, return when plugged back; Move to Monitor.
- [ ] Explorer restart and crash recovery; sleep/resume; lock/unlock; Recover now.
- [ ] Display scale and resolution changes without restart.
- [ ] Hide all, pause.
- [ ] Files dropped on a tile are added.

**Popup**
- [ ] Glass matches the reference (tint, gloss, rim, shadow, corners) at default settings; transparency, blur, border, shadow and corner sliders take effect.
- [ ] Solid panel under high contrast or transparency effects off.
- [ ] Placement beside the folder, fits small screens.
- [ ] Paging, dots, slide animation; expand/collapse with animation.
- [ ] Keyboard navigation and launch.
- [ ] Drag to reorder with reflow, page turn while dragging.
- [ ] Drop from Explorer; empty state text.
- [ ] Item menu: Open, Open file location, Rename…, Change icon… (warning under 128 px), Reset icon, Remove from folder.
- [ ] 256 px icons, padded-icon crop, low-res tile, custom icons.
- [ ] Open/close animation, glint, press feedback; every animation switch and speed works; "follow Windows" works.

**Dialogs, settings, tray**
- [ ] Folder editor: name, colours, glyphs, size, style, picture, preview.
- [ ] Message boxes and prompt with correct default/Escape behaviour.
- [ ] Glass context menus with submenus and keyboard.
- [ ] Settings: every control on all seven pages, light and dark theme, follow Windows theme live.
- [ ] Tray menu complete; greyed icon when paused; survives Explorer restart.
- [ ] Update check (dev identity: check and report only).
- [ ] Text input handles IME (Chinese input) and emoji.

**Quality**
- [ ] Memory, startup, size targets met (section 1) or the gap explained.
- [ ] No panics in normal use (`panic = "abort"` in release; any `unwrap()` in non-test code needs a comment saying why it cannot fail).
- [ ] `cargo clippy -D warnings` clean; all tests pass in CI.
