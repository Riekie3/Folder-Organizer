# GlassFolders — User Guide

Welcome to **GlassFolders**, a native Windows 11 desktop organizer that brings elegant, iOS/Android-style app folders to your desktop background with frosted glass popups, multi-monitor intelligence, and zero idle overhead.

---

## What's new in 2.0

GlassFolders 2.0 is rebuilt as a native app. It looks and works the same, and everything you have carries over.

- **Nothing else to install.** It is one small program and no longer needs .NET.
- **Faster and lighter.** Folders appear in about half a second, and it uses about a third of the memory.
- **Same data.** Your folders, settings, positions, icons and backups are used as they are, and backups work both ways with 1.4.0.
- **Hints.** Resting the pointer on a desktop folder, an item, or a popup button shows a short hint.
- **Smoother popups.** A popup grows out of its folder without a flash.
- **Safer.** Reset to Defaults stops if it cannot save a safety backup first, and a folders file that cannot be read is kept as `folders.json.unreadable` instead of being lost.

---

## Table of Contents
1. [Getting Started](#getting-started)
2. [Folder Basics](#folder-basics)
3. [Managing Shortcuts & Apps](#managing-shortcuts--apps)
4. [Customizing Appearance & Glass Effects](#customizing-appearance--glass-effects)
5. [Multi-Monitor Workflows](#multi-monitor-workflows)
6. [Animations & Accessibility](#animations--accessibility)
7. [Backup, Restore & Portability](#backup-restore--portability)
8. [System Tray & Quick Controls](#system-tray--quick-controls)
9. [Troubleshooting & Recovery](#troubleshooting--recovery)

---

## 1. Getting Started

### Installation
- Run `GlassFolders-Setup-v<version>.exe`.
- The installer installs per-user into `%LOCALAPPDATA%\Programs\GlassFolders` without requiring administrative privileges (UAC).
- Optionally check **Start GlassFolders when Windows starts** during installation.
- **Portable use:** put an empty file named `portable.flag` next to `GlassFolders.exe`. It then keeps all its data in a `data` folder beside it.

### Updating
- From 1.4.0 on, GlassFolders checks GitHub once a day and asks before updating. **Update now** downloads and verifies the installer, installs it and opens GlassFolders again. Check at once with **Settings > About > Check for updates**, or turn the daily check off under **General**.
- Version 2.0 and later install over 1.4.0 and earlier in the same way, and setup removes the old version's files. It no longer needs .NET; if no other program uses .NET 10, you can remove it in Windows' **Installed apps**.
- Version 1.3.0 and earlier cannot update themselves. Update those by hand: download the new setup and run it over the installed copy.
- Run the new setup over the installed copy. You do not need to uninstall the old version first.
- Setup closes the running app cleanly, replaces the program files in place, and keeps your folders, layouts, settings and custom icons. Your **Start with Windows** and desktop shortcut choices are remembered.
- If GlassFolders cannot close by itself, Setup asks you to close it before continuing, so files that are still in use are never overwritten.

### Launching
- Launch **GlassFolders** from your Start Menu or Desktop shortcut.
- GlassFolders runs quietly on your desktop layer and adds a glossy folder icon to your **System Tray** (near the clock in the bottom-right taskbar).
- If you launch `GlassFolders.exe` a second time, it automatically signals the running instance and opens the **Settings** window.

---

## 2. Folder Basics

### Desktop Folders
Folders appear on your desktop as coloured folders with a white glyph, lined up with your desktop icons. Pointing at one, or opening it, shows a frosted plate around it.
- **Never In Your Way:** Desktop folders stay permanently behind normal application windows.
- **Show Desktop (Win+D):** Pressing `Win+D` shows your desktop with your GlassFolders fully visible and interactive.
- **Desktop Marquee & Icons:** You can still click desktop shortcuts, drag marquee selection boxes, and right-click the desktop wallpaper.

### Opening a Folder
- Click any folder tile on your desktop. Its popup grows out of the folder and opens beside it.
- Click outside the popup, click ✕, or press `Escape` to close it.
- Rest the pointer on a folder, an item or a button for a moment to see a hint. A warning mark on an item means its file or program was not found.
- With more items than fit, change page with the mouse wheel, the left and right arrow keys, or the dots at the bottom.
- Once an icon has focus, the arrow keys move between icons, `Home` and `End` go to the first and last icon on the page, and `Enter` opens the focused icon. With no icon focused, `Left`/`Right` and `Home`/`End` change pages.
- Click the expand button in the header to show one more row per page. Click it again to go back.
- Set how many columns and rows a popup shows in **Settings → Appearance → Popup Layout**.

### Moving Folders
- **Click and hold** a folder and drag it where you want it. The folder lifts slightly under the pointer with a soft shadow, so it reads as floating above the desktop.
- When you let go, it glides into the nearest free cell of your desktop's icon grid and settles there, as desktop icons do. Turn the snapping off with **Settings → General → Snap folders to the desktop icon grid when dragging**.
- This motion follows the drag setting under **Settings → Animations**. With animations turned off or reduced motion enabled, the folder snaps to its cell at once.

### Creating a New Folder
1. Right-click the **GlassFolders System Tray icon** and select **New Folder...**, OR open **Settings → Folders → Create New Folder**.
2. Give your folder a name (e.g. *Dev Tools*, *Productivity*, *Games*).
3. Pick a glyph, a colour, a style (Solid or Glass) and a size.
4. Click **Save**. The folder appears in the first free spot on your main screen's desktop grid, below the icons already in the left column. It never lands on an icon or another folder.

### Changing a Folder's Look
Right-click a folder:
- **Change Icon:** pick another glyph (each choice shows its picture, with **Plain folder** first), or **Choose Picture...** to show a picture instead of the folder. GlassFolders keeps its own copy of the picture and only ever displays it. **Remove Picture** goes back to the folder.
- **Size:** Small, Medium or Large. The folder keeps its centre.
- **Appearance...:** name, glyph, colour, style and size together, with a preview.
- To show how many items each folder holds, turn on **Settings → General → Show how many items each folder holds**.

---

## 3. Managing Shortcuts & Apps

### Adding Items to a Folder
1. Click the folder to open its popup window.
2. Right-click an empty part of the popup and choose **Add items…**. You can also move the pointer over the header and click **⋯**, drop files onto the popup, or open **Settings → Folders → Edit**.
3. Choose the target file:
   - **Desktop / Start Menu Shortcuts (`.lnk`)**: Automatically resolves target paths, icons, and arguments.
   - **Executables (`.exe`, `.cmd`, `.bat`)**: Direct path execution.
   - **UWP Apps & System Utilities**: Use shell shortcuts (e.g. `shell:AppsFolder\...` or `ms-settings:`).
   - **Web URLs**: Directly enter web links (e.g. `https://github.com`).
4. GlassFolders extracts high-resolution icons automatically and caches them locally.

### Launching an Item
- Open the folder popup and click any item tile.
- The target application launches immediately using Windows Shell Execution.

### Reordering & Removing Items
- Drag an icon onto another cell on the same page to reorder it. The icon lifts under the pointer and the other icons slide aside to open the cell it will land in; on release it settles there. Press `Esc` while dragging to put it back.
- To move an item to another page, keep dragging and rest it at the left or right edge of the grid, or over a page dot. After a moment the popup turns the page; drop the icon in the cell you want. Each edge entry turns one page, while a page dot jumps straight to its page.
- In the folder popup, right-click any item to view options:
  - **Open**: Runs the item.
  - **Open file location**: Shows where the item lives in File Explorer.
  - **Rename...**: Changes the name shown in the folder. The app or file itself is not renamed.
  - **Change icon...**: Shows a picture of your choice instead of the icon Windows gives the item (see below).
  - **Reset icon**: Appears when an item has a chosen icon, and brings back the Windows icon.
  - **Remove from folder**: Takes the item out of the folder (does not delete the application from your PC).

### Changing an Item's Icon
Right-click an item and choose **Change icon...**, then pick a picture (`.png`, `.ico`, `.jpg`, `.jpeg`, `.bmp`, `.gif`, `.tif` or `.tiff`, up to 2 MB).

**Recommended: a square PNG, 256 x 256 px, with a transparent background.**
- 256 px stays sharp on every display scale, up to about 350 %. The popup draws icons at roughly 70 to 145 px on screen depending on your scaling.
- 128 x 128 px is the smallest that looks good. A smaller picture gets a warning, and you can still use it.
- Keep the artwork inside the middle 90 % of the square so it does not touch the edge. A transparent background lets the glass show through.
- A picture that is not square is fitted inside a square, not stretched. An `.ico` file uses its largest image.

GlassFolders keeps its own copy of the picture and only ever displays it, so moving or deleting the original does not affect the icon. The icon stays when you rename the item, is included in backups, and is removed together with the item. **Reset icon** goes back to the Windows icon.

Picking an icon out of an `.exe` or `.dll` is not available yet; save it as a PNG or ICO first.

---

## 4. Customizing Appearance & Glass Effects

Open **Settings → Appearance**. Changes show in Settings at once and are saved a moment after the last one. The folder popup uses them the next time it opens.

- **Theme**: *Follow Windows*, *Light* or *Dark*. This sets the colours of Settings, menus and dialogs. *Follow Windows* changes when you change Windows' colour mode. The folder popup keeps its blue glass in both.
- **Transparency**: how see-through the glass is. Low is nearly solid; high shows more of the wallpaper. Text always stays readable.
- **Blur**: how soft the wallpaper behind the glass is.
- **Border**: the light edge around the glass. 0 hides it.
- **Shadow**: the shadow under the glass. 0 hides it.
- **Corner radius**: how round the popup's corners are (16 to 48). Settings and dialogs use a slightly smaller radius.
- **App icon size**: *Small*, *Medium* or *Large* app icons in the popup.
- **Columns and rows**: how many apps fit on a popup page.
- **Reset glass settings** puts the five glass sliders back to their defaults.

If Windows has **Transparency effects** off, or high contrast is on, the glass becomes a solid panel.

Under **Explorer Recovery**, **Log level** chooses how much the diagnostic log records: Errors, Warnings, Info or Debug.

- **Folder colours and styles**: right-click a folder and choose **Appearance...** (see *Changing a Folder's Look*).

---

## 5. Multi-Monitor Workflows

GlassFolders includes built-in relative coordinate mapping:

- **Move Between Monitors**: Drag a folder across display boundaries, or right-click the folder and choose **Move to Monitor ▸** to send it directly to a specific display.
- **Disconnecting Monitors**: When a secondary monitor is unplugged or powered down, GlassFolders automatically displaces its folders to your primary display so your shortcuts are never lost off-screen.
- **Reconnecting Monitors**: As soon as Windows detects the secondary monitor again, displaced folders automatically jump back to their saved positions on that display.
- **Heterogeneous DPI**: If you move folders between displays with different scale factors (e.g. 100% and 150%), folder dimensions and icons automatically rescale smoothly.
- **Display changes**: When the scale, resolution or monitors change, folders move with it and fit the new icon grid a moment later. An open popup closes.

---

## 6. Animations & Accessibility

Open **Settings → Animations** to adjust motion dynamics:

- **Master Animation Toggle**: Turn all animations on or off with a single click.
- **Windows Reduced Motion**: When "Show animations in Windows" is disabled in Windows Settings, GlassFolders automatically respects your system preference and disables motion.
- **Speed Multiplier**: Adjust animation speed between 0.5× (slow & elegant) and 2.0× (ultra-snappy).
- **Granular Controls**: Independently enable or disable:
  - Folder Popup Open/Close
  - Tile Hover Glow
  - Tile Press Feedback
  - Item Launch Bounce
  - Settings Dialog Fade
  - Dragging a folder and popup items
- **Zero-Wakeup Architecture**: No timer runs while nothing animates, so the idle processor use is zero.

---

## 7. Backup, Restore & Portability

Open **Settings → Backup & Restore** to safeguard your desktop configuration:

### Creating an Export Archive
1. Click **Export Backup...**.
2. Choose where to save your `.zip` archive (e.g. your OneDrive, Dropbox, or USB flash drive).
3. The archive contains:
   - `manifest.json`: Configuration metadata, SHA-256 integrity checksums, and the folder-to-picture and item-to-icon maps.
   - `folders.json`: All folders, shortcuts, layout coordinates, and appearance settings.
   - `settings.json`: Appearance, animation, layout and recovery settings.
   - `icons/`: All cached custom icons and extracted shortcut graphics.
   - `folder-icons/`: The pictures your folders show instead of the drawn folder.
   - `item-icons/`: The icons you chose for items inside folders.

### Restoring from an Archive
1. Click **Import Backup...**.
2. Select your `.zip` backup archive.
3. Choose an import mode:
   - **Replace All**: Wipes current configuration and replaces it with the archive.
   - **Merge**: Adds new folders and preserves existing ones.
4. **Smart Path Relinker**: If restoring onto a new machine with a different Windows username, GlassFolders automatically detects path discrepancies (e.g. `C:\Users\OldUser\` → `C:\Users\NewUser\`) and repairs shortcut targets.
5. **Safety Backups**: GlassFolders automatically creates a pre-action backup snapshot before every import, allowing you to restore your previous layout at any time.

---

## 8. System Tray & Quick Controls

Right-clicking the **GlassFolders System Tray Icon** provides instant access:

| Menu Item | Action |
|---|---|
| **New Folder...** | Opens the creation dialog to make a new desktop folder |
| **Show/Hide Desktop Folders** | Quickly hides all folders for clean desktop screenshots |
| **Pause GlassFolders** | Suspends desktop rendering and minimizes working set |
| **Settings** | Opens the comprehensive GlassFolders management window |
| **Explorer Recovery ▸ Recover Now** | Manually re-attaches desktop surfaces to Windows Explorer |
| **About** | Displays version, publisher credits (Rie-Sources), and system environment |
| **Exit** | Gracefully cleans up desktop surfaces and shuts down the application |

---

## 9. Troubleshooting & Recovery

### Windows Explorer Restarted or Crashed
- If Windows Explorer restarts (e.g. after a graphics driver update or taskbar crash), GlassFolders' **ExplorerRecoveryService** automatically detects shell re-initialization and re-attaches all folder surfaces within ~750 milliseconds.
- If desktop surfaces ever fail to appear, right-click the system tray icon and select **Explorer Recovery → Recover Now**.

### Checking Diagnostic Logs
- GlassFolders maintains rolling logs in:  
  `%LOCALAPPDATA%\GlassFolders\logs\glassfolders.log`
- Up to 5 rolling files of 1 MB each are preserved.
- A start that fails shows a message, and a crash is written to this log.

### An Item Shows a Plain Icon
- If an item was added from a desktop shortcut that has since been deleted, Windows has nothing to read its icon from. GlassFolders uses the icon it saved earlier, and shows a plain one if there is none. Right-click the item and choose **Change icon...** to give it a picture.

### Resetting to Defaults
- If configuration files become corrupted, open **Settings → Backup & Restore** and click **Reset to Defaults**. It saves a safety backup first and stops with "Reset failed" if it cannot, so nothing is erased.
- A folders file that cannot be read is kept next to the new one as `folders.json.unreadable`.
- Alternatively, launch GlassFolders with the `--reset` command line flag.

---

## 10. Credits & Publisher

- **Publisher**: [Rie-Sources](https://rie-sources.com/)
- **Website**: [https://rie-sources.com/](https://rie-sources.com/)
- **License**: MIT License
