//! FBX loader (binary FBX 7.4/7.5 via `fbxcel-dom`).
//!
//! Scope: mesh geometry (control points → polygon indices → fan-triangulated)
//! and diffuse color from connected materials. Normals/UVs are not extracted
//! (the fbxcel-dom layer API is complex and experimental); smooth normals
//! are computed by the normalize step, same as STL. Skinned meshes render
//! in bind pose. FBX ASCII format and FBX ≤6.0 are rejected.

use std::path::Path;

use fbxcel_dom::any::AnyDocument;
use fbxcel_dom::v7400::object::TypedObjectHandle;
use fbxcel_dom::v7400::object::geometry::TypedGeometryHandle;

use crate::error::LoadError;
use crate::scene::{Material, Mesh, Scene, Trs};

// The DOM eagerly inflates arbitrary properties. For shell previews follow only
// Objects/Geometry and bound both the declared and actual array byte counts.
mod stream {
    use super::*;
    use crate::loaders::invalid_preview as bad;
    use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
    use std::io::Read;

    struct Record<'a> {
        name: &'a [u8],
        properties: &'a [u8],
        children: &'a [u8],
    }

    fn take<'a>(src: &mut &'a [u8], n: usize) -> Result<&'a [u8], LoadError> {
        src.split_off(..n).ok_or_else(bad)
    }

    fn number(src: &mut &[u8], wide: bool) -> Result<usize, LoadError> {
        Ok(if wide {
            u64::from_le_bytes(take(src, 8)?.try_into().unwrap()) as usize
        } else {
            u32::from_le_bytes(take(src, 4)?.try_into().unwrap()) as usize
        })
    }

    fn next<'a>(
        file: &[u8],
        src: &mut &'a [u8],
        wide: bool,
    ) -> Result<Option<Record<'a>>, LoadError> {
        if src.is_empty() {
            return Ok(None);
        }
        let end = number(src, wide)?;
        if end == 0 {
            return Ok(None);
        }
        let _count = number(src, wide)?;
        let length = number(src, wide)?;
        let size = take(src, 1)?[0] as usize;
        let name = take(src, size)?;
        let properties = take(src, length)?;
        let offset = src.as_ptr() as usize - file.as_ptr() as usize;
        let children = take(src, end.checked_sub(offset).ok_or_else(bad)?)?;
        Ok(Some(Record {
            name,
            properties,
            children,
        }))
    }

    fn array(
        mut src: &[u8],
        kind: u8,
        width: usize,
        budget: &mut usize,
    ) -> Result<Vec<u8>, LoadError> {
        if take(&mut src, 1)?[0] != kind {
            return Err(bad());
        }
        let size = number(&mut src, false)? * width;
        *budget = budget.checked_sub(size).ok_or_else(bad)?;
        let encoding = number(&mut src, false)?;
        let length = number(&mut src, false)?;
        if length != src.len() {
            return Err(bad());
        }
        let mut data = Vec::new();
        match encoding {
            0 if length == size => data.extend_from_slice(src),
            1 => {
                flate2::read::ZlibDecoder::new(src)
                    .take(size as u64 + 1)
                    .read_to_end(&mut data)?;
            }
            _ => return Err(bad()),
        }
        if data.len() != size {
            return Err(bad());
        }
        Ok(data)
    }

    fn string<'a>(src: &mut &'a [u8]) -> Result<&'a [u8], LoadError> {
        if take(src, 1)? != b"S" {
            return Err(bad());
        }
        let len = number(src, false)?;
        take(src, len)
    }

    fn id(src: &mut &[u8]) -> Result<i64, LoadError> {
        if take(src, 1)? != b"L" {
            return Err(bad());
        }
        Ok(i64::from_le_bytes(take(src, 8)?.try_into().unwrap()))
    }

    fn vector(src: &mut &[u8]) -> Result<glam::Vec3, LoadError> {
        let mut xyz = [0.; 3];
        for v in &mut xyz {
            *v = match take(src, 1)?[0] {
                b'D' => f64::from_le_bytes(take(src, 8)?.try_into().unwrap()) as f32,
                b'F' => f32::from_le_bytes(take(src, 4)?.try_into().unwrap()),
                _ => return Err(bad()),
            };
            if !v.is_finite() {
                return Err(bad());
            }
        }
        if !src.is_empty() {
            return Err(bad());
        }
        Ok(xyz.into())
    }

    struct Placement {
        trs: Trs,
        inherits_scale: bool,
    }

    fn local_transform(file: &[u8], mut fields: &[u8], wide: bool) -> Result<Placement, LoadError> {
        let mut trs = Trs::identity();
        let mut rotation_pivot = glam::Vec3::ZERO;
        let mut scaling_pivot = glam::Vec3::ZERO;
        let mut rotation_offset = glam::Vec3::ZERO;
        let mut scaling_offset = glam::Vec3::ZERO;
        let mut pre = glam::Quat::IDENTITY;
        let mut post = glam::Quat::IDENTITY;
        let mut inherits_scale = true;
        while let Some(mut field) = next(file, &mut fields, wide)? {
            match field.name {
                b"Properties70" => {}
                b"Properties60" | b"Transform" | b"Translation" | b"Rotation" | b"Scaling" => {
                    return Err(bad());
                }
                _ => continue,
            }
            while let Some(mut prop) = next(file, &mut field.children, wide)? {
                if prop.name != b"P" {
                    return Err(bad());
                }
                let src = &mut prop.properties;
                let key = string(src)?.trim_ascii();
                // Type, subtype and flags precede the actual property values.
                for _ in 0..3 {
                    string(src)?;
                }
                match key {
                    b"Lcl Translation" => trs.translation = vector(src)?,
                    b"Lcl Scaling" => trs.scale = vector(src)?,
                    b"Lcl Rotation" | b"PreRotation" | b"PostRotation" => {
                        let r = vector(src)? * std::f32::consts::PI / 180.;
                        if !r.is_finite() {
                            return Err(bad());
                        }
                        let rotation = glam::Quat::from_euler(glam::EulerRot::ZYX, r.z, r.y, r.x);
                        match key {
                            b"PreRotation" => pre = rotation,
                            b"PostRotation" => post = rotation,
                            _ => trs.rotation = rotation,
                        }
                    }
                    b"RotationOrder" => {
                        if take(src, 1)? != b"I" || number(src, false)? != 0 {
                            return Err(bad());
                        }
                    }
                    b"RotationPivot" => rotation_pivot = vector(src)?,
                    b"ScalingPivot" => scaling_pivot = vector(src)?,
                    b"InheritType" => {
                        if take(src, 1)? != b"I" {
                            return Err(bad());
                        }
                        inherits_scale = match number(src, false)? {
                            0 | 1 => true,
                            2 => false,
                            _ => return Err(bad()),
                        };
                    }
                    b"RotationOffset" => rotation_offset = vector(src)?,
                    b"ScalingOffset" => scaling_offset = vector(src)?,
                    b"GeometricTranslation" | b"GeometricRotation" => {
                        if vector(src)? != glam::Vec3::ZERO {
                            return Err(bad());
                        }
                    }
                    b"GeometricScaling" if vector(src)? != glam::Vec3::ONE => return Err(bad()),
                    _ => {}
                }
            }
        }
        // FBX: T Roff Rp (Pre R Post^-1) Rp^-1 Soff Sp S Sp^-1.
        trs.rotation = (pre * trs.rotation * post.conjugate()).normalize();
        let scale_shift = scaling_offset + scaling_pivot * (glam::Vec3::ONE - trs.scale);
        trs.translation += rotation_offset;
        trs.translation += rotation_pivot - trs.rotation * rotation_pivot;
        trs.translation += trs.rotation * scale_shift;
        if !trs.translation.is_finite() || trs.scale.to_array().contains(&0.) {
            return Err(bad());
        }
        Ok(Placement {
            trs,
            inherits_scale,
        })
    }

    #[derive(Default)]
    struct Instances<'a> {
        meshes: HashMap<i64, usize>,
        models: BTreeMap<i64, &'a [u8]>,
        links: Vec<(i64, i64)>,
    }

    impl Instances<'_> {
        fn connect(self, scene: &mut Scene, file: &[u8], wide: bool) -> Result<(), LoadError> {
            // Bare geometry exports carry no placement. Never flatten a
            // partially connected scene or guess which placement to use.
            if self.models.is_empty() && self.links.is_empty() && self.meshes.len() == 1 {
                scene.nodes[scene.root].meshes.push(0);
                return Ok(());
            }
            let mut parents = HashMap::new();
            let mut attached = HashSet::new();
            let mut placements = HashSet::new();
            let mut instances = HashMap::<i64, Vec<usize>>::new();
            for (src, dst) in self.links {
                if let Some(&mesh) = self.meshes.get(&src) {
                    if !self.models.contains_key(&dst) || !placements.insert((src, dst)) {
                        return Err(bad());
                    }
                    attached.insert(src);
                    instances.entry(dst).or_default().push(mesh);
                // OO also encodes collection membership and bone-to-skin links.
                // Only another Model or the scene root can be a transform parent.
                } else if self.models.contains_key(&src)
                    && (dst == 0 || self.models.contains_key(&dst))
                    && parents.insert(src, dst).is_some()
                {
                    return Err(bad());
                }
            }
            if attached.len() != self.meshes.len() {
                return Err(bad());
            }
            // A static preview only needs mesh placements and their ancestors.
            // Unrelated skeleton branches can use different rotation orders.
            let mut required = HashSet::new();
            for &start in instances.keys() {
                let mut model = start;
                while model != 0 && required.insert(model) {
                    if !self.models.contains_key(&model) {
                        return Err(bad());
                    }
                    model = parents.get(&model).copied().unwrap_or(0);
                }
            }
            let mut children = HashMap::<i64, Vec<i64>>::new();
            for &model in self.models.keys().filter(|id| required.contains(*id)) {
                let parent = parents.get(&model).copied().unwrap_or(0);
                children.entry(parent).or_default().push(model);
            }
            // Iterative traversal emits parents first and rejects cycles,
            // dangling parents and unsupported FBX scale inheritance.
            let mut queue = VecDeque::from([(0, scene.root)]);
            let mut visited = 0;
            while let Some((parent, index)) = queue.pop_front() {
                let Some(ids) = children.remove(&parent) else {
                    continue;
                };
                // Uniform unit conversions commute with child rotations in
                // both RrSs and RSrs. Rrs omits the direct parent's scale.
                let scale = scene.nodes[index].transform.scale;
                if scale != glam::Vec3::splat(scale.x) || scale.x <= 0.0 {
                    return Err(bad());
                }
                for model in ids {
                    let placement = local_transform(file, self.models[&model], wide)?;
                    if !placement.inherits_scale && scale.x != 1.0 {
                        return Err(bad());
                    }
                    let node = scene.add_node(index, placement.trs, None);
                    scene.nodes[node].meshes = instances.remove(&model).unwrap_or_default();
                    queue.push_back((model, node));
                    visited += 1;
                }
            }
            if visited != required.len() {
                return Err(bad());
            }
            Ok(())
        }
    }

    pub(in crate::loaders) fn preview(file: &[u8]) -> Result<Scene, LoadError> {
        let mut src = file
            .strip_prefix(b"Kaydara FBX Binary  \0\x1a\0")
            .ok_or_else(bad)?;
        let wide = match number(&mut src, false)? {
            7300..=7499 => false,
            7500..=7599 => true,
            _ => return Err(bad()),
        };
        let mut scene = Scene::new("preview".into());
        scene.materials.push(Material::default_pbr());
        let mut budget = super::super::PREVIEW_LIMIT;
        let mut remaining = 2_000_000usize;
        let mut graph = Instances::default();
        while let Some(mut section) = next(file, &mut src, wide)? {
            if section.name == b"Connections" {
                while let Some(mut link) = next(file, &mut section.children, wide)? {
                    if link.name != b"C" {
                        return Err(bad());
                    }
                    let p = &mut link.properties;
                    if string(p)? == b"OO" {
                        if graph.links.len() >= 200_000 {
                            return Err(bad());
                        }
                        graph.links.push((id(p)?, id(p)?));
                    }
                }
                continue;
            }
            if section.name != b"Objects" {
                continue;
            }
            while let Some(mut geometry) = next(file, &mut section.children, wide)? {
                if !matches!(geometry.name, b"Geometry" | b"Model") {
                    continue;
                }
                let key = id(&mut geometry.properties)?;
                if key == 0
                    || graph.models.contains_key(&key)
                    || graph.meshes.contains_key(&key)
                    || graph.models.len() + graph.meshes.len() >= 100_000
                {
                    return Err(bad());
                }
                if geometry.name == b"Model" {
                    graph.models.insert(key, geometry.children);
                    continue;
                }
                let (mut vertices, mut polygons) = (None, None);
                while let Some(field) = next(file, &mut geometry.children, wide)? {
                    match field.name {
                        b"Vertices" => {
                            vertices = Some(array(field.properties, b'd', 8, &mut budget)?)
                        }
                        b"PolygonVertexIndex" => {
                            polygons = Some(array(field.properties, b'i', 4, &mut budget)?)
                        }
                        _ => {}
                    }
                }
                let (Some(v), Some(p)) = (vertices, polygons) else {
                    continue;
                };
                if v.len() % 24 != 0 {
                    return Err(bad());
                }
                let positions = v
                    .as_chunks::<24>()
                    .0
                    .iter()
                    .map(|point| {
                        std::array::from_fn(|i| {
                            f64::from_le_bytes(point[i * 8..i * 8 + 8].try_into().unwrap()) as f32
                        })
                    })
                    .collect();
                let mut indices = Vec::new();
                let (mut first, mut prev, mut count) = (0, 0, 0);
                for raw in p.as_chunks::<4>().0 {
                    let value = i32::from_le_bytes(*raw);
                    let index = if value < 0 { !value } else { value } as u32;
                    if count == 0 {
                        first = index;
                    }
                    if count >= 2 {
                        remaining = remaining.checked_sub(1).ok_or_else(bad)?;
                        indices.extend([first, prev, index]);
                    }
                    prev = index;
                    count += 1;
                    if value < 0 {
                        if count < 3 {
                            return Err(bad());
                        }
                        count = 0;
                    }
                }
                if count != 0 || indices.is_empty() {
                    return Err(bad());
                }
                let id = scene.add_mesh(Mesh {
                    positions,
                    indices,
                    normals: vec![],
                    uvs: vec![],
                    joints: vec![],
                    weights: vec![],
                    material: 0,
                });
                graph.meshes.insert(key, id);
            }
        }
        graph.connect(&mut scene, file, wide)?;
        Ok(scene)
    }
}
pub(super) use stream::preview;

/// Load a binary FBX: iterate every geometry object, build one scene node
/// per mesh. Individual mesh failures become warnings (one bad mesh should
/// not sink the rest of the file); zero successful meshes is a hard error.
pub fn load(path: &Path) -> Result<Scene, LoadError> {
    let file = std::fs::File::open(path)?;
    let reader = std::io::BufReader::new(file);
    let doc = match AnyDocument::from_seekable_reader(reader).map_err(|e| LoadError::Parse {
        format: "FBX",
        detail: e.to_string(),
    })? {
        AnyDocument::V7400(_ver, doc) => doc,
        _ => {
            return Err(LoadError::Parse {
                format: "FBX",
                detail: "unsupported FBX version (only binary 7.4/7.5 is supported)".into(),
            });
        }
    };

    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut scene = Scene::new(name);
    scene.materials.push(Material::default_pbr());

    let mut mesh_count = 0usize;
    let mut warnings = Vec::new();

    for obj in doc.objects() {
        let TypedObjectHandle::Geometry(TypedGeometryHandle::Mesh(mesh)) = obj.get_typed() else {
            continue;
        };

        match load_mesh(&mesh) {
            Ok((mesh_data, material)) => {
                let mat_idx = if let Some(m) = material {
                    scene.materials.push(m);
                    scene.materials.len() - 1
                } else {
                    0
                };
                let mut m = mesh_data;
                m.material = mat_idx;
                let node_name = mesh.name().map(str::to_owned);
                let node = scene.add_node(scene.root, Trs::identity(), node_name);
                let mi = scene.add_mesh(m);
                scene.nodes[node].meshes.push(mi);
                mesh_count += 1;
            }
            Err(e) => {
                warnings.push(format!("mesh {:?}: {}", mesh.name(), e));
            }
        }
    }

    if mesh_count == 0 {
        return Err(LoadError::Parse {
            format: "FBX",
            detail: if warnings.is_empty() {
                "no mesh geometry found".into()
            } else {
                format!("no meshes loaded: {}", warnings.join("; "))
            },
        });
    }
    scene.warnings = warnings;
    Ok(scene)
}

fn load_mesh(
    mesh: &fbxcel_dom::v7400::object::geometry::MeshHandle<'_>,
) -> Result<(Mesh, Option<Material>), String> {
    let pv = mesh
        .polygon_vertices()
        .map_err(|e| format!("polygon vertices: {e}"))?;

    // ── Control points (vertex positions) ──
    let positions: Vec<[f32; 3]> = pv
        .raw_control_points()
        .map_err(|e| format!("control points: {e}"))?
        .map(|p| [p.x as f32, p.y as f32, p.z as f32])
        .collect();
    if positions.is_empty() {
        return Err("mesh has no control points".into());
    }

    // ── Polygon vertex indices ──
    // FBX encodes polygons as a flat array where each polygon's LAST
    // control-point index is the bitwise complement (~) of the real index.
    // Split at negative values, fan-triangulate each polygon.
    let raw = pv.raw_polygon_vertices();
    if raw.is_empty() {
        return Err("mesh has no polygon vertices".into());
    }
    let mut indices: Vec<u32> = Vec::new();
    let mut current: Vec<u32> = Vec::new();
    for &v in raw {
        if v < 0 {
            // End of polygon: the real index is !v (bitwise complement).
            current.push((!v) as u32);
            let n = current.len();
            if n >= 3 {
                let first = current[0];
                for i in 1..n - 1 {
                    indices.extend_from_slice(&[first, current[i], current[i + 1]]);
                }
            }
            current.clear();
        } else {
            current.push(v as u32);
        }
    }
    if !current.is_empty() {
        return Err("unterminated polygon (missing negative end marker)".into());
    }
    if indices.is_empty() {
        return Err("no triangles after triangulation (degenerate polygons?)".into());
    }

    // Normals are computed by the normalize step (smooth normals from
    // accumulated face normals — the same path as STL). UVs are not
    // extracted (fbxcel-dom's layer API is complex/experimental).

    let material = load_material(mesh);

    Ok((
        Mesh {
            positions,
            normals: Vec::new(), // filled by normalize()
            uvs: Vec::new(),
            indices,
            material: 0,
            joints: vec![],
            weights: vec![],
        },
        material,
    ))
}

/// Extract the diffuse color from the mesh's first connected Material object
/// by walking the mesh's object-connection graph. Returns None (→ default
/// gray material) when no material is connected or the color is unreadable.
fn load_material(mesh: &fbxcel_dom::v7400::object::geometry::MeshHandle<'_>) -> Option<Material> {
    use fbxcel_dom::v7400::object::property::loaders::F64Arr3Loader;

    for dest in mesh.destination_objects() {
        let Some(handle) = dest.object_handle() else {
            continue;
        };
        if let TypedObjectHandle::Material(mat) = handle.get_typed() {
            // FBX materials store the diffuse color as `DiffuseColor` (or
            // legacy `Color`) under `Properties70` → `P` nodes.
            if let Some(props) = mat.direct_properties() {
                for name in ["DiffuseColor", "Color"] {
                    if let Some(prop) = props.get_property(name)
                        && let Ok([r, g, b]) = prop.load_value(F64Arr3Loader)
                    {
                        return Some(Material {
                            // FBX diffuse colors are linear by convention;
                            // passed through without sRGB decoding.
                            base_color: [r as f32, g as f32, b as f32, 1.0],
                            ..Material::default_pbr()
                        });
                    }
                }
            }
        }
    }
    None
}
