//! The Xteink X4's buttons: two resistor ladders read by the ESP32-C3's ADC, turned into the
//! bookmark's [`Button`]s.
//!
//! Six buttons share two ADC pins; each button pulls its pin to a different voltage, and only
//! one button per ladder can be told apart at a time (two pressed together read as the lower
//! one). From CrossPoint Reader / FreeInk SDK `InputManager` (12-bit raw readings at 11 dB
//! attenuation, recorded on real devices; band `i` is `ranges[i + 1] < v <= ranges[i]`):
//!
//! | Pin | Button | Recorded | Band |
//! |---|---|---|---|
//! | GPIO1 | Back | 3470-3597 | 3101..=3900 |
//! | GPIO1 | Confirm | 2655-2760 | 2091..=3100 |
//! | GPIO1 | Left | 1470-1530 | 751..=2090 |
//! | GPIO1 | Right | 3-6 | 0..=750 |
//! | GPIO2 | Side Up | 2205-2300 | 1121..=3900 |
//! | GPIO2 | Side Down | 3-6 | 0..=1120 |
//!
//! Idle reads near 4095 (above 3900: no button).
//!
//! **Mapping** (CrossPoint's default page-turn buttons; the user guide's "Previous Page: Left or
//! Side Up, Next Page: Right or Side Down"):
//!
//! | Bookmark | X4 buttons |
//! |---|---|
//! | Up (next page; hold to repeat) | Right (front) **or** Side Down |
//! | Down (previous page) | Left (front) **or** Side Up |
//! | Sync (hold 1 s: next book slot) | Confirm (front) |
//! | Jump to the ebook's page | Back (front) |
//! | (firmware) | Power is a digital pin, handled by the firmware |
//!
//! The core's pairing chord (Up + Down held 5 s) therefore needs one "next" and one "back" button
//! **on different ladders**: Right + Side Up, or Left + Side Down. Right + Left (one ladder)
//! reads as Right alone, and Side Up + Side Down reads as Side Down alone.
//!
//! While a button is released its pin rises through the bands of the buttons above it, so a
//! state counts only after [`STABLE_SAMPLES`] identical readings ([`Debouncer`]).

use crate::buttons::Button;

/// Above this, no button on the ladder is pressed.
pub const NO_BUTTON: u16 = 3900;
/// GPIO1 band edges (FreeInk `ADC_RANGES_1`).
pub const LADDER1_EDGES: [u16; 3] = [3100, 2090, 750];
/// GPIO2 band edge (FreeInk `ADC_RANGES_2`).
pub const LADDER2_EDGE: u16 = 1120;
/// Identical consecutive samples before a change counts (at the firmware's 10 ms poll: 30 ms).
pub const STABLE_SAMPLES: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Back,
    Confirm,
    Left,
    Right,
    SideUp,
    SideDown,
}

/// The button on ladder 1 (GPIO1) for a raw reading.
pub fn ladder1(raw: u16) -> Option<Key> {
    match raw {
        r if r > NO_BUTTON => None,
        r if r > LADDER1_EDGES[0] => Some(Key::Back),
        r if r > LADDER1_EDGES[1] => Some(Key::Confirm),
        r if r > LADDER1_EDGES[2] => Some(Key::Left),
        _ => Some(Key::Right),
    }
}

/// The button on ladder 2 (GPIO2) for a raw reading.
pub fn ladder2(raw: u16) -> Option<Key> {
    match raw {
        r if r > NO_BUTTON => None,
        r if r > LADDER2_EDGE => Some(Key::SideUp),
        _ => Some(Key::SideDown),
    }
}

/// The bookmark button an X4 button acts as.
pub fn button(key: Key) -> Option<Button> {
    match key {
        Key::Right | Key::SideDown => Some(Button::Up),
        Key::Left | Key::SideUp => Some(Button::Down),
        Key::Confirm => Some(Button::Sync),
        Key::Back => Some(Button::Jump),
    }
}

/// The bookmark buttons the X4 drives, in the order of [`State`].
pub const BUTTONS: [Button; 4] = [Button::Up, Button::Down, Button::Sync, Button::Jump];

/// Which of [`BUTTONS`] are held.
pub type State = [bool; 4];

/// Held bookmark buttons for one reading of each ladder.
pub fn state(raw1: u16, raw2: u16) -> State {
    let mut held = [false; 4];
    for key in [ladder1(raw1), ladder2(raw2)].into_iter().flatten() {
        if let Some(b) = button(key)
            && let Some(i) = BUTTONS.iter().position(|&x| x == b)
        {
            held[i] = true;
        }
    }
    held
}

/// Accepts a new [`State`] after [`STABLE_SAMPLES`] identical readings in a row.
#[derive(Clone, Copy, Debug, Default)]
pub struct Debouncer {
    stable: State,
    candidate: State,
    count: u8,
}

impl Debouncer {
    pub const fn new() -> Self {
        Self { stable: [false; 4], candidate: [false; 4], count: 0 }
    }

    /// The accepted state.
    pub fn stable(&self) -> State {
        self.stable
    }

    /// Feed one sample; returns the new accepted state when it changes.
    pub fn sample(&mut self, sample: State) -> Option<State> {
        if sample == self.stable {
            self.count = 0;
            self.candidate = sample;
            return None;
        }
        if sample == self.candidate {
            self.count = self.count.saturating_add(1);
        } else {
            self.candidate = sample;
            self.count = 1;
        }
        if self.count >= STABLE_SAMPLES {
            self.stable = sample;
            self.count = 0;
            return Some(sample);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recorded_readings_land_in_their_bands() {
        // CrossPoint's three recorded rows and averages.
        for (raw, key) in [(3597, Key::Back), (3470, Key::Back), (3512, Key::Back), (2760, Key::Confirm), (2655, Key::Confirm), (2694, Key::Confirm)] {
            assert_eq!(ladder1(raw), Some(key), "{raw}");
        }
        for raw in [1530, 1480, 1470, 1493] {
            assert_eq!(ladder1(raw), Some(Key::Left));
        }
        for raw in [0, 3, 5, 6] {
            assert_eq!(ladder1(raw), Some(Key::Right));
            assert_eq!(ladder2(raw), Some(Key::SideDown));
        }
        for raw in [2300, 2222, 2205, 2242] {
            assert_eq!(ladder2(raw), Some(Key::SideUp));
        }
        for raw in [3901, 4000, 4095] {
            assert_eq!(ladder1(raw), None);
            assert_eq!(ladder2(raw), None);
        }
    }

    #[test]
    fn band_edges_follow_crosspoint() {
        assert_eq!(ladder1(3900), Some(Key::Back));
        assert_eq!(ladder1(3100), Some(Key::Confirm));
        assert_eq!(ladder1(3101), Some(Key::Back));
        assert_eq!(ladder1(2090), Some(Key::Left));
        assert_eq!(ladder1(750), Some(Key::Right));
        assert_eq!(ladder1(751), Some(Key::Left));
        assert_eq!(ladder2(1120), Some(Key::SideDown));
        assert_eq!(ladder2(1121), Some(Key::SideUp));
    }

    #[test]
    fn mapping_to_bookmark_buttons() {
        const IDLE: u16 = 4095;
        assert_eq!(state(IDLE, IDLE), [false, false, false, false]);
        assert_eq!(state(5, IDLE), [true, false, false, false], "Right: next page");
        assert_eq!(state(IDLE, 5), [true, false, false, false], "Side Down: next page");
        assert_eq!(state(1490, IDLE), [false, true, false, false], "Left: previous page");
        assert_eq!(state(IDLE, 2240), [false, true, false, false], "Side Up: previous page");
        assert_eq!(state(2690, IDLE), [false, false, true, false], "Confirm: sync");
        assert_eq!(state(3510, IDLE), [false, false, false, true], "Back: jump to the ebook's page");
        // The pairing chord across the two ladders.
        assert_eq!(state(5, 2240), [true, true, false, false], "Right + Side Up");
        assert_eq!(state(1490, 5), [true, true, false, false], "Left + Side Down");
        assert_eq!(state(2690, 5), [true, false, true, false]);
    }

    #[test]
    fn debouncer_needs_stable_samples() {
        let mut d = Debouncer::new();
        let up = [true, false, false, false];
        let none = [false; 4];
        assert_eq!(d.sample(up), None);
        assert_eq!(d.sample(up), None);
        assert_eq!(d.sample(up), Some(up));
        assert_eq!(d.sample(up), None, "no repeat of the same state");
        assert_eq!(d.stable(), up);

        // Release passes through other bands (Right -> Left -> Confirm -> Back -> idle). Back is
        // crossed only briefly; Jump needs a 1 s hold (`buttons`).
        assert_eq!(d.sample([false, true, false, false]), None);
        assert_eq!(d.sample([false, false, true, false]), None);
        assert_eq!(d.sample(none), None);
        assert_eq!(d.sample(none), None);
        assert_eq!(d.sample(none), Some(none));
        assert_eq!(d.stable(), none);
    }

    #[test]
    fn a_glitch_back_to_the_stable_state_resets_the_count() {
        let mut d = Debouncer::new();
        let up = [true, false, false, false];
        assert_eq!(d.sample(up), None);
        assert_eq!(d.sample(up), None);
        assert_eq!(d.sample([false; 4]), None);
        assert_eq!(d.sample(up), None);
        assert_eq!(d.sample(up), None);
        assert_eq!(d.sample(up), Some(up));
    }
}
