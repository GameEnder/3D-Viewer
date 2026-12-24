# Explorer Thumbnails Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Identify models in Explorer without opening 3D Viewer.

**Architecture:** Windows hosts a stream-based thumbnail provider in its isolated COM surrogate. A CPU renderer uses viewer-scene geometry to avoid starting a GPU device per thumbnail. The MSI registers the provider; Preferences controls a per-user opt-out.

**Tech Stack:** Rust, glam, windows-rs, Win32 COM/GDI, egui, WiX v3.

**Spec:** [Approved design](../specs/2026-12-23-explorer-thumbnails-design.md)

## Global Constraints

- Windows x64; GLB, glTF, OBJ, STL, PLY, 3MF, FBX, NIF and MA.
- Transparent background, neutral lighting, centered angled view, normal icon on failure.
- Use Windows caching; preserve open commands, other providers and COM isolation.

## Review Focus

- Instanced and translated meshes must fit in frame.
- Empty or invalid geometry must fall back safely.
- Oversized streams must stop before allocating the full input.
- Models referencing other files must never trigger arbitrary network reads.
- Disabling or uninstalling must preserve competing registrations.

---

### Task 1: Render a scene

**Files:** `Cargo.toml`, `Cargo.lock`, `crates/viewer-thumbnail/{Cargo.toml,src/lib.rs,src/render.rs}`. Put tests beside the implementation.

**Interface:** `render(scene: &viewer_scene::Scene, size: u32) -> Option<Vec<u8>>` returns top-down premultiplied BGRA.

- [ ] Add the workspace crate and a two-instance fixture. Assert `assert!(left_visible && right_visible && border_transparent)` and `assert!(render(&empty, 128).is_none())`. Repeat with invalid indices and nonfinite positions.
- [ ] Run `cargo test -p viewer-thumbnail render` and confirm missing renderer.
- [ ] Implement world transforms, projected bounds with 5% margins, depth-tested triangles and two-sided diffuse shading. Cap at 512 pixels per side and 2 million transformed triangles. Reject blank results.
- [ ] Repeat tests; require all pass.
- [ ] Commit the crate and workspace manifests by path when Git identity is available.

### Task 2: Serve Windows thumbnail requests

**Files:** `crates/viewer-thumbnail/{Cargo.toml,src/lib.rs,src/provider.rs,src/input.rs}`, `crates/viewer-scene/src/loaders/{mod.rs,gltf_loader.rs,obj_loader.rs}`. Test in-module and in `tools/test-thumbnails.ps1`.

**Interfaces:** `load_preview(ext: &str, bytes: &[u8]) -> Result<Scene, LoadError>` in viewer-scene; `IInitializeWithStream` and `IThumbnailProvider` in the x64 cdylib.

- [ ] Test valid in-memory files for all nine extensions, corrupt files and external URI references. Assert `assert!(read_bounded(oversized).is_err())` for inputs above 64 MiB. Check a self-contained GLB returns a 128×128 bitmap with `WTSAT_ARGB`.
- [ ] Run `cargo test -p viewer-thumbnail -p viewer-scene` to confirm missing preview interfaces.
- [ ] Implement bounded stream reads, extension detection from stream name and content detection for unnamed streams. Adapt each format loader in `crates/viewer-scene/src/loaders/` to consume isolated input. Block external resources before resolution; use geometry without optional textures, fall back for missing required buffers. Keep ordinary viewer loading unchanged.
- [ ] Export `DllGetClassObject` and `DllCanUnloadNow`; implement class factory, single initialization, COM lifetimes, panic/error handling, and GDI bitmap ownership. Pass rendered pixels to a top-down 32-bit DIB.
- [ ] Repeat tests and run `cargo build -p viewer-thumbnail`; check DLL exports and exercise COM with file streams using `tools/test-thumbnails.ps1`.
- [ ] Commit provider, loader changes and tests by path.

### Task 3: Installation and Preferences

**Files:** `installer/{build.ps1,viewer.wxs}`, `crates/viewer-app/src/{main.rs,panels.rs,thumbnails.rs}`, `crates/viewer-thumbnail/src/provider.rs`, `tools/test-thumbnails.ps1`, `README.md`.

**Interfaces:** `enabled() -> bool`, `set_enabled(bool) -> std::io::Result<()>` in app `thumbnails.rs`. Share `HKCU\Software\3DViewer.Rust\ThumbnailsEnabled` DWORD with provider (default 1).

- [ ] In a disposable Windows profile seed a competing handler, assert `$after -eq $before` after installation and removal. Test fresh files with previews enabled and disabled, and verify unchanged file associations.
- [ ] Run `tools/test-thumbnails.ps1` against the original installer; confirm missing handler.
- [ ] Build and package the DLL with the viewer. Register its CLSID and thumbnail handler under vacant extension slots using WiX registry searches and conditional components. Verify cleanup only removes owned entries. Keep isolation enabled.
- [ ] Add “Show model previews in File Explorer” under Edit → Preferences. Check the flag before reading streams, notify the Shell on changes, show write failures, and document Windows cache behavior and external resource limits.
- [ ] Run `cargo test --workspace`, `cargo fmt --all -- --check`, `installer/build.ps1` and the disposable-profile test. Inspect Large Icons with the viewer closed, including a corrupt model. Record any checks blocked by missing tooling.
- [ ] Commit integration files by path, excluding unrelated changes.
