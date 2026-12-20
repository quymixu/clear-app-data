[Tiếng Việt](README.md) · **English**

# Clear App Data

[![Windows x64](https://img.shields.io/badge/Windows-x64-0078d4)](https://github.com/quymixu/clear-app-data/releases/latest) ![Rust](https://img.shields.io/badge/Rust-Win32-92400e) [![CI](https://github.com/quymixu/clear-app-data/actions/workflows/ci.yml/badge.svg)](https://github.com/quymixu/clear-app-data/actions/workflows/ci.yml) [![MIT](https://img.shields.io/badge/License-MIT-238636)](LICENSE)

Clear an app’s data or cache on Windows without uninstalling it.

**[Download for Windows x64](https://github.com/quymixu/clear-app-data/releases/latest)** · [Report a bug](https://github.com/quymixu/clear-app-data/issues) · [Source code](https://github.com/quymixu/clear-app-data/tree/main/src)

Run `Clear.App.Data.exe` directly, then select **English** in the upper-right corner. No installation needed.

![Clear App Data showing folders, a Registry key and the backup option](docs/clear-app-data-en.png)

*The screenshot uses sample data.*

## Why I built this

I wanted the same **Clear storage** and **Clear cache** options I use on Android. Only some Windows apps offer [Reset in Advanced options](https://support.microsoft.com/en-us/windows/apps/repair-apps-and-programs-in-windows).

## How to use it

1. Select an app or drop its `.exe` file into the window.
2. Choose a scan mode. Click **Open** next to a folder to inspect it.
3. Save your work, close the app you’re cleaning and review the selected items. Leave **Back up before clearing** on if you might want to restore them later.
4. Click **Clear data** or **Clear cache** and confirm.

**Already uninstalled the app?** Press `Ctrl+F` to focus the search box, type the app’s name and press `Enter` to look for leftover data. Press `F5` to refresh the list and rescan the selected app.

| Mode | What it finds |
| --- | --- |
| **App data** | Data folders and Registry keys specific to the app. |
| **Cache** | Recognized cache folders, including those in individual profiles. Skips the Registry. |
| **Deep scan** | Also looks for user Registry settings linked to the executable or installation folder. Nothing is selected by default. |

> **Before you clear data**<br>
> Apps can share folders. Check the paths, especially when searching by name. Clearing data can reset your preferences or sign you out. The scan may miss some storage locations.

Start with normal permissions. Use **Run as admin** only when an item requires it.

## Backups and recovery

Open **Backups** to see the active backup folder and choose a copy to restore. Restoring a backup replaces the current data at the saved locations.

The default folder is `%LOCALAPPDATA%\Clear App Data\Backups`. Backups may contain unencrypted personal data. Keep them private and restore only copies you trust.

To keep settings and backups beside the EXE, create a `ClearAppData` folder next to it before launch.

<details>
<summary>Build on Windows x64</summary>

Install stable Rust (MSVC), Visual Studio C++ Build Tools and the Windows SDK. Open an x64 Developer PowerShell in the folder containing `Cargo.toml` so that `rc.exe` is on the path.

```powershell
cargo test --locked --release
.\release.ps1
```

The output file is `target\release\Clear App Data.exe`.

</details>

[Contributing](CONTRIBUTING.md) · [Report a security issue](SECURITY.md) · [MIT License](LICENSE)
