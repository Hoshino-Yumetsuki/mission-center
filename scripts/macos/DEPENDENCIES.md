# macOS build dependencies

For a release, install the `.app` from the DMG. No Homebrew packages are needed at runtime.
For development and packaging, see [the macOS build instructions](../../BUILD.md#macos).

| Build machine packages | Purpose |
|---|---|
| Xcode Command Line Tools, Rust | Native builds, Mach-O tools and code signing |
| `gtk4`, `libadwaita`, `glib`, `gettext` | UI, GSettings and localization |
| `blueprint-compiler`, `pkg-config`, `protobuf` | Compile UI files, find libraries and generate Magpie bindings |
| `gdk-pixbuf`, `librsvg` | Image decoders and SVG rendering |
| `adwaita-icon-theme`, `hicolor-icon-theme`, `shared-mime-info` | Icons and MIME data for the bundle |
| `cmake` (3.20+), `create-dmg` | Relocate libraries and create the disk image |

`package.sh` stages the Rust executables in `Contents/MacOS` and GTK data in
`Contents/Resources`. CMake's `BundleUtilities` follows the dependencies of both
executables and the dynamically loaded Pixbuf plugins, placing non-system libraries
in `Contents/Frameworks`. Library references and the Pixbuf cache use
`@executable_path` so moving the app does not require rewriting signed files.

The package includes license notices supplied by the Homebrew kegs. Before public
redistribution, review the licenses and provide corresponding source as required.
