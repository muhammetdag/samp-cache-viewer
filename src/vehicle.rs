//! What the game does to a vehicle model before drawing it: paint, wheels, damage parts.

use crate::rw::dff::{DffModel, RenderMesh};
use glam::{Mat4, Vec3};

/// Colour of a material once the game has painted the vehicle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    Fixed([u8; 4]),
    Primary,
    Secondary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    Always,
    WhenIntact,
    WhenDamaged,
    /// Low-detail copy the game only shows far away
    Never,
}

pub fn is_vehicle(model: &DffModel) -> bool {
    model.frames.iter().any(|f| {
        ["chassis_dummy", "chassis", "chassis_vlo"]
            .iter()
            .any(|n| f.name.eq_ignore_ascii_case(n))
    })
}

pub const PRIMARY_MARKER: [u8; 3] = [60, 255, 0];
pub const SECONDARY_MARKER: [u8; 3] = [255, 0, 175];

/// Vehicle materials use fixed marker colours instead of real ones.
pub fn paint_of(color: [u8; 4]) -> Paint {
    match [color[0], color[1], color[2]] {
        PRIMARY_MARKER | [0, 255, 255] => Paint::Primary,
        SECONDARY_MARKER | [255, 0, 255] => Paint::Secondary,
        // Head and tail lights, one marker per corner
        [255, 175, 0] | [0, 255, 200] | [185, 255, 0] | [255, 60, 0] => {
            Paint::Fixed([255, 255, 255, color[3]])
        }
        _ => Paint::Fixed(color),
    }
}

fn strip_suffix_ci<'a>(name: &'a str, suffix: &str) -> Option<&'a str> {
    let at = name.len().checked_sub(suffix.len())?;
    let tail = name.get(at..)?;
    tail.eq_ignore_ascii_case(suffix).then(|| &name[..at])
}

pub fn visibility(model: &DffModel, frame_name: &str) -> Visibility {
    if strip_suffix_ci(frame_name, "_vlo").is_some() {
        return Visibility::Never;
    }
    if strip_suffix_ci(frame_name, "_dam").is_some() {
        return Visibility::WhenDamaged;
    }
    if let Some(base) = strip_suffix_ci(frame_name, "_ok") {
        let has_damaged = model.render_meshes.iter().any(|m| {
            strip_suffix_ci(&m.frame_name, "_dam").is_some_and(|b| b.eq_ignore_ascii_case(base))
        });
        if has_damaged {
            return Visibility::WhenIntact;
        }
    }
    Visibility::Always
}

/// Cars contain one wheel; the game copies it to every other wheel position.
pub fn wheel_copies(model: &DffModel) -> Vec<RenderMesh> {
    let frames = &model.frames;
    let Some(wheel) = frames.iter().find(|f| f.name.eq_ignore_ascii_case("wheel")) else {
        return Vec::new();
    };
    let Some(own_dummy) = usize::try_from(wheel.parent).ok().and_then(|p| frames.get(p)) else {
        return Vec::new();
    };
    let parts: Vec<&RenderMesh> = model
        .render_meshes
        .iter()
        .filter(|m| m.frame_name.eq_ignore_ascii_case("wheel"))
        .collect();

    let is_left = |name: &str| name.as_bytes().get(6).is_some_and(|c| c.eq_ignore_ascii_case(&b'l'));
    let own_left = is_left(&own_dummy.name);
    // Render meshes are Y-up, frame matrices Z-up
    let to_y_up = Mat4::from_rotation_x(-std::f32::consts::FRAC_PI_2);

    let mut copies = Vec::new();
    for (i, dummy) in frames.iter().enumerate() {
        let name = dummy.name.to_ascii_lowercase();
        let is_wheel_dummy = matches!(
            name.as_str(),
            "wheel_lf_dummy" | "wheel_lm_dummy" | "wheel_lb_dummy"
                | "wheel_rf_dummy" | "wheel_rm_dummy" | "wheel_rb_dummy"
        );
        let has_own_wheel = frames.iter().any(|f| {
            f.parent == i as i32 && model.render_meshes.iter().any(|m| m.frame_name == f.name)
        });
        if !is_wheel_dummy || name.eq_ignore_ascii_case(&own_dummy.name) || has_own_wheel {
            continue;
        }
        // Turned around on the other side, so the rim faces outwards
        let turn = if is_left(&name) != own_left {
            Mat4::from_rotation_z(std::f32::consts::PI)
        } else {
            Mat4::IDENTITY
        };
        let moved = to_y_up
            * dummy.world_matrix
            * turn
            * own_dummy.world_matrix.inverse()
            * to_y_up.inverse();
        if !moved.is_finite() {
            continue;
        }
        for part in &parts {
            let mut copy = (*part).clone();
            for v in &mut copy.vertices {
                v.pos = moved.transform_point3(Vec3::from_array(v.pos)).to_array();
                v.normal = moved
                    .transform_vector3(Vec3::from_array(v.normal))
                    .normalize_or_zero()
                    .to_array();
            }
            copies.push(copy);
        }
    }
    copies
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rw::dff::{DffFrame, DffMaterial, DffVertex};

    fn frame(name: &str, parent: i32, world: Vec3) -> DffFrame {
        DffFrame {
            name: name.into(),
            parent,
            local_matrix: Mat4::IDENTITY,
            world_matrix: Mat4::from_translation(world),
        }
    }

    fn mesh(frame_name: &str, pos: [f32; 3]) -> RenderMesh {
        RenderMesh {
            vertices: vec![DffVertex { pos, normal: [1.0, 0.0, 0.0], uv: [0.0; 2], color: [255; 4] }],
            indices: vec![0, 0, 0],
            material: DffMaterial {
                color: [255; 4],
                ambient: 1.0,
                specular: 0.0,
                diffuse: 1.0,
                texture_name: String::new(),
                mask_name: String::new(),
            },
            geometry_index: 0,
            frame_name: frame_name.into(),
        }
    }

    fn car() -> DffModel {
        DffModel {
            rw_version: 0,
            rw_version_str: String::new(),
            frames: vec![
                frame("chassis_dummy", -1, Vec3::ZERO),
                frame("wheel_rf_dummy", 0, Vec3::new(1.0, 2.0, 0.0)),
                frame("wheel", 1, Vec3::new(1.0, 2.0, 0.0)),
                frame("wheel_lf_dummy", 0, Vec3::new(-1.0, 2.0, 0.0)),
                frame("wheel_rb_dummy", 0, Vec3::new(1.0, -2.0, 0.0)),
            ],
            geometries: Vec::new(),
            atomic_count: 0,
            total_vertices: 0,
            total_triangles: 0,
            total_materials: 0,
            texture_names: Vec::new(),
            bbox_min: [0.0; 3],
            bbox_max: [0.0; 3],
            warnings: Vec::new(),
            render_meshes: vec![
                // Rim, 0.1 outside of the right front dummy (Y-up: z = -y)
                mesh("wheel", [1.1, 0.0, -2.0]),
                mesh("door_ok", [0.0; 3]),
                mesh("Door_DAM", [0.0; 3]),
                mesh("exhaust_ok", [0.0; 3]),
                mesh("chassis_vlo", [0.0; 3]),
            ],
        }
    }

    #[test]
    fn wheels_are_copied_with_the_rim_outside() {
        let copies = wheel_copies(&car());
        let near = |a: [f32; 3], b: [f32; 3]| (Vec3::from(a) - Vec3::from(b)).length() < 1e-4;
        assert_eq!(copies.len(), 2);
        assert!(near(copies[0].vertices[0].pos, [-1.1, 0.0, -2.0]), "{:?}", copies[0].vertices);
        assert!(near(copies[0].vertices[0].normal, [-1.0, 0.0, 0.0]));
        assert!(near(copies[1].vertices[0].pos, [1.1, 0.0, 2.0]), "{:?}", copies[1].vertices);
    }

    #[test]
    fn damaged_and_far_parts_are_hidden() {
        let m = car();
        assert!(is_vehicle(&m));
        assert_eq!(visibility(&m, "door_ok"), Visibility::WhenIntact);
        assert_eq!(visibility(&m, "Door_DAM"), Visibility::WhenDamaged);
        // No damaged version, so it stays in both views
        assert_eq!(visibility(&m, "exhaust_ok"), Visibility::Always);
        assert_eq!(visibility(&m, "chassis_vlo"), Visibility::Never);
        assert_eq!(visibility(&m, "şş"), Visibility::Always);
    }

    #[test]
    fn marker_colours_become_paint() {
        assert_eq!(paint_of([60, 255, 0, 255]), Paint::Primary);
        assert_eq!(paint_of([255, 0, 175, 255]), Paint::Secondary);
        assert_eq!(paint_of([255, 60, 0, 191]), Paint::Fixed([255, 255, 255, 191]));
        assert_eq!(paint_of([10, 10, 10, 255]), Paint::Fixed([10, 10, 10, 255]));
    }
}
