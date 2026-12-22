[Tiếng Việt](README.md) · **English**

# Clear App Data

[![Windows x64](https://img.shields.io/badge/Windows-x64-0078d4)](https://github.com/quymixu/clear-app-data/releases/latest) ![Rust](https://img.shields.io/badge/Rust-Win32-92400e) [![CI](https://github.com/quymixu/clear-app-data/actions/workflows/ci.yml/badge.svg)](https://github.com/quymixu/clear-app-data/actions/workflows/ci.yml) [![MIT](https://img.shields.io/badge/License-MIT-238636)](LICENSE)

Clear an app’s data or cache on Windows without uninstalling it.

**[Download for Windows x64](https://github.com/quymixu/clear-app-data/releases/latest)** · [Changelog](CHANGELOG.md) · [Report a bug](https://github.com/quymixu/clear-app-data/issues) · [Source code](https://github.com/quymixu/clear-app-data/tree/main/src)

Open `Clear.App.Data.exe`, approve administrator access when Windows prompts you, then select **English** in the upper-right corner. No installation needed.

![Clear App Data showing folders, a Registry key and the backup option](docs/clear-app-data-en.png)

*The screenshot uses sample data.*

## Why I built this

I wanted the same **Clear storage** and **Clear cache** options I use on Android. Only some Windows apps offer [Reset in Advanced options](https://support.microsoft.com/en-us/windows/apps/repair-apps-and-programs-in-windows).

## How to use it

Find **MSIX/AppX** apps registered for the current account by display name or Windows package name. Clear skips system-signed packages, frameworks and packages without an app entry. Clearing data preserves the package root and Windows-managed folders. **Cache** lists temporary storage and recognized caches. Some apps also keep settings in `LocalCache`.

1. Find and select an app in the list.
2. Choose a scan mode. Click **Open** next to a folder to inspect it.
3. Save your work, close the app you’re cleaning and review the selected items. Leave **Back up before clearing** on if you might want to restore them later.
4. Click **Clear data** or **Clear cache** and confirm.

**Already uninstalled the app?** Press `Ctrl+F` to focus the search box, type the app’s name and press `Enter` to look for leftover data. Press `F5` to refresh the list and rescan the selected app.

| Mode | What it finds |
| --- | --- |
| **App data** | Data folders and Registry keys specific to the app. |
| **Cache** | Recognized cache folders, including those in individual profiles. Skips the Registry. |
| **Deep scan** | Searches fixed and removable drives with drive letters. Clear checks the app name, executable path and product name against the Registry and configuration files. Press `Esc` to stop. |

Deep scan groups results by how they relate to the app, then by drive and Registry.

- **Blue · Confirmed** covers data and settings Clear identifies as belonging to the app.
- **Amber · Workspaces and shared folders** covers locations the app uses that may contain your projects or personal files.
- **Red · Name matches only** covers locations where the name alone cannot establish ownership.

Clear checks package metadata, workspace settings and limited log samples on your PC. A folder in Documents stays red if the name is the only match.

Deep scan starts with nothing checked. **Select all** checks or unchecks both blue and amber items. Red items keep their manual selections. Use **Open** to check paths before deleting anything, especially workspaces and shared folders.

> **Before you clear data**<br>
> Apps can share folders. Check the paths, especially when searching by name. Clearing data can reset your preferences or sign you out. The scan may miss some storage locations.

Clear always runs as administrator. During **Deep scan**, it retries blocked directory listings without changing folder permissions. Click the unreadable item count to see the paths and errors.

## Backups and recovery

Open **Backups** to see the active backup folder and choose a copy to restore. Restoring a backup replaces the current data at the saved locations.

The default folder is `%LOCALAPPDATA%\Clear App Data\Backups`. Backups may contain unencrypted personal data. Keep them private and restore only copies you trust.

To keep settings and backups beside the EXE, create a `ClearAppData` folder next to it before launch.

<details>
<summary>Build on Windows x64</summary>

Install stable Rust (MSVC), Visual Studio C++ Build Tools and the Windows SDK. Open an x64 Developer PowerShell as administrator in the folder containing `Cargo.toml` so that `rc.exe` is on the path.

```powershell
cargo test --locked --release
.\release.ps1
```

The output file is `target\release\Clear App Data.exe`.

</details>

[Contributing](CONTRIBUTING.md) · [Report a security issue](SECURITY.md) · [MIT License](LICENSE)
