use super::load_preview;

#[test]
fn obj_polylines_never_become_triangles() {
    let base = "v 0 0 0\nv 1 0 0\nv 0 1 0\n\u{2003}l\u{2003}1 2 3\n";
    assert!(load_preview("obj", base.as_bytes()).is_err());
    let mixed = format!("{base}f\u{2003}1 2 3\n");
    let scene = load_preview("obj", mixed.as_bytes()).unwrap();
    assert_eq!(scene.meshes[0].indices.len(), 3);
}

#[test]
fn corrupt_input_is_an_error() {
    for ext in [
        "obj", "stl", "glb", "gltf", "3mf", "ma", "ply", "fbx", "nif",
    ] {
        assert!(load_preview(ext, b"garbage").is_err(), "{ext}");
    }
}

#[test]
fn point_cloud_is_not_triangle_soup() {
    let bytes=b"ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nend_header\n0 0 0\n1 0 0\n0 1 0\n";
    assert!(load_preview("ply", bytes).is_err());
}

#[test]
fn maya_rejects_impossible_face_counts() {
    let bytes = br#"createNode mesh -n "mesh";
setAttr ".fc[0]" -type "polyFaces" f 9223372036854775807 0 1 2;"#;
    assert!(load_preview("ma", bytes).is_err());
}

#[test]
fn external_materials_and_images_are_optional_but_buffers_are_required() {
    let obj = b"mtllib \\\\server\\share\\x.mtl\nv 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n";
    assert_eq!(load_preview("OBJ", obj).unwrap().meshes.len(), 1);
    let data =
        "data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA";
    let src = r#"{"asset":{"version":"2.0"},"buffers":[{"uri":"BUFFER","byteLength":36}],
        "bufferViews":[{"buffer":0,"byteLength":36}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}],
        "images":[{"uri":"https://example.invalid/texture.png"}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],
        "nodes":[{"mesh":0}],"scenes":[{"nodes":[0]}]}"#;
    let valid = src.replace("BUFFER", data);
    assert_eq!(
        load_preview("gltf", valid.as_bytes()).unwrap().meshes[0]
            .indices
            .len(),
        3
    );
    for uri in [
        "https://example.invalid/b",
        "file:///C:/b",
        "../b",
        "//host/b",
    ] {
        assert!(load_preview("gltf", src.replace("BUFFER", uri).as_bytes()).is_err());
    }
    for invalid in [
        valid.replace("\"count\":3", "\"count\":4294967295"),
        valid.replace("\"mesh\":0", "\"mesh\":0,\"children\":[0]"),
    ] {
        assert!(load_preview("gltf", invalid.as_bytes()).is_err());
    }
}

#[test]
fn binary_fbx_triangle() {
    for compressed in [false, true] {
        check_fbx(compressed, false, None);
    }
}

#[test]
fn fbx_connected_instances() {
    check_fbx(true, true, None);
}

#[test]
fn fbx_unit_conversion_parent_and_mesh_pivots() {
    check_fbx(true, true, Some(0.01));
}

fn check_fbx(compressed: bool, instances: bool, parent_scale: Option<f64>) {
    use std::io::Write;
    // FBX 7400 node offsets are absolute. Generate a geometry object with two arrays.
    fn node(
        b: &mut Vec<u8>,
        name: &str,
        count: u32,
        props: &[u8],
        children: impl FnOnce(&mut Vec<u8>),
    ) {
        let start = b.len();
        b.extend([0; 4]);
        b.extend(count.to_le_bytes());
        b.extend((props.len() as u32).to_le_bytes());
        b.push(name.len() as u8);
        b.extend(name.as_bytes());
        b.extend(props);
        let before = b.len();
        children(b);
        if before != b.len() {
            b.extend([0; 13]);
        }
        let end = b.len() as u32;
        b[start..start + 4].copy_from_slice(&end.to_le_bytes());
    }
    fn string(p: &mut Vec<u8>, s: &str) {
        p.push(b'S');
        p.extend((s.len() as u32).to_le_bytes());
        p.extend(s.as_bytes());
    }
    let mut b = b"Kaydara FBX Binary  \0\x1a\0".to_vec();
    b.extend(7400u32.to_le_bytes());
    node(&mut b, "Objects", 0, &[], |b| {
        let mut p = vec![b'L'];
        p.extend(1i64.to_le_bytes());
        for s in ["T\0\x01Geometry", "Mesh"] {
            p.push(b'S');
            p.extend((s.len() as u32).to_le_bytes());
            p.extend(s.as_bytes());
        }
        node(b, "Geometry", 3, &p, |b| {
            let mut v = vec![b'd'];
            let mut data = [0f64, 0., 0., 1., 0., 0., 0., 1., 0.]
                .map(f64::to_le_bytes)
                .concat();
            if compressed {
                let mut encoder =
                    flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(&data).unwrap();
                data = encoder.finish().unwrap();
            }
            v.extend(
                [9u32, compressed as u32, data.len() as u32]
                    .map(u32::to_le_bytes)
                    .concat(),
            );
            v.extend(data);
            node(b, "Vertices", 1, &v, |_| {});
            let mut i = vec![b'i'];
            i.extend([3i32, 0, 12, 0, 1, -3].map(i32::to_le_bytes).concat());
            node(b, "PolygonVertexIndex", 1, &i, |_| {});
        });
        if instances {
            for (id, kind) in [(6i64, "Deformer"), (7, "CollectionExclusive")] {
                let mut props = vec![b'L'];
                props.extend(id.to_le_bytes());
                string(&mut props, kind);
                string(&mut props, "");
                node(b, kind, 3, &props, |_| {});
            }
            for (id, x) in [(2i64, -7.), (3, 9.), (4, 0.), (5, 0.)] {
                if id == 4 && parent_scale.is_none() {
                    continue;
                }
                let mut props = vec![b'L'];
                props.extend(id.to_le_bytes());
                string(&mut props, "Part\0\x01Model");
                string(&mut props, if id == 5 { "LimbNode" } else { "Mesh" });
                node(b, "Model", 3, &props, |b| {
                    node(b, "Properties70", 0, &[], |b| {
                        if id == 5 {
                            // A sibling bone's rotation order is irrelevant to the static mesh.
                            let mut p = vec![];
                            for s in ["RotationOrder", "enum", "", ""] {
                                string(&mut p, s);
                            }
                            p.push(b'I');
                            p.extend(5i32.to_le_bytes());
                            node(b, "P", 5, &p, |_| {});
                            return;
                        }
                        let mut property = |key: &str, values: [f64; 3]| {
                            let mut p = vec![];
                            for s in [key, key, "", "A"] {
                                string(&mut p, s);
                            }
                            for v in values {
                                p.push(b'D');
                                p.extend(v.to_le_bytes());
                            }
                            node(b, "P", 7, &p, |_| {});
                        };
                        property("Lcl Translation", [x, 0., 0.]);
                        if id == 2 {
                            property("PreRotation", [-90., 0., 0.]);
                            property("Lcl Rotation", [90., 0., 0.]);
                            property("RotationOffset", [0., 33., 0.]);
                        }
                        if let Some(scale) = parent_scale {
                            if id == 4 {
                                property("Lcl Scaling", [scale; 3]);
                            } else {
                                property("RotationPivot", [1., 0., 0.]);
                                property("ScalingPivot", [2., 0., 0.]);
                                if id == 3 {
                                    property("Lcl Rotation", [0., 0., 90.]);
                                    property("Lcl Scaling", [2.; 3]);
                                }
                                let mut inherit = vec![];
                                for s in ["InheritType", "enum", "", ""] {
                                    string(&mut inherit, s);
                                }
                                inherit.push(b'I');
                                inherit.extend(1i32.to_le_bytes());
                                node(b, "P", 5, &inherit, |_| {});
                            }
                        }
                    })
                });
            }
        }
    });
    if instances {
        node(&mut b, "Connections", 0, &[], |b| {
            let parent = if parent_scale.is_some() { 4 } else { 0 };
            // Collection membership and skinning are OO links too, not parents.
            for (src, dst) in [
                (1i64, 2i64),
                (1, 3),
                (2, 7),
                (2, parent),
                (3, parent),
                (5, parent),
                (5, 6),
            ] {
                let mut p = vec![];
                string(&mut p, "OO");
                for v in [src, dst] {
                    p.push(b'L');
                    p.extend(v.to_le_bytes());
                }
                node(b, "C", 3, &p, |_| {});
            }
        });
    }
    b.extend([0; 13]);
    let mut legacy = b.clone();
    legacy[23..27].copy_from_slice(&7300u32.to_le_bytes());
    assert_eq!(load_preview("fbx", &legacy).unwrap().meshes.len(), 1);
    assert_eq!(load_preview("fbx", &b).unwrap().meshes[0].indices.len(), 3);
    if instances {
        let scene = load_preview("fbx", &b).unwrap();
        if parent_scale.is_some() {
            let world = crate::world_transforms(&scene, &[]);
            let mut origins: Vec<_> = scene
                .nodes
                .iter()
                .zip(world)
                .filter(|(n, _)| n.meshes == [0])
                .map(|(_, m)| m.transform_point3(glam::Vec3::ZERO))
                .collect();
            origins.sort_by(|a, b| a.x.total_cmp(&b.x));
            assert_eq!(origins.len(), 2);
            assert!(origins[0].abs_diff_eq(glam::vec3(-0.07, 0.33, 0.), 1e-6));
            assert!(origins[1].abs_diff_eq(glam::vec3(0.10, -0.03, 0.), 1e-6));
            // Keep the same hierarchy while changing only the inheritance mode
            // or one axis of the parent's scale.
            let mut rrs = b.clone();
            let marker = b"InheritTypeS\x04\0\0\0enumS\0\0\0\0S\0\0\0\0I";
            let mode = b.windows(marker.len()).position(|v| v == marker).unwrap() + marker.len();
            rrs[mode] = 2;
            assert!(load_preview("fbx", &rrs).is_err());
            let scale = 0.01f64.to_le_bytes();
            let axis = b.windows(8).position(|v| v == scale).unwrap();
            b[axis..axis + 8].copy_from_slice(&0.02f64.to_le_bytes());
            assert!(load_preview("fbx", &b).is_err());
            return;
        }
        let mut xs = scene
            .nodes
            .iter()
            .filter(|n| n.meshes == [0])
            .map(|n| n.transform.translation.x)
            .collect::<Vec<_>>();
        xs.sort_by(f32::total_cmp);
        assert_eq!(xs, [-7., 9.]);
        let part = scene
            .nodes
            .iter()
            .find(|n| n.transform.translation.x == -7.)
            .unwrap();
        assert!(
            part.transform
                .rotation
                .abs_diff_eq(glam::Quat::IDENTITY, 1e-6)
        );
        assert_eq!(part.transform.translation.y, 33.);
        let mut unsupported = b.clone();
        let pos = b.windows(15).position(|w| w == b"Lcl Translation").unwrap();
        unsupported[pos..pos + 15].copy_from_slice(b"RotationOrder  ");
        assert!(load_preview("fbx", &unsupported).is_err());
        let mut link = vec![];
        string(&mut link, "OO");
        for v in [1i64, 3] {
            link.push(b'L');
            link.extend(v.to_le_bytes());
        }
        let offset = b
            .windows(link.len())
            .position(|bytes| bytes == link)
            .unwrap()
            + link.len()
            - 8;
        for target in [2i64, 999] {
            let mut invalid = b.clone();
            invalid[offset..offset + 8].copy_from_slice(&target.to_le_bytes());
            assert!(load_preview("fbx", &invalid).is_err());
        }
    }
    let pos = b.windows(9).position(|v| v == b"Verticesd").unwrap() + 9;
    b[pos] = 3;
    assert!(load_preview("fbx", &b).is_err());
    b[pos..pos + 4].fill(255);
    assert!(load_preview("fbx", &b).is_err());
}
