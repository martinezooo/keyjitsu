# Contributing to Keyjitsu

Bug reports, hardware testing and patches are welcome.

## Report an issue

Include the Keyjitsu version, OS and architecture, Voyager firmware revision if relevant, steps to reproduce, and the expected and actual behavior. For device or firmware issues, describe whether the keyboard is using Oryx firmware or a Keyjitsu-built layout. Remove personal data, tokens and sensitive paths from any logs.

Use [Discussions](https://github.com/martinezooo/keyjitsu/discussions) for questions and ideas. Report security issues privately as described in [SECURITY.md](SECURITY.md).

## Development

Clone the repository and install stable Rust. See the [README](README.md) for Linux build dependencies and the [QMK guide](docs/QMK_MACOS.md) for macOS firmware tooling.

```sh
cargo build --locked
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

Open a focused pull request with a short explanation of the change and how it was tested. Keep dependency updates separate from unrelated refactors. For changes to device I/O, firmware generation or flashing, indicate which operating systems and hardware were tested. CI compilation is not a substitute for testing on a physical Voyager.

## Platform support

Apple Silicon macOS is the primary tested platform. Linux and Windows x86_64 builds are experimental; reports from those platforms are particularly useful.
