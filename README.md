# rbxlx-to-rojo

A one-time converter that turns Roblox place and model files into [Rojo](https://rojo.space/) projects.

## Supported input formats

- `.rbxl` and `.rbxm`: Roblox binary place and model files.
- `.rbxlx` and `.rbxmx`: Roblox XML place and model files.

## Usage

Download a release build for your operating system, then either launch the application and select a file and output folder, or run it from a terminal:

```sh
rbxlx-to-rojo <input-file> <output-folder>
```

Both arguments are optional. If omitted, native file dialogs are shown. The generated project is placed in a subfolder named after the input file. A `rbxlx-to-rojo.log` file is written to the selected output folder.

## Build from source

Requires a current stable Rust toolchain.

```sh
cargo build --release --all-features
cargo test --all-features
```

To use the converter library without native file-dialog dependencies, disable default features:

```toml
rbxlx-to-rojo = { git = "https://github.com/PotatoSheesh94/rbxlx-or-rbxl-file-to-rojo", default-features = false }
```

The converter uses the current `rbx-dom` crates for Roblox file decoding and reflection metadata. Roblox place/model files are not Roblox web APIs, so no Roblox authentication keys or cookies are required.

## License

MPL-2.0. See [LICENSE.md](LICENSE.md).
