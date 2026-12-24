// crates/viewer-scene/src/loaders/mod.rs
//! Format dispatch: one entry per supported extension. Every loader
//! returns a fully-populated `Scene`; `normalize` then computes bounds,
//! fits the model to the unit sphere, and fills in missing normals — so
//! loaders can stay minimal (geometry + materials + hierarchy only).

pub mod fbx_loader;
pub mod gltf_loader;
pub mod ma_loader;
pub mod nif_loader;
pub mod obj_loader;
pub mod ply_loader;
#[cfg(test)]
mod preview_tests;
pub mod stl_loader;
pub mod three_mf;

use crate::error::LoadError;
use crate::scene::Scene;

const PREVIEW_LIMIT: usize = 64 * 1024 * 1024;

fn invalid_preview() -> LoadError {
    LoadError::Parse {
        format: "preview",
        detail: "invalid, unsupported or oversized geometry".into(),
    }
}

/// Geometry only. The renderer computes its own framing and face normals.
/// No input name is ever passed to a filesystem or URI resolver.
pub fn load_preview(ext: &str, bytes: &[u8]) -> Result<Scene, LoadError> {
    if bytes.is_empty() || bytes.len() > PREVIEW_LIMIT {
        return Err(invalid_preview());
    }
    std::panic::catch_unwind(|| {
        let name = std::path::Path::new("preview");
        let ext = ext.to_ascii_lowercase();
        let scene = match ext.as_str() {
            "glb" | "gltf" => gltf_loader::preview(bytes)?,
            "obj" => obj_loader::preview(bytes)?,
            "ply" => ply_loader::from_bytes(name, bytes, true)?,
            "stl" => stl_loader::from_bytes(name, bytes)?,
            "3mf" => three_mf::preview(bytes)?,
            "ma" => ma_loader::preview(bytes)?,
            "fbx" => fbx_loader::preview(bytes)?,
            "nif" => nif_loader::from_bytes(name, bytes, true)?,
            _ => return Err(invalid_preview()),
        };
        if scene.meshes.is_empty()
            || scene.meshes.iter().any(|m| {
                let count = if m.indices.is_empty() {
                    m.positions.len()
                } else {
                    m.indices.len()
                };
                (m.indices.is_empty() && !matches!(ext.as_str(), "stl" | "ma"))
                    || count == 0
                    || count % 3 != 0
                    || m.positions.iter().flatten().any(|x| !x.is_finite())
                    || m.indices.iter().any(|&i| i as usize >= m.positions.len())
            })
        {
            return Err(invalid_preview());
        }
        Ok(scene)
    })
    .map_err(|_| invalid_preview())?
}

/// Load a model file by its extension (case-insensitive).
pub fn load(path: &std::path::Path) -> Result<Scene, LoadError> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    let mut scene = match ext.as_deref() {
        Some("glb") | Some("gltf") => gltf_loader::load(path)?,
        Some("obj") => obj_loader::load(path)?,
        Some("stl") => stl_loader::load(path)?,
        Some("ply") => ply_loader::load(path)?,
        Some("3mf") => three_mf::load(path)?,
        Some("nif") => nif_loader::load(path)?,
        Some("ma") => ma_loader::load(path)?,
        Some("fbx") => fbx_loader::load(path)?,
        other => {
            return Err(LoadError::Parse {
                format: "file",
                detail: format!("unsupported extension {other:?}"),
            });
        }
    };
    crate::normalize::normalize(&mut scene);
    Ok(scene)
}
