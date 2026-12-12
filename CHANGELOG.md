# Changelog

## Unreleased

- Pin all related `rbx-dom` crates to one upstream revision with `AssetContentMap` support, including Expanded Terrain binary/XML parsing.
- Add an Expanded Terrain regression test covering XML decoding and binary round-trip preservation.
- Reject unsafe generated paths so instance names cannot write files outside the Rojo project directory.
- Add regression tests for relative-path validation.
- Ensure top-level folders in exported Roblox models are included in the Rojo project tree, with regression fixtures for nested script hierarchies.
- Make Linux GTK dependency installation resilient to unavailable optional Microsoft package mirrors.
- Document unresolved upstream reports of potentially excessive memory allocation in binary and attribute parsing, and advise against converting untrusted files until they are resolved or clarified.

## 1.1.0

- Updated Roblox DOM, binary, XML, and reflection dependencies to current released crates.
- Replaced the unmaintained native-dialog dependency with `rfd`.
- Updated the command-line application for modern Rust and improved file-extension handling and diagnostics.
- Updated release builds, CI actions, caching, formatting checks, tests, and Clippy.
- Optimized release binaries with thin LTO, one codegen unit, and symbol stripping.
