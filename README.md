# 3D Viewer

A desktop 3D-model viewer for Windows, built with eframe/egui and a custom
wgpu renderer: PBR shading with up to three shadow-casting lights, animated
ground disc with grid overlay, HDR post-processing (ACES tonemap, exposure,
contrast, bloom), wireframe overlay, orbit / pan / dolly camera, and glTF
animation playback with a scrubbing timeline. In the style of the original
Microsoft 3D Viewer.

## Features

- **Renderer** — PBR metallic/roughness shading, 9 verbatim lighting themes
  with per-light color/intensity controls, 512px PCF shadow maps, ACES
  tonemap with exposure/contrast, half-resolution bloom, density-aware
  wireframe, calibrated radial-gradient background and ground disc.
- **Formats** — GLB, GLTF, OBJ (+MTL), STL (binary + ASCII), PLY (ASCII +
  binary), 3MF, binary FBX, NIF, and Maya ASCII (.ma).
- **Animation** — glTF keyframe playback (Linear / Step / CubicSpline) with
  a play/pause/scrub/speed bar.

## Supported formats

| Format | Notes |
| --- | --- |
| GLB / GLTF | Full hierarchy, PBR materials, animations |
| OBJ (+ MTL) | Diffuse color/texture; shininess mapped to roughness |
| STL | Binary and ASCII dialects (auto-detected) |
| PLY | ASCII and little-endian binary; vertex colors tint the material |
| 3MF | ZIP/XML package; materials and multi-object builds |
| FBX | Binary 7.4/7.5 only (via [fbxcel-dom]); ASCII and ≤ 6.0 rejected with a friendly error |
| NIF | All Gamebryo/NetImmerse versions (Morrowind → Starfield) via ByroRedux |
| MA | Maya ASCII scenes via [maya-mel]; mesh geometry (`.vt`/`.ed`/polyFaces) + transforms, UVs; Maya Binary (`.mb`) is not supported |

## File Explorer previews (Windows x64)

Install the MSI, close the viewer and choose **Large icons** in Explorer.
The installer registers `viewer_thumbnail.dll` for vacant machine-wide
thumbnail slots for GLB, glTF, OBJ, STL, PLY, 3MF, FBX, NIF and MA. Other
handlers and per-user overrides can take precedence. The standalone EXE
doesn't install the provider. Changing the default app is unnecessary.

**Edit → Preferences → Show model previews in File Explorer** controls this
provider for your Windows account (on by default). Windows caches thumbnails,
so an existing preview can remain after disabling or uninstalling. Try a new
file name and check that Explorer allows thumbnails. The viewer does not
clear the Windows cache.

Windows runs the provider in an isolated host. It renders geometry from the
supplied stream with neutral lighting, without fetching external resources.
Models requiring separate geometry (such as a glTF with a separate `.bin`)
may show only an icon. FBX previews cover a static binary mesh subset;
animation, skinning and scene transforms may differ from the viewer.
Corrupt files, inputs over 64 MiB and models exceeding parser or rendering
budgets (including triangle count and pixel work) fall back to an icon.

## Build and run

```sh
cargo run -p viewer-app
```

Requires rustc >= 1.95 (eframe 0.36); `rust-toolchain.toml` pins `stable` so a
fresh clone resolves a compatible toolchain automatically.

Release builds are standalone: static CRT, stripped, no runtime dependencies
(see `.cargo/config.toml`).

```sh
cargo build --release -p viewer-app
```

For the x64 MSI, run `.\installer\build.ps1` with WiX 3.14 on PATH or
pass `-WixBin <portable-tools-directory>`. This builds both release binaries.
Use `.\tools\test-thumbnails.ps1 -Msi <path>` for read-only MSI checks and
`.\tools\test-thumbnails.ps1 -Dll .\target\release\viewer_thumbnail.dll`
for direct COM tests using a private temporary hive. See `tools/test-thumbnail-install.ps1`
for the elevated, disposable-VM-only install and Explorer checks.
In separate clean VMs, test `-DisposableVM -Msi <new>` alone, with
`-Previous <0.1.0-msi>`, and with `-Previous <0.1.1-msi> -PreviousHasProvider`.
The last case replaces one handler before upgrading and checks that the
installer preserves it while retaining the viewer's other handlers.

## Tests

Optional model diagnostics use `Bee.glb`, `plant_small.ma` and
`plant_small.fbx` in `local-models/` at the repository root. This directory
is ignored by Git. The regular test suite runs without those files.

```sh
cargo test --workspace
```

Loader tests build synthetic format fixtures in-memory (including a
hand-assembled Skyrim-SE NIF and a Morrowind 4.0.0.2 NIF), so no external
game assets are needed.

### Calibration harness

Headless GPU calibration suite (renders reference scenes offscreen and checks
the encoded output); excluded from the default test run:

```sh
cargo test -p viewer-render --release -- --ignored --nocapture
```

## Credits

This project stands on these libraries (direct dependencies):

- [eframe](https://github.com/emilk/egui) / [egui](https://github.com/emilk/egui) (MIT OR Apache-2.0) — GUI framework
- [wgpu](https://github.com/gfx-rs/wgpu) (MIT OR Apache-2.0) — GPU abstraction, used via the `egui-wgpu` re-export
- [glam](https://github.com/bitshifter/glam-rs) (MIT OR Apache-2.0) — vectors, matrices, quaternions
- [gltf](https://github.com/gltf-rs/gltf) (MIT OR Apache-2.0) — GLB/glTF parsing
- [tobj](https://github.com/Twinklebear/tobj) (MIT) — OBJ + MTL parsing
- [image](https://github.com/image-rs/image) (MIT OR Apache-2.0) — texture decoding
- [zip](https://github.com/zip-rs/zip2) (MIT) — 3MF container unpacking
- [quick-xml](https://github.com/tafia/quick-xml) (MIT) — 3MF XML parsing
- [fbxcel-dom](https://github.com/lo48576/fbxcel-dom) (MIT OR Apache-2.0) — binary FBX parsing
- [byroredux-nif](https://github.com/matiaszanolli/ByroRedux) (license: see repository) — NIF parsing, all Gamebryo versions
- [maya-mel](https://github.com/yamahigashi/MayaMelParser) (MIT) — MEL parsing for Maya ASCII (.ma) scenes
- [rfd](https://github.com/PolyMeilex/rfd) (MIT) — native file dialogs
- [thiserror](https://github.com/dtolnay/thiserror) (MIT OR Apache-2.0) — error types
- [bytemuck](https://github.com/Lokathor/bytemuck) (Zlib OR Apache-2.0 OR MIT) — zero-copy GPU buffer casting
- [pollster](https://github.com/zesterer/pollster) (Apache-2.0/MIT) — blocking on GPU futures
- [winreg](https://github.com/gentoo90/winreg) (MIT) — registry access for file associations
- [winresource](https://github.com/byron/winresource) (MIT) — build-time exe icon and version resources

## License

This project is licensed under the
[Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0.txt).
