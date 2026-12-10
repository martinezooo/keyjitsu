# Keyjitsu user guide

See the [README](../README.md) for features, screenshots and downloads.

## Installation and updates

Download Keyjitsu from the [latest release](https://github.com/martinezooo/keyjitsu/releases/latest). SHA-256 checksums are attached to the release. Connect your Voyager and quit ZSA Keymapp before starting Keyjitsu, since the raw HID interface can only be used by one application at a time.

### macOS (Apple Silicon)

Open the signed and notarized DMG and drag Keyjitsu into Applications.

To update, open **Settings → Application → Check for updates**. Keyjitsu downloads signed releases and checks their SHA-256 digest, Developer ID, bundle identifier and notarization. Installation requires confirmation and preserves user data. If replacement fails, the updater attempts to restore the previous app.

Users of beta.4 or earlier should install the latest signed DMG manually once, because their update checker misses prereleases. Use the signed releases rather than older ad-hoc-signed CI archives.

### Linux (experimental)

Extract the x86_64 TAR.GZ, open a terminal in the extracted directory and run:

```sh
./keyjitsu
./keyjitsu list
```

A graphical desktop and the usual HID/desktop runtime libraries are required. If the Voyager is visible to the OS but not to Keyjitsu, check USB/hidraw permissions and your distribution's udev rules. Do not run the GUI as root to work around device permissions.

### Windows (experimental)

Extract the x86_64 ZIP and run `keyjitsu.exe`. To list devices from PowerShell:

```powershell
.\keyjitsu.exe list
```

The Windows package is a portable, unsigned executable, not an installer.

### Platform limitations

macOS is the primary hardware-tested platform. Linux and Windows installation and compilation are tested in CI, but live USB access, flashing and desktop integration still need hardware validation. Their minimap uses the current display. Keyboard Guard, Autolayer, launch-at-login controls and automatic installation of updates are macOS-specific. Other architectures and keyboards are not officially supported.

## Firmware setup

Firmware is the software that runs on your keyboard. To apply permanent layout changes, Keyjitsu builds a new firmware file using QMK and then flashes it onto the Voyager. Viewing layouts, collecting heatmap data and using live RGB do not require the QMK tools.

Choose **Set up Keyjitsu** on first launch or **Settings → Firmware build → Set up build environment** later. You can also choose **Continue with limited functionality** and set up the firmware tools when you need them.

On Apple Silicon macOS and x86_64 Linux, Keyjitsu installs the required Voyager sources, QMK/Python tools and ARM compiler privately when they are missing. An existing working QMK setup is reused. GNU make is required; on macOS, install Apple Command Line Tools if the app prompts you. A clean setup downloads about 250–300 MB and uses about 1.5 GB of disk space.

On Windows, install the official [QMK MSYS](https://msys.qmk.fm/) package once, then select **Recheck** and **Set up build environment**. No separate QMK setup command is needed.

You can cancel and retry setup. If your managed environment needs to be reinstalled, expand **Build environment details** and select **Repair managed environment**. Previous copies are retained, so repair requires additional free disk space. Setup verifies the tools by compiling firmware; it does not flash the keyboard.

See [managed QMK setup](QMK_MANAGED.md) for technical details, or the [macOS QMK guide](QMK_MACOS.md) if you prefer a manually managed installation.

## Firmware and Oryx

[Oryx](https://configure.zsa.io) is ZSA's web layout editor. Keyjitsu reads the Oryx layout identified by the connected keyboard and keeps its own changes locally. It does not write changes back to Oryx.

Keyjitsu downloads and caches the generated Oryx source, applies staged edits, generates tap dances where needed, compiles the firmware and uses [zapp](https://github.com/zsa/zapp) to flash it. Use **Build & flash** only when you are ready to replace the keyboard's firmware. Press the Voyager reset button when prompted and keep it connected during flashing.

Use either Oryx or Keyjitsu as your primary layout editor. Flashing from Oryx overwrites Keyjitsu-only changes. Export a backup before switching between workflows.

### Device state and recovery

Stock Oryx firmware reports a layout/revision identity over raw HID, not the complete compiled keymap. Keyjitsu uses that identity to fetch the matching Oryx layout. Firmware built by Keyjitsu carries a state identifier that matches a locally saved firmware-state record, used to reconstruct Keyjitsu-authored changes. An offline layout or saved profile is not proof of what is currently on the keyboard.

If Keyjitsu reports **Firmware state missing** after reinstalling the app or moving to another computer, open **Settings → Firmware build → Restore firmware state…** and select a trusted matching backup ZIP or firmware-state JSON file. Keyjitsu restores only that matching state, not the rest of the backup, and does not flash the keyboard. Builds remain blocked if the firmware state cannot be identified safely.

See [the state model](STATE_MODEL.md) for the developer-facing distinction between device state, cached layouts and pending edits.

## Privacy and storage

Keyjitsu requires no account and does not collect telemetry. It uses the Oryx API to fetch layouts and generated firmware source, and GitHub to check releases and download updates with your permission. Firmware setup downloads pinned source archives and build tools from GitHub, Arm and Python package distribution services.

Settings, profiles, heatmaps, cached layouts and firmware-state records live in the platform's user data directory (on macOS, `~/Library/Application Support/keyjitsu/`). Recovery records are also stored under `~/.keyjitsu/firmware-states`. The managed build environment is separate, under `~/.keyjitsu-qmk/v1` (under the user profile on Windows).

### Backups

Export or restore a portable ZIP backup from Settings. The backup includes settings, layouts, profiles, statistics and firmware-state records; conflicting local files are preserved. Unrelated logs and signing material are excluded. Keep a backup before reinstalling Keyjitsu, switching computers or changing firmware through Oryx.

### Diagnostics

Expand **Diagnostics** in Settings → Application and choose **Open logs**. Keyjitsu records connection and firmware-operation status, compiler/setup output and update results, not key presses or typed text. Three rotating JSON Lines files use up to 3 MiB in total. Logs are not uploaded or included in portable backups. URLs and home directory paths are redacted on a best-effort basis; compiler errors may still include source snippets or other local paths. Review logs before sharing them.

### Keyboard Guard (macOS)

Keyboard Guard uses `hidutil` to disable the built-in keyboard while a ZSA board is connected. It restores the built-in keyboard on disconnect, quit or reboot and releases it around the lock screen. Some Macs expose separate HID paths that can bypass the remap. Run the **Guard test** in Settings before relying on it; do not rely on the guard alone.

## CLI

| Command | Description |
| --- | --- |
| `keyjitsu list` | List connected Voyager keyboards |
| `keyjitsu status` | Show connection, firmware/protocol and active layer |
| `keyjitsu live` | Terminal live view |
| `keyjitsu layout` | Display the layout; supports `--layer N`, `--json`, `--url`, `--refresh` |
| `keyjitsu watch` | Stream key and layer events; supports `--json` |
| `keyjitsu heatmap show` | Show usage statistics |
| `keyjitsu layer set N` | Activate a layer |
| `keyjitsu rgb set` | Set per-key RGB |
| `keyjitsu setup-qmk` | Prepare or reuse the build environment; use `--repair` to reinstall managed components |
| `keyjitsu build-local` | Build firmware locally |
| `keyjitsu flash <file-or-url>` | Flash a firmware file or Oryx URL |
| `keyjitsu guard` | Disable the built-in Mac keyboard while a ZSA board is connected |

Use `keyjitsu --help` or `keyjitsu <command> --help` for arguments and options. Use `--serial <substring>` to select a keyboard if several are attached.

## Uninstall

Quit Keyjitsu and remove the app or extracted executable. If you enabled launch at login on macOS, disable it in Settings first.

To remove your data as well, export a backup first, then remove the platform's Keyjitsu user data directory (on macOS, `~/Library/Application Support/keyjitsu/`). The managed build environment can be removed separately if you no longer need local compilation. Keep your firmware-state recovery records under `~/.keyjitsu` and your backups if you want to use an existing Keyjitsu-built layout again.

## Getting help

For a bug report, include the app version, operating system, whether your Voyager uses Oryx or Keyjitsu firmware, steps to reproduce and the relevant diagnostic output or screenshots. See [Contributing](../CONTRIBUTING.md), [Issues](https://github.com/martinezooo/keyjitsu/issues) and [Discussions](https://github.com/martinezooo/keyjitsu/discussions).
