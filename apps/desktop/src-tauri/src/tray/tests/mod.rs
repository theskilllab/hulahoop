use super::icon::{rgba, IconState};

const STATES: [IconState; 3] = [IconState::Idle, IconState::Running, IconState::Waiting];

fn alpha(buffer: &[u8], x: usize, y: usize) -> u8 {
    buffer[(y * 36 + x) * 4 + 3]
}

#[test]
fn every_icon_is_36_pixels_square() {
    for state in STATES {
        assert_eq!(rgba(state).len(), 36 * 36 * 4, "{state:?}");
    }
}

// A template image is drawn by its alpha alone, so every pixel is black.
#[test]
fn every_icon_is_black_with_alpha() {
    for state in STATES {
        let buffer = rgba(state);
        assert!(
            buffer.chunks(4).all(|pixel| pixel[..3] == [0, 0, 0]),
            "{state:?}"
        );
    }
}

#[test]
fn the_corners_are_transparent() {
    for state in STATES {
        let buffer = rgba(state);
        for (x, y) in [(0, 0), (35, 0), (0, 35), (35, 35)] {
            assert_eq!(alpha(&buffer, x, y), 0, "{state:?} at ({x}, {y})");
        }
    }
}

#[test]
fn only_idle_has_an_empty_centre() {
    assert_eq!(alpha(&rgba(IconState::Idle), 18, 18), 0);
    assert_eq!(alpha(&rgba(IconState::Running), 18, 18), 255);
    assert_eq!(alpha(&rgba(IconState::Waiting), 18, 18), 255);
}

#[test]
fn idle_and_running_draw_the_ring() {
    assert_eq!(alpha(&rgba(IconState::Idle), 18, 7), 255);
    assert_eq!(alpha(&rgba(IconState::Running), 18, 7), 255);
}

// Between the running dot and the ring there is a gap; the waiting disc fills it.
#[test]
fn only_waiting_fills_the_gap_inside_the_ring() {
    assert_eq!(alpha(&rgba(IconState::Idle), 18, 11), 0);
    assert_eq!(alpha(&rgba(IconState::Running), 18, 11), 0);
    assert_eq!(alpha(&rgba(IconState::Waiting), 18, 11), 255);
}

#[test]
fn the_summary_state_names_the_icon() {
    for (name, state) in [
        ("idle", IconState::Idle),
        ("running", IconState::Running),
        ("waiting", IconState::Waiting),
    ] {
        let parsed: IconState = serde_json::from_value(serde_json::json!(name)).unwrap();
        assert_eq!(parsed, state, "{name}");
    }
}
