# rbxlx-to-rojo

A one-time converter that turns Roblox place and model files into [Rojo](https://rojo.space/) projects.

## Supported input formats

- `.rbxl` and `.rbxm`: Roblox binary place and model files.
- `.rbxlx` and `.rbxmx`: Roblox XML place and model files.

## Download

The CI workflow builds binaries for Windows, macOS, and Linux. Open the repository's **Actions** tab, select the latest successful **CI** run, and download the matching `rbxlx-to-rojo-*` artifact. GitHub provides each artifact as a ZIP archive.

## Usage

Launch the application and select a file and output folder, or run it from a terminal:

```sh
rbxlx-to-rojo <input-file> <output-folder>
```

Both arguments are optional. If omitted, native file dialogs are shown. The generated project is placed in a subfolder named after the input file. A `rbxlx-to-rojo.log` file is written to the selected output folder.

## Build from source

Requires Rust 1.92 or newer. Linux builds use the GTK3 file-dialog backend and require GTK3 development files and `pkg-config` (for example, `libgtk-3-dev` on Ubuntu).

```sh
cargo build --release --all-features
cargo test --all-features
```

To use the converter library without native file-dialog dependencies, disable default features:

```toml
rbxlx-to-rojo = { git = "https://github.com/PotatoSheesh94/rbxlx-or-rbxl-file-to-rojo", default-features = false }
```

## Roblox compatibility

The converter uses `rbx-dom` for Roblox file decoding and the bundled Roblox reflection database (currently Roblox API metadata build 741). The parser crates are pinned together to upstream revision [`3cc6d4b`](https://github.com/rojo-rbx/rbx-dom/commit/3cc6d4bbd5adf27eb9d508741878248873bff2c7), which adds `AssetContentMap` support for Expanded Terrain in both binary and XML formats. Inline map entries are preserved; Roblox's XML format has no representation for bundle-only asset references, so those cannot be written to XML. A regression test covers XML decoding and a binary encode/decode round trip of `Terrain.VoxelGridAssetContentMap`.

Roblox place/model files are processed locally. No Roblox authentication keys, cookies, or Open Cloud API access are required. The asset-preservation regression fixture verifies that modern `Content` values survive export into standalone binary models and can be decoded again without losing their URIs. It covers `MeshPart.MeshContent`, `MeshPart.TextureContent`, `Decal.TextureContent`, `ParticleEmitter.TextureContent`, and `Animation.AnimationContent`.

The regression suite also exercises binary serialization and decoding using the same representative hierarchy fixtures as the XML tests, then compares the generated conversion output. The pinned Rojo 7.7.1 CI integration automatically converts and builds every checked-in `test-files/*/source.rbxmx` fixture. This includes a nested Tool fixture with a Handle, Attachment, client/server scripts, nested ModuleScripts, and a script-bearing Model. It also includes a GUI and StarterPlayer hierarchy fixture covering nested ScreenGuis, Frames, TextLabels, TextButtons, UI layout components, SurfaceGuis, BillboardGuis, StarterPlayerScripts, and StarterCharacterScripts. CI checks the generated script and metadata paths explicitly and builds the resulting project with Rojo. These generated binary round trips are format-coverage tests, not a substitute for testing a collection of independently captured Roblox binary files. The same CI job also downloads a pinned set of independently captured `.rbxm` and `.rbxl` fixtures from the MIT-licensed [rojo-rbx/rbx-test-files](https://github.com/rojo-rbx/rbx-test-files) corpus, converts each through the CLI, and builds each generated project with Rojo 7.7.1. The seven files include asset-bearing models for mixed Content values, ImageLabel content, and ParticleEmitter textures. The two-ParticleEmitter fixture also covers duplicate-named sibling instances. Because Rojo project tree keys must be unique, the converter groups duplicate-named siblings into a Folder-backed model while preserving the original instance names and contents. The same behavior is applied to duplicate children inside StarterPlayer, whose project-tree structure is assembled through a separate conversion path. A dedicated fixture with duplicate StarterPlayerScripts containers is converted and built by Rojo in CI. The external corpus revision is pinned so fixture updates are deliberate and reproducible.

### Parser limitations and untrusted files

Only convert Roblox files from sources you trust. The pinned upstream `rbx-dom` versions used for binary parsing (`rbx_binary 3.0.1`) and attribute decoding (`rbx_types 3.1.0`) have open reports describing potentially excessive memory allocation for specially crafted input ([binary parser report #670](https://github.com/rojo-rbx/rbx-dom/issues/670), [attribute parser report #671](https://github.com/rojo-rbx/rbx-dom/issues/671)). These are not published security advisories, and this project has not independently reproduced the reports.

The upstream maintainers have stated in #670 that `rbx-dom` is not intended to be a security-hardened parser for maliciously crafted files. They also noted that adding strict allocation limits could require changing the current pre-allocation strategy and may have performance costs. Issue #671 has no maintainer response at the time of this documentation update. This project does not claim to resolve either report. Treat conversion of untrusted files as unsupported.

## Conversion scope

The converter exports script source as Lua files and non-script-only instance branches as standalone Roblox model files. Binary `.rbxm` output is preferred, with XML `.rbxmx` as a fallback when binary serialization cannot represent a branch. Top-level model files are explicitly mounted in `default.project.json`, while nested model files are placed inside their parent source folders.

For instances represented by Rojo project and meta files, properties are preserved using Rojo's native Variant representation when their types are supported by the Rojo v7 project format. The exporter uses an explicit allowlist so newly added rbx-dom Variant types are not accidentally written as invalid Rojo properties. Roblox attributes are exported as the explicit `Attributes` property, matching Rojo's documented attribute format. CollectionService tags are also preserved through Rojo's explicit `Tags` property format. Instance references that cross separately exported model files are remapped through Rojo's `Rojo_Id` and `Rojo_Target_<Property>` attributes. This reference-linking format requires Rojo 7.5 or newer. Attribute value types outside Rojo's documented supported set are omitted individually so they do not invalidate the entire generated project. Standalone model files retain their serialized instance subtrees and supported embedded assets. This allows non-script content such as Parts, GUI objects, meshes, textures, and terrain to remain in the generated project when the Roblox serializers support it.

Script instances with descendants are represented as folders containing an `init.lua`, `init.server.lua`, or `init.client.lua` file, so their non-script children remain parented correctly. Mounted script-bearing folders take their class from `init.meta.json` or the init script itself. The project tree does not duplicate `$className` for these paths because Rojo rejects conflicting class declarations.

Some limitations remain:
- Empty Roblox services are omitted.
- Only property Variant types supported by Rojo's project format are exported. URI-backed modern `Content` properties are converted to Rojo's documented string representation. Empty and object-backed `Content` values, legacy `ContentId` variants, optional coordinate frames, and security capability metadata are omitted when they cannot be represented safely. Supported Roblox attribute values are preserved through Rojo's explicit `Attributes` property format in project and meta files. Unsupported attribute value types are omitted individually.
- Raw object-reference properties are replaced with Rojo's cross-file reference attributes. Shared strings and asset content maps are still omitted from meta files.
- References to the DataModel root or instances omitted from the exported tree cannot be remapped.
- A subtree that cannot be encoded by either the binary or XML serializer is skipped with a warning.

The converter writes omission warnings to its log when a property or individual attribute cannot be represented in Rojo's project format. These warnings include the affected instance and property name so you can identify data that needs manual review. Properties that are remapped through Rojo's cross-file reference attributes are not reported as omissions.

This is not a perfect round-trip replacement for Roblox Studio. Inspect the generated project and compare it with the original place or model before using it.

## License

MPL-2.0. See [LICENSE.md](LICENSE.md).
