use glam::{DAffine3, DVec2, DVec3};
use viewer_scene::Scene;

const MAX_TRIANGLES: usize = 2_000_000;
// Charge every candidate pixel, including misses and occluded fragments.
const MAX_PIXEL_TESTS: usize = 16 * 1024 * 1024;

/// Render a square, top-down premultiplied BGRA bitmap, capped at 512 pixels
/// per side. Invalid, blank or over-budget scenes fall back to the shell icon.
pub fn render(scene: &Scene, size: u32) -> Option<Vec<u8>> {
    let side = size.min(512) as usize;
    if side == 0 || scene.nodes.len() > MAX_TRIANGLES {
        return None;
    }
    let mut remaining = MAX_TRIANGLES;
    for (i, node) in scene.nodes.iter().enumerate() {
        if node.parent.is_some_and(|parent| parent >= i) {
            return None;
        }
        for &id in &node.meshes {
            let mesh = scene.meshes.get(id)?;
            let count = if mesh.indices.is_empty() {
                mesh.positions.len()
            } else {
                mesh.indices.len()
            };
            if count == 0 || count % 3 != 0 {
                return None;
            }
            remaining = remaining.checked_sub(count / 3)?;
        }
    }
    if remaining == MAX_TRIANGLES {
        return None;
    }

    // Orthographic projection needs only rotation. A camera translation
    // would erase small depth differences before computing face normals.
    let view = DAffine3::look_to_rh(
        DVec3::ZERO,
        DVec3::new(-1., -0.7, -2.).normalize(),
        DVec3::Y,
    );
    // Widen before composing: large parent offsets can round distinct child
    // translations to the same f32 value. Parent indices were checked above.
    let mut transforms = Vec::with_capacity(scene.nodes.len());
    for node in &scene.nodes {
        let trs = node.transform;
        let rotation = trs.rotation.as_dquat();
        if !rotation.is_finite() || rotation.length_squared() == 0. {
            return None;
        }
        let local = DAffine3::from_scale_rotation_translation(
            trs.scale.as_dvec3(),
            rotation.normalize(),
            trs.translation.as_dvec3(),
        );
        let parent = node.parent.map_or(view, |index| transforms[index]);
        let transform = parent * local;
        if !transform.is_finite() {
            return None;
        }
        transforms.push(transform);
    }
    // Stream the same instances twice to avoid storing millions of triangles.
    let visit = |emit: &mut dyn FnMut([DVec3; 3]) -> Option<()>| {
        for (node, transform) in scene.nodes.iter().zip(&transforms) {
            for &id in &node.meshes {
                let mesh = &scene.meshes[id];
                let point = |index: usize| {
                    let p = DVec3::from(mesh.positions.get(index)?.map(f64::from));
                    p.is_finite().then_some(p)
                };
                let mut face = |i, j, k| {
                    let (a, b, c) = (point(i)?, point(j)?, point(k)?);
                    // Test projected edges without translation, so distant
                    // collinear points don't acquire area from cancellation.
                    // A relative tolerance preserves uniformly tiny models.
                    let u = transform.transform_vector3(b - a).truncate();
                    let v = transform.transform_vector3(c - a).truncate();
                    let area = u.perp_dot(v).abs();
                    if !area.is_finite() {
                        return None;
                    }
                    if area <= 8. * f64::EPSILON * u.length_squared().max(v.length_squared()) {
                        return Some(());
                    }
                    let triangle = [a, b, c].map(|p| transform.transform_point3(p));
                    if triangle.iter().any(|p| !p.is_finite()) {
                        return None;
                    }
                    emit(triangle)
                };
                if mesh.indices.is_empty() {
                    for i in (0..mesh.positions.len()).step_by(3) {
                        face(i, i + 1, i + 2)?;
                    }
                } else {
                    for tri in mesh.indices.as_chunks::<3>().0 {
                        face(tri[0] as usize, tri[1] as usize, tri[2] as usize)?;
                    }
                }
            }
        }
        Some(())
    };

    let mut min = DVec2::splat(f64::INFINITY);
    let mut max = DVec2::splat(f64::NEG_INFINITY);
    visit(&mut |triangle| {
        for p in triangle {
            min = min.min(p.truncate());
            max = max.max(p.truncate());
        }
        Some(())
    })?;
    let center = (min + max) * 0.5;
    let scale = side as f64 * 0.9 / (max - min).max_element();
    if !center.is_finite() || !scale.is_finite() || scale <= 0. {
        return None;
    }
    let project = |p: DVec3| {
        (p.truncate() - center) * DVec2::new(scale, -scale) + DVec2::splat(side as f64 * 0.5)
    };
    let light = DVec3::new(-0.4, 0.7, 1.).normalize();
    let mut pixels = vec![0; side * side * 4];
    let mut depths = vec![f64::NEG_INFINITY; side * side];
    let mut budget = MAX_PIXEL_TESTS;
    let mut visible = false;
    visit(&mut |[a, b, c]| {
        let [p, q, r] = [a, b, c].map(project);
        let area = (q - p).perp_dot(r - p);
        if area.abs() < 1e-10 {
            return Some(());
        }
        let lo = p.min(q).min(r).floor().max(DVec2::ZERO).as_usizevec2();
        let hi = p
            .max(q)
            .max(r)
            .ceil()
            .min(DVec2::splat(side as f64))
            .as_usizevec2();
        budget = budget.checked_sub((hi.x - lo.x) * (hi.y - lo.y))?;
        let normal = (b - a).cross(c - a).normalize_or_zero();
        let shade = (85. + 155. * normal.dot(light).abs()) as u8;
        for y in lo.y..hi.y {
            for x in lo.x..hi.x {
                let offset = DVec2::new(x as f64 + 0.5, y as f64 + 0.5) - p;
                let u = offset.perp_dot(r - p) / area;
                let v = (q - p).perp_dot(offset) / area;
                if u < 0. || v < 0. || u + v > 1. {
                    continue;
                }
                let z = a.z + u * (b.z - a.z) + v * (c.z - a.z);
                let i = y * side + x;
                if z > depths[i] {
                    depths[i] = z;
                    pixels[i * 4..i * 4 + 4].copy_from_slice(&[shade, shade, shade, 255]);
                    visible = true;
                }
            }
        }
        Some(())
    })?;
    visible.then_some(pixels)
}

#[cfg(test)]
mod tests {
    use super::render;
    use glam::Vec3;
    use viewer_scene::{Mesh, Scene, Trs};

    fn instances() -> Scene {
        let mut scene = Scene::new("fixture".into());
        let mesh = scene.add_mesh(Mesh {
            positions: vec![[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.]],
            indices: vec![0, 1, 2],
            normals: vec![],
            uvs: vec![],
            material: 0,
            joints: vec![],
            weights: vec![],
        });
        for x in [98., 102.] {
            let mut trs = Trs::identity();
            trs.translation = Vec3::new(x, 50., 0.);
            let parent = scene.add_node(scene.root, trs, None);
            let child = scene.add_node(parent, Trs::identity(), None);
            scene.nodes[child].meshes.push(mesh);
        }
        scene
    }

    #[test]
    fn frames_both_world_instances_with_five_percent_margin() {
        let pixels = render(&instances(), 100).unwrap();
        assert_eq!(pixels.len(), 100 * 100 * 4);
        let mut left_visible = false;
        let mut right_visible = false;
        let mut border_transparent = true;
        for (i, &pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (i % 100, i / 100);
            if pixel[3] == 0 {
                assert_eq!(pixel, [0; 4]);
                continue;
            }
            assert_eq!(pixel[3], 255);
            left_visible |= x == 5;
            right_visible |= x == 94;
            border_transparent &= (5..95).contains(&x) && (5..95).contains(&y);
            assert!(!(40..60).contains(&x));
        }
        assert!(left_visible && right_visible && border_transparent);
    }

    #[test]
    fn large_root_translation_preserves_instance_spacing() {
        let mut scene = instances();
        let expected = render(&scene, 100).unwrap();
        scene.nodes[scene.root].transform.translation.x = (1_u32 << 28) as f32;
        assert!(render(&scene, 100).unwrap() == expected);
    }

    #[test]
    fn distant_collapsed_faces_do_not_change_framing() {
        let mut scene = instances();
        let expected = render(&scene, 100).unwrap();
        let mesh = &mut scene.meshes[0];
        mesh.positions
            .extend([[1e6, 0., 0.], [1e6, 1., 0.], [1e6, 2., 0.]]);
        mesh.indices.extend([3, 3, 3, 3, 4, 5]);
        assert!(render(&scene, 100).unwrap() == expected);
    }

    #[test]
    fn rejects_missing_mesh_incomplete_triples_and_nonfinite_transform() {
        let mut scene = instances();
        scene.nodes[2].meshes.push(1);
        assert!(render(&scene, 100).is_none());
        let mut scene = instances();
        scene.meshes[0].indices.push(0);
        assert!(render(&scene, 100).is_none());
        scene.meshes[0].indices.clear();
        scene.meshes[0].positions.push([0.; 3]);
        assert!(render(&scene, 100).is_none());
        let mut scene = instances();
        scene.nodes[1].transform.translation.y = f32::INFINITY;
        assert!(render(&scene, 100).is_none());
    }

    #[test]
    fn frames_tiny_geometry_with_apex_at_top() {
        let mut scene = instances();
        scene.nodes[0].transform.scale = Vec3::splat(1e-20);
        let pixels = render(&scene, 100).unwrap();
        let count = |half: &[u8]| half.as_chunks::<4>().0.iter().filter(|p| p[3] != 0).count();
        let (top, bottom) = pixels.split_at(pixels.len() / 2);
        assert!(count(top) < count(bottom));
        assert_eq!(pixels, render(&instances(), 100).unwrap());
    }

    #[test]
    fn rejects_empty_invalid_and_blank_geometry() {
        let empty = Scene::new(String::new());
        assert!(render(&empty, 128).is_none());
        let mut invalid = instances();
        invalid.meshes[0].indices[2] = 3;
        assert!(render(&invalid, 128).is_none());
        let mut nonfinite = instances();
        nonfinite.meshes[0].positions[0][1] = f32::NAN;
        assert!(render(&nonfinite, 128).is_none());
        let mut blank = instances();
        blank.meshes[0].positions.fill([0.; 3]);
        assert!(render(&blank, 128).is_none());
        let mut broken = instances();
        broken.nodes[1].parent = Some(usize::MAX);
        assert!(render(&broken, 128).is_none());
    }

    #[test]
    fn renders_triangle_soup_and_both_windings() {
        let mut scene = instances();
        let expected = render(&scene, 128).unwrap();
        scene.meshes[0].indices.clear();
        assert_eq!(render(&scene, 128).unwrap(), expected);
        scene.meshes[0].positions.swap(1, 2);
        assert_eq!(render(&scene, 128).unwrap(), expected);
    }

    #[test]
    fn nearer_face_wins_regardless_of_draw_order() {
        let mut scene = instances();
        scene.nodes.truncate(3);
        scene.nodes[0].children.truncate(1);
        scene.nodes[1].transform = Trs::identity();
        let center = |s: &Scene| render(s, 100).unwrap()[4 * 5050];
        let near = center(&scene);
        let mut back = scene.meshes[0].clone();
        for p in &mut back.positions {
            p[2] = p[0];
            *p = (Vec3::from(*p) - Vec3::new(1., 0.7, 2.) * 3.).to_array();
        }
        let far = scene.add_mesh(back);
        scene.nodes[2].meshes = vec![far];
        assert_ne!(center(&scene), near);
        scene.nodes[2].meshes.push(0);
        assert_eq!(center(&scene), near);
        scene.nodes[2].meshes.reverse();
        assert_eq!(center(&scene), near);
    }

    #[test]
    fn caps_size_and_overlapping_pixel_work() {
        let mut scene = instances();
        assert!(render(&scene, 0).is_none());
        assert_eq!(render(&scene, u32::MAX).unwrap().len(), 512 * 512 * 4);
        scene.meshes[0].indices = [0, 1, 2].repeat(1001);
        assert!(render(&scene, 512).is_none());
    }

    #[test]
    fn caps_instanced_triangles_independently_of_pixel_work() {
        let mut scene = instances();
        scene.nodes[3].transform = scene.nodes[1].transform;
        assert!(render(&scene, 1).is_some());
        // 2,001,000 triangles, at most one candidate pixel each.
        scene.meshes[0].indices = [0, 1, 2].repeat(1000);
        scene.nodes[2].meshes = vec![0; 2000];
        assert!(render(&scene, 1).is_none());
    }
}
