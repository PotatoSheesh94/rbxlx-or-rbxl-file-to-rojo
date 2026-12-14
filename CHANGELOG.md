# Changelog

## Unreleased

- Pin all related `rbx-dom` crates to one upstream revision with `AssetContentMap` support, including Expanded Terrain binary/XML parsing.
- Add an Expanded Terrain regression test covering XML decoding and binary round-trip preservation.
- Reject unsafe generated paths so instance names cannot write files outside the Rojo project directory.
- Add regression tests for relative-path validation.
- Ensure top-level folders in exported Roblox models are included in the Rojo project tree, with regression fixtures for nested script hierarchies.
- Make Linux GTK dependency installation resilient to unavailable optional Microsoft package mirrors.
- Preserve Rojo v7-supported Roblox instance properties in project tree and meta files using an explicit Variant allowlist, with regression coverage for folder and script properties. Unsupported or unmapped Variant types are omitted rather than generating invalid project data.
- Convert URI-backed modern Roblox `Content` properties into Rojo's documented string representation, omit unrepresentable object/empty content and legacy `ContentId` values, and add regression coverage.
- Add a pinned Rojo 7.7.1 integration job that converts representative checked-in Roblox fixtures and verifies each generated project with `rojo build`.
- Prevent duplicate class declarations between Rojo project trees and script-folder `init.meta.json` files, which caused real Tool and Script projects to fail `rojo build`.
- Preserve Rojo-supported Roblox instance attributes through the explicit `Attributes` property format, filtering unsupported attribute types individually. Regression coverage includes Bool, String, Float64, Vector3, and unsupported Int32 values.
- Preserve CollectionService tags through Rojo's explicit `Tags` property format, with regression coverage for multiple tags.
- Remap object references across separately exported model files using Rojo 7.5+'s `Rojo_Id` and `Rojo_Target_<Property>` attribute convention, with a cross-service regression fixture.
- Export non-script-only instance subtrees as standalone binary Roblox models, falling back to XML models when needed. Mount top-level model files in the Rojo project tree and add regression coverage for complete nested subtree preservation.
- Represent script instances with descendants as folders containing init scripts, keeping non-script child models under the correct parent and mounting top-level script containers in the Rojo tree.
- Document upstream parser allocation reports and the upstream maintainers' position that the parser is not intended to be hardened against malicious input.
- Emit actionable warnings for omitted unsupported Roblox properties and attribute values, including the affected instance and property name.
- Make the Rojo 7.7.1 integration job automatically build every checked-in XML fixture, so newly added compatibility cases are tested without editing the workflow.
- Add a complex Tool hierarchy fixture covering a Handle, Attachment, nested client/server script folders, ModuleScripts, and a script-bearing Model. Verify XML/binary conversion parity and build the generated project with Rojo 7.7.1.

## 1.1.0

- Updated Roblox DOM, binary, XML, and reflection dependencies to current released crates.
- Replaced the unmaintained native-dialog dependency with `rfd`.
- Updated the command-line application for modern Rust and improved file-extension handling and diagnostics.
- Updated release builds, CI actions, caching, formatting checks, tests, and Clippy.
- Optimized release binaries with thin LTO, one codegen unit, and symbol stripping.
