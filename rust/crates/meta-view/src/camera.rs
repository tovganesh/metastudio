//! From where a molecule is seen, and what is under the mouse.

use std::f32::consts::PI;

use glam::{Quat, Vec2, Vec3, vec3};
use serde::{Deserialize, Serialize};

use crate::Scene;

/// Half heights of the picture that can be reached by zooming, in Å.
const HALF_HEIGHTS: std::ops::RangeInclusive<f32> = 0.05..=1e6;

/// Empty space around a molecule that fits the picture, in Å.
const MARGIN: f32 = 0.5;

/// Parallel projection: distant atoms do not look smaller.
///
/// Sizes are of the picture, in pixels. Positions in it count from its upper left corner.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Camera {
    pub turn: Quat,
    /// The point in the middle of the picture, in Å.
    pub centre: Vec3,
    /// From the middle of the picture to its upper edge, in Å.
    pub half_height: f32,
}

impl Camera {
    /// Whether the numbers can come from this program, and not from a damaged file.
    pub fn is_usable(&self) -> bool {
        self.turn.is_finite()
            && (self.turn.length() - 1.0).abs() < 1e-3
            && self.centre.is_finite()
            && HALF_HEIGHTS.contains(&self.half_height)
    }

    /// Shows the whole scene, however it is turned. `aspect` is the width over the height.
    pub fn fitting(scene: &Scene, aspect: f32) -> Self {
        let (centre, reach) = scene.extent();
        let narrowest = if aspect > 0.0 { aspect.min(1.0) } else { 1.0 };
        Self {
            turn: Quat::IDENTITY,
            centre,
            half_height: within_limits((reach + MARGIN) / narrowest),
        }
    }

    /// Turns the molecule as if the mouse held its front side.
    pub fn dragged(self, pixels: Vec2, size: Vec2) -> Self {
        let angle = pixels * PI / size.y.max(1.0);
        let turn = Quat::from_rotation_y(angle.x) * Quat::from_rotation_x(angle.y);
        Self {
            turn: (turn * self.turn).normalize(),
            ..self
        }
    }

    /// Shifts the molecule with the mouse.
    pub fn moved(self, pixels: Vec2, size: Vec2) -> Self {
        let shift = self.turn.inverse() * vec3(pixels.x, -pixels.y, 0.0);
        Self {
            centre: self.centre - shift / self.pixels_per_angstrom(size),
            ..self
        }
    }

    /// Makes everything larger by `factor`. The point at `at` stays where it is.
    pub fn zoomed(self, factor: f32, at: Vec2, size: Vec2) -> Self {
        if factor.is_nan() {
            return self;
        }
        let half_height = within_limits(self.half_height / factor);
        let from_middle = at - size / 2.0;
        let after = Self {
            half_height,
            ..self
        };
        after.moved(from_middle * (1.0 - self.half_height / half_height), size)
    }

    /// Where a point is seen: pixels from the upper left corner, and how near it is, in Å.
    pub fn project(&self, p: Vec3, size: Vec2) -> Vec3 {
        let seen = self.turn * (p - self.centre);
        let scale = self.pixels_per_angstrom(size);
        vec3(
            size.x / 2.0 + seen.x * scale,
            size.y / 2.0 - seen.y * scale,
            seen.z,
        )
    }

    /// The atom whose ball is seen at a pixel.
    pub fn atom_at(&self, scene: &Scene, pixel: Vec2, size: Vec2) -> Option<usize> {
        let scale = self.pixels_per_angstrom(size);
        let mut nearest: Option<(f32, usize)> = None;
        for (k, ball) in scene.balls.iter().enumerate() {
            let seen = self.project(ball.centre, size);
            let off = seen.truncate().distance(pixel) / scale;
            if off < ball.radius {
                let surface = seen.z + (ball.radius * ball.radius - off * off).sqrt();
                if nearest.is_none_or(|(depth, _)| surface > depth) {
                    nearest = Some((surface, scene.atom_of(k)));
                }
            }
        }
        nearest.map(|(_, atom)| atom)
    }

    /// The atoms whose centres are in the box between two opposite corners, in their order.
    pub fn atoms_in(&self, scene: &Scene, a: Vec2, b: Vec2, size: Vec2) -> Vec<usize> {
        let (low, high) = (a.min(b), a.max(b));
        let inside = |&k: &usize| {
            let seen = self.project(scene.balls[k].centre, size).truncate();
            seen.cmpge(low).all() && seen.cmple(high).all()
        };
        let balls = (0..scene.balls.len()).filter(inside);
        balls.map(|k| scene.atom_of(k)).collect()
    }

    fn pixels_per_angstrom(&self, size: Vec2) -> f32 {
        size.y.max(1.0) / (2.0 * self.half_height)
    }
}

fn within_limits(half_height: f32) -> f32 {
    half_height.clamp(*HALF_HEIGHTS.start(), *HALF_HEIGHTS.end())
}
