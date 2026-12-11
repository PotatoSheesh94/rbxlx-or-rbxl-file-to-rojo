# Changelog

## 1.1.0

- Updated Roblox DOM, binary, XML, and reflection dependencies to current released crates.
- Replaced the unmaintained native-dialog dependency with `rfd`.
- Updated the command-line application for modern Rust and improved file-extension handling and diagnostics.
- Updated release builds, CI actions, caching, formatting checks, tests, and Clippy.
- Optimized release binaries with thin LTO, one codegen unit, and symbol stripping.
