# Security

## Reporting a vulnerability

Please do not open a public issue for security problems. Use GitHub's private
reporting instead: open the repository's **Security** tab and choose
**Report a vulnerability**. You will get a reply there.

## What Keyjitsu accesses

- The Voyager over USB raw HID, for layout identity, key/layer events, lighting and firmware flashing when requested.
- The Mac's built-in keyboard, only with Keyboard Guard enabled, through the system `hidutil` tool (no root or kernel extension).
- The Oryx API for layouts and generated firmware source, GitHub for release metadata and pinned QMK source archives, and official Arm and Python distribution services for missing build tools. Firmware setup requires an explicit action.
- With confirmation, the macOS updater downloads signed releases from GitHub. It verifies the SHA-256 digest, expected Developer ID and Team ID, bundle ID and Apple notarization before installation. It replaces only the app bundle, not user data.
- The platform's user data directory, the managed build environment under `~/.keyjitsu-qmk/v1`, firmware-state recovery records under `~/.keyjitsu`, temporary staging files and, if enabled on macOS, a LaunchAgent in `~/Library/LaunchAgents/`.

There is no telemetry. Heatmaps store usage statistics locally. Diagnostic logs contain operational status and compiler/setup output, not key presses or typed text. They remain local, rotate at a total size of up to 3 MiB and are excluded from portable backups. Review logs before sharing; automatic redaction cannot guarantee removal of every sensitive detail.

See the [user guide](docs/USER_GUIDE.md#privacy-and-storage) for storage, backups and diagnostics.

## Supported versions

Security fixes are developed on the default branch and released with the latest beta. Older releases are not maintained.
