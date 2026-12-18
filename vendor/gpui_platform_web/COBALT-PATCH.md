# gpui_platform_web 0.3.0, patched for Cobalt

gpui-kit 1.0.0 needs this crate (it is gpui's browser platform, compiled only for wasm). It pins
`unicode-properties = "=0.1.3"`, while egui 0.37 (`epaint`) needs `^0.1.4`; Cargo allows one
0.1.x in a lockfile, so the egui and GPUI front ends could not share the workspace.

The only change: `Cargo.toml` asks for `unicode-properties = "0.1.3"` (any 0.1.x from 0.1.3).
Nothing here is compiled on Windows, Linux or macOS. Remove the patch when the egui app is
retired (Slate 6 step H) or when gpui relaxes the pin.
