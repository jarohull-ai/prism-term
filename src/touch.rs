//! Multi-touch gesture state machine with zero GPU dependencies.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Touch gesture types
#[derive(Clone, Debug, PartialEq)]
pub enum TouchGesture {
    Tap { x: f32, y: f32 },
    DoubleTap { x: f32, y: f32 },
    HorizontalSwipe { dx: f32, velocity_x: f32 },
    HorizontalSwipeEnd { velocity_x: f32 },
    VerticalSwipeScroll { delta_lines: i32 },
    PinchOut,
    PinchIn,
}

/// Individual touch tracking state
struct TouchState {
    start_pos: (f32, f32),
    last_pos: (f32, f32),
    current_pos: (f32, f32),
    start_time: Instant,
    last_time: Instant,
    axis_lock: Option<AxisLock>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AxisLock {
    Horizontal,
    Vertical,
}

/// Multi-touch gesture manager
pub struct TouchManager {
    touches: HashMap<u64, TouchState>,
    last_tap_pos: (f32, f32),
    last_tap_time: Instant,
    pinch_initial_distance: f32,
    pinch_fired: bool,
    scroll_accumulator: f32,
}

impl TouchManager {
    pub fn new() -> Self {
        TouchManager {
            touches: HashMap::new(),
            last_tap_pos: (0.0, 0.0),
            last_tap_time: Instant::now(),
            pinch_initial_distance: 0.0,
            pinch_fired: false,
            scroll_accumulator: 0.0,
        }
    }

    /// Start tracking a new touch
    pub fn on_touch_start(&mut self, id: u64, x: f32, y: f32, now: Instant) {
        self.touches.insert(
            id,
            TouchState {
                start_pos: (x, y),
                last_pos: (x, y),
                current_pos: (x, y),
                start_time: now,
                last_time: now,
                axis_lock: None,
            },
        );

        // Reset pinch when new touch arrives
        if self.touches.len() == 2 {
            self.pinch_initial_distance = 0.0;
            self.pinch_fired = false;

            // Calculate initial pinch distance
            let positions: Vec<_> = self.touches.values().map(|t| t.current_pos).collect();
            if positions.len() == 2 {
                let dx = positions[1].0 - positions[0].0;
                let dy = positions[1].1 - positions[0].1;
                self.pinch_initial_distance = (dx * dx + dy * dy).sqrt();
            }
        }
    }

    /// Process touch movement and return any gestures detected
    pub fn on_touch_move(&mut self, id: u64, x: f32, y: f32, now: Instant) -> Vec<TouchGesture> {
        let mut gestures = Vec::new();

        if let Some(touch) = self.touches.get_mut(&id) {
            let dx = x - touch.start_pos.0;
            let dy = y - touch.start_pos.1;
            let dist = (dx * dx + dy * dy).sqrt();

            // Lock axis if moved >12px and not yet locked
            if dist > 12.0 && touch.axis_lock.is_none() {
                if dx.abs() > dy.abs() {
                    touch.axis_lock = Some(AxisLock::Horizontal);
                } else {
                    touch.axis_lock = Some(AxisLock::Vertical);
                }
            }

            touch.last_pos = touch.current_pos;
            touch.current_pos = (x, y);
            touch.last_time = now;
        }

        // Handle pinch gestures
        if self.touches.len() == 2 {
            let positions: Vec<_> = self.touches.values().map(|t| t.current_pos).collect();
            if positions.len() == 2 {
                let dx = positions[1].0 - positions[0].0;
                let dy = positions[1].1 - positions[0].1;
                let distance = (dx * dx + dy * dy).sqrt();

                if self.pinch_initial_distance > 0.0 && !self.pinch_fired {
                    let ratio = distance / self.pinch_initial_distance;

                    if ratio > 1.3 {
                        gestures.push(TouchGesture::PinchOut);
                        self.pinch_fired = true;
                    } else if ratio < 0.7 {
                        gestures.push(TouchGesture::PinchIn);
                        self.pinch_fired = true;
                    }
                }
            }
        } else if self.touches.len() == 1 && self.touches.contains_key(&id) {
            // Single-touch: generate horizontal/vertical gestures
            if let Some(touch) = self.touches.get(&id) {
                if let Some(lock) = touch.axis_lock {
                    let dt = (now - touch.last_time).as_secs_f32().max(0.001);

                    if lock == AxisLock::Horizontal {
                        let dx = touch.current_pos.0 - touch.start_pos.0;
                        let velocity_x = (touch.current_pos.0 - touch.last_pos.0) / dt;
                        gestures.push(TouchGesture::HorizontalSwipe { dx, velocity_x });
                    } else if lock == AxisLock::Vertical {
                        let dy = touch.current_pos.1 - touch.start_pos.1;

                        self.scroll_accumulator += dy;
                        if self.scroll_accumulator.abs() >= 20.0 {
                            let delta_lines = (self.scroll_accumulator / 20.0).floor() as i32;
                            if delta_lines != 0 {
                                gestures.push(TouchGesture::VerticalSwipeScroll { delta_lines });
                            }
                            self.scroll_accumulator -= delta_lines as f32 * 20.0;
                        }
                    }
                }
            }
        }

        gestures
    }

    /// Process touch end and return any gestures detected
    pub fn on_touch_end(&mut self, id: u64, x: f32, y: f32, now: Instant) -> Vec<TouchGesture> {
        let mut gestures = Vec::new();

        if let Some(touch) = self.touches.remove(&id) {
            let dx = x - touch.start_pos.0;
            let dy = y - touch.start_pos.1;
            let dist = (dx * dx + dy * dy).sqrt();
            let dt = (now - touch.start_time).as_secs_f32();

            // Check for tap vs drag
            if dist < 12.0 && dt < 0.5 {
                // Check for double-tap
                let time_since_last = now - self.last_tap_time;
                let last_dx = x - self.last_tap_pos.0;
                let last_dy = y - self.last_tap_pos.1;
                let last_dist = (last_dx * last_dx + last_dy * last_dy).sqrt();

                if time_since_last < Duration::from_millis(350) && last_dist < 24.0 {
                    gestures.push(TouchGesture::DoubleTap { x, y });
                } else {
                    gestures.push(TouchGesture::Tap { x, y });
                }

                self.last_tap_pos = (x, y);
                self.last_tap_time = now;
            } else if let Some(AxisLock::Horizontal) = touch.axis_lock {
                let velocity_x = (x - touch.last_pos.0) / dt.max(0.016);
                gestures.push(TouchGesture::HorizontalSwipeEnd { velocity_x });
            }
        }

        // Reset pinch if only one or no touches left
        if self.touches.len() <= 1 {
            self.pinch_fired = false;
        }

        gestures
    }

    /// Cancel touch tracking
    pub fn on_touch_cancel(&mut self, id: u64) {
        self.touches.remove(&id);
        if self.touches.len() <= 1 {
            self.pinch_fired = false;
        }
    }

    /// Reset all touch state
    pub fn reset(&mut self) {
        self.touches.clear();
        self.pinch_fired = false;
        self.scroll_accumulator = 0.0;
    }
}

impl Default for TouchManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Smooth inertia coasting for carousel after swipe
pub struct OrbitInertia {
    velocity: f32,
    is_active: bool,
}

impl OrbitInertia {
    pub fn new() -> Self {
        OrbitInertia {
            velocity: 0.0,
            is_active: false,
        }
    }

    /// Kick off inertia with initial velocity
    pub fn kick(&mut self, vel: f32) {
        self.velocity = vel;
        self.is_active = true;
    }

    /// Step inertia forward by time delta, returning current velocity
    pub fn step(&mut self, _dt: f32) -> f32 {
        if !self.is_active {
            return 0.0;
        }

        let friction = 0.95; // Deceleration per frame
        self.velocity *= friction;

        if self.velocity.abs() < 0.01 {
            self.velocity = 0.0;
            self.is_active = false;
        }

        self.velocity
    }

    /// Check if inertia is currently active
    pub fn is_active(&self) -> bool {
        self.is_active
    }

    /// Stop inertia immediately
    pub fn stop(&mut self) {
        self.velocity = 0.0;
        self.is_active = false;
    }
}

impl Default for OrbitInertia {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_single_tap() {
        let mut mgr = TouchManager::new();
        let now = Instant::now();

        mgr.on_touch_start(1, 100.0, 100.0, now);
        let gestures = mgr.on_touch_end(1, 100.0, 100.0, now);

        assert_eq!(gestures.len(), 1);
        assert!(matches!(
            gestures[0],
            TouchGesture::Tap { x: 100.0, y: 100.0 }
        ));
    }

    #[test]
    fn test_double_tap() {
        let mut mgr = TouchManager::new();
        let now = Instant::now();

        // First tap
        mgr.on_touch_start(1, 100.0, 100.0, now);
        mgr.on_touch_end(1, 100.0, 100.0, now);

        // Second tap within 350ms
        let now2 = now + Duration::from_millis(200);
        mgr.on_touch_start(2, 102.0, 102.0, now2);
        let gestures = mgr.on_touch_end(2, 102.0, 102.0, now2);

        assert!(gestures
            .iter()
            .any(|g| matches!(g, TouchGesture::DoubleTap { .. })));
    }

    #[test]
    fn test_horizontal_swipe() {
        let mut mgr = TouchManager::new();
        let now = Instant::now();

        mgr.on_touch_start(1, 100.0, 100.0, now);
        mgr.on_touch_move(1, 120.0, 100.0, now); // Lock horizontal
        mgr.on_touch_move(1, 150.0, 100.0, now); // Continue horizontal
        let gestures = mgr.on_touch_end(1, 150.0, 100.0, now);

        assert!(gestures
            .iter()
            .any(|g| matches!(g, TouchGesture::HorizontalSwipeEnd { .. })));
    }

    #[test]
    fn test_vertical_swipe_scroll() {
        let mut mgr = TouchManager::new();
        let now = Instant::now();

        mgr.on_touch_start(1, 100.0, 100.0, now);
        mgr.on_touch_move(1, 100.0, 120.0, now); // Lock vertical
        mgr.on_touch_move(1, 100.0, 150.0, now); // Continue down
        let gestures = mgr.on_touch_move(1, 100.0, 180.0, now);

        assert!(gestures
            .iter()
            .any(|g| matches!(g, TouchGesture::VerticalSwipeScroll { .. })));
    }

    #[test]
    fn test_pinch_out() {
        let mut mgr = TouchManager::new();
        let now = Instant::now();

        // Two fingers at 100px apart
        mgr.on_touch_start(1, 100.0, 100.0, now);
        mgr.on_touch_start(2, 200.0, 100.0, now);

        // Spread to 150px apart (1.5x ratio > 1.3)
        let gestures = mgr.on_touch_move(1, 75.0, 100.0, now);
        let gestures2 = mgr.on_touch_move(2, 225.0, 100.0, now);

        let all_gestures = [gestures, gestures2].concat();
        assert!(all_gestures
            .iter()
            .any(|g| matches!(g, TouchGesture::PinchOut)));
    }

    #[test]
    fn test_pinch_in() {
        let mut mgr = TouchManager::new();
        let now = Instant::now();

        // Two fingers at 200px apart
        mgr.on_touch_start(1, 50.0, 100.0, now);
        mgr.on_touch_start(2, 250.0, 100.0, now);

        // Pinch to 100px apart (0.5x ratio < 0.7)
        let gestures = mgr.on_touch_move(1, 100.0, 100.0, now);
        let gestures2 = mgr.on_touch_move(2, 200.0, 100.0, now);

        let all_gestures = [gestures, gestures2].concat();
        assert!(all_gestures
            .iter()
            .any(|g| matches!(g, TouchGesture::PinchIn)));
    }

    #[test]
    fn test_orbit_inertia() {
        let mut inertia = OrbitInertia::new();
        assert!(!inertia.is_active());

        inertia.kick(1.0);
        assert!(inertia.is_active());

        let vel1 = inertia.step(0.016); // ~60fps frame
        let vel2 = inertia.step(0.016);

        assert!(vel1 > vel2); // Velocity decreases
        assert!(vel1 < 1.0); // Friction applied
    }

    #[test]
    fn test_orbit_inertia_stop() {
        let mut inertia = OrbitInertia::new();
        inertia.kick(1.0);
        inertia.stop();

        assert!(!inertia.is_active());
        assert_eq!(inertia.step(0.016), 0.0);
    }
}
