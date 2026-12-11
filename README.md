# rbxlx-to-rojo

A one-time converter that turns Roblox place and model files into [Rojo](https://rojo.space/) projects.

## Supported input formats

- `.rbxl` and `.rbxm`: Roblox binary place and model files.
- `.rbxlx` and `.rbxmx`: Roblox XML place and model files.

## Download

The CI workflow builds binaries for Windows, macOS, and Linux. Open the repository's **Actions** tab, select the latest successful **CI** run, and download the matching `rbxlx-to-rojo-*` artifact.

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

The converter uses `rbx-dom` for Roblox file decoding and the bundled Roblox reflection database (currently Roblox API metadata build 741). Roblox place/model files are processed locally. No Roblox authentication keys, cookies, or Open Cloud API access are required.

**Known format limitation:** the currently pinned published `rbx-dom` 3.0.1 serializers do not yet support `AssetContentMap`, which is used by Expanded Terrain. Upstream support has been implemented but is not part of a published crate release yet. Files that contain this property may fail to decode correctly. The dependency will be updated when upstream publishes a compatible release that can be pinned and tested.

## License

MPL-2.0. See [LICENSE.md](LICENSE.md).
