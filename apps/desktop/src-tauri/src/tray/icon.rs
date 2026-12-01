//! The menu bar icon's three shapes, drawn at start-up rather than shipped as
//! files. macOS scales a status item's image to 18 pt high, so one 36 px image
//! serves as the @2x image. Every pixel is black: as a template image only its
//! alpha counts, and macOS paints it in the menu bar's own colour.

/// The icon's side in pixels.
pub const SIZE: u32 = 36;

const CENTRE: f32 = 18.0;
const RING_RADIUS: f32 = 11.25;
const RING_STROKE: f32 = 3.6;
const DOT_RADIUS: f32 = 4.8;
const DISC_RADIUS: f32 = 12.75;

/// What the icon shows: nothing going on, a run in progress, or work waiting on a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IconState {
    Idle,
    Running,
    Waiting,
}

/// How much of a pixel lies inside an edge, given how far its centre is inside it.
fn coverage(inside: f32) -> f32 {
    (0.5 + inside).clamp(0.0, 1.0)
}

fn disc(distance: f32, radius: f32) -> f32 {
    coverage(radius - distance)
}

fn ring(distance: f32) -> f32 {
    let half = RING_STROKE / 2.0;
    coverage((distance - (RING_RADIUS - half)).min(RING_RADIUS + half - distance))
}

fn shape(state: IconState, distance: f32) -> f32 {
    match state {
        IconState::Idle => ring(distance),
        IconState::Running => ring(distance).max(disc(distance, DOT_RADIUS)),
        IconState::Waiting => disc(distance, DISC_RADIUS),
    }
}

/// The icon for `state` as RGBA bytes, row by row from the top.
pub fn rgba(state: IconState) -> Vec<u8> {
    let mut buffer = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 + 0.5 - CENTRE;
            let dy = y as f32 + 0.5 - CENTRE;
            let alpha = (shape(state, dx.hypot(dy)) * 255.0).round() as u8;
            buffer.extend_from_slice(&[0, 0, 0, alpha]);
        }
    }
    buffer
}
