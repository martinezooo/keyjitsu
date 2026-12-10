# Contributing to Keyjitsu

Bug reports, hardware testing and patches are welcome.

## Report an issue

Include the Keyjitsu version, OS and architecture, Voyager firmware revision if relevant, steps to reproduce, and the expected and actual behavior. For device or firmware issues, describe whether the keyboard is using Oryx firmware or a Keyjitsu-built layout. Open local diagnostic logs in Settings → Application → Diagnostics. Review them and remove personal data, tokens and sensitive paths before sharing.

Use [Discussions](https://github.com/martinezooo/keyjitsu/discussions) for questions and ideas. Report security issues privately as described in [SECURITY.md](SECURITY.md).

## Development

Keyjitsu uses Rust, egui/eframe, ratatui, hidapi and zapp-core. Install [stable Rust](https://rustup.rs). On Debian/Ubuntu, install the build dependencies:

```sh
sudo apt-get install libudev-dev libxkbcommon-dev libwayland-dev
```

Clone and build:

```sh
git clone https://github.com/martinezooo/keyjitsu.git
cd keyjitsu
cargo build --release --locked
```

Run the binary from `target/release/` (`keyjitsu.exe` on Windows) without arguments to launch the GUI. To build and install a local macOS app bundle, run `scripts/bundle.sh --install`. Local bundles are not notarized release builds.

See the [managed QMK guide](docs/QMK_MANAGED.md) for firmware tooling, the [macOS guide](docs/QMK_MACOS.md) for manual setup and the [state model](docs/STATE_MODEL.md) before changing firmware or layout-state handling.

Before submitting a pull request:

```sh
cargo build --locked
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

Open a focused pull request with a short explanation of the change and how it was tested. Keep dependency updates separate from unrelated refactors. For changes to device I/O, firmware generation or flashing, indicate which operating systems and hardware were tested. CI compilation is not a substitute for testing on a physical Voyager.

## Platform support

Apple Silicon macOS is the primary tested platform. Linux and Windows x86_64 builds are experimental; reports from those platforms are particularly useful.
