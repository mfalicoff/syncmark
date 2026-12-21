//! Turning button presses into bookmark inputs.
//!
//! The firmware debounces each button and reports clean press / release edges with a timestamp
//! in milliseconds. [`ButtonDecoder`] turns those into [`Input`]s:
//!
//! - Up / Down: one input on press; held for [`REPEAT_DELAY_MS`], they repeat every
//!   [`REPEAT_INTERVAL_MS`].
//! - Sync: a short press (released before [`LONG_PRESS_MS`]) is [`Input::Sync`] on release; held
//!   for [`LONG_PRESS_MS`] it is [`Input::NextSlot`] as soon as the time is reached (so the
//!   reader sees the slot change while still holding), and the release does nothing.
//! - Jump: held for [`LONG_PRESS_MS`], [`Input::Jump`] (the X4's Back key; the 1.54" bookmark has
//!   no such button). A hold, not a press: releasing any other key on the X4's first ladder
//!   passes through Back's band, and a jump moves the page.
//! - Slot: a dedicated next-slot button (DK button 4 on the prototype), [`Input::NextSlot`] on
//!   press.
//! - Up + Down held together for [`PAIR_HOLD_MS`]: [`Input::Pair`] (forget the bonded phone and
//!   advertise for pairing). While both are held, auto-repeat stops, and it stays off until both
//!   are released. The two presses that start the chord still turn the page up and back down,
//!   so the page is unchanged.
//!
//! Timed inputs (long press, repeat) come from [`ButtonDecoder::tick`]; the firmware sleeps until
//! [`ButtonDecoder::deadline`] or the next edge, whichever is first.

use crate::bookmark::Input;

/// Holding Sync this long switches to the next book slot.
pub const LONG_PRESS_MS: u64 = 1000;
/// Holding Up or Down this long starts auto-repeat.
pub const REPEAT_DELAY_MS: u64 = 600;
/// Time between repeats while Up or Down stays held.
pub const REPEAT_INTERVAL_MS: u64 = 200;
/// Holding Up and Down together this long enters pairing mode.
pub const PAIR_HOLD_MS: u64 = 5000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Up,
    Down,
    Sync,
    /// Next slot (prototype convenience; the product uses a long press of Sync).
    Slot,
    /// Jump to the ebook's page ([`Input::Jump`]): the Xteink X4's otherwise unused Back key.
    Jump,
}

impl Button {
    pub const ALL: [Button; 5] = [Button::Up, Button::Down, Button::Sync, Button::Slot, Button::Jump];

    fn index(self) -> usize {
        self as usize
    }
}

/// Debounced button edges in, [`Input`]s out. See the [module docs](self).
#[derive(Clone, Debug, Default)]
pub struct ButtonDecoder {
    /// When each held button went down.
    pressed_at: [Option<u64>; 5],
    /// Next auto-repeat time for Up and Down.
    next_repeat: [Option<u64>; 2],
    /// The current Sync hold already produced its long-press input.
    long_press_done: bool,
    /// Up and Down are both held since this time (the pairing chord).
    chord_since: Option<u64>,
    /// A chord started and Up or Down is still held: no repeats, no second [`Input::Pair`].
    chord_latched: bool,
    /// The current chord already produced [`Input::Pair`].
    chord_done: bool,
    /// The current Jump hold already produced [`Input::Jump`].
    jump_done: bool,
}

impl ButtonDecoder {
    pub const fn new() -> Self {
        Self {
            pressed_at: [None; 5],
            next_repeat: [None; 2],
            long_press_done: false,
            chord_since: None,
            chord_latched: false,
            chord_done: false,
            jump_done: false,
        }
    }

    /// A button went down at `now_ms`. A repeated press without a release is ignored.
    pub fn press(&mut self, button: Button, now_ms: u64) -> Option<Input> {
        let held = &mut self.pressed_at[button.index()];
        if held.is_some() {
            return None;
        }
        *held = Some(now_ms);
        match button {
            Button::Up | Button::Down => {
                let other = if button == Button::Up { Button::Down } else { Button::Up };
                if self.pressed_at[other.index()].is_some() {
                    // Both held: the pairing chord. No repeats until both are released.
                    self.chord_since = Some(now_ms);
                    self.chord_latched = true;
                    self.next_repeat = [None; 2];
                } else if !self.chord_latched {
                    self.next_repeat[button.index()] = Some(now_ms + REPEAT_DELAY_MS);
                }
                Some(if button == Button::Up { Input::Up } else { Input::Down })
            }
            Button::Sync => {
                self.long_press_done = false;
                None
            }
            Button::Slot => Some(Input::NextSlot),
            Button::Jump => {
                self.jump_done = false;
                None
            }
        }
    }

    /// A button went up at `now_ms`. A release without a press is ignored.
    pub fn release(&mut self, button: Button, now_ms: u64) -> Option<Input> {
        let pressed_at = self.pressed_at[button.index()].take()?;
        match button {
            Button::Up | Button::Down => {
                self.next_repeat[button.index()] = None;
                self.chord_since = None;
                if self.pressed_at[Button::Up.index()].is_none() && self.pressed_at[Button::Down.index()].is_none() {
                    self.chord_latched = false;
                    self.chord_done = false;
                }
                None
            }
            Button::Sync if self.long_press_done => None,
            // A long press whose tick was missed still counts as long.
            Button::Sync if now_ms.saturating_sub(pressed_at) >= LONG_PRESS_MS => Some(Input::NextSlot),
            Button::Sync => Some(Input::Sync),
            Button::Slot | Button::Jump => None,
        }
    }

    /// When [`Self::tick`] next has something to report, if anything is held.
    pub fn deadline(&self) -> Option<u64> {
        let long_press = match self.pressed_at[Button::Sync.index()] {
            Some(at) if !self.long_press_done => Some(at + LONG_PRESS_MS),
            _ => None,
        };
        let chord = match self.chord_since {
            Some(at) if !self.chord_done => Some(at + PAIR_HOLD_MS),
            _ => None,
        };
        let jump = match self.pressed_at[Button::Jump.index()] {
            Some(at) if !self.jump_done => Some(at + LONG_PRESS_MS),
            _ => None,
        };
        [long_press, self.next_repeat[0], self.next_repeat[1], chord, jump].into_iter().flatten().min()
    }

    /// Report one timed input due at `now_ms`. Call again until it returns `None`.
    pub fn tick(&mut self, now_ms: u64) -> Option<Input> {
        if let Some(at) = self.chord_since
            && !self.chord_done
            && now_ms >= at + PAIR_HOLD_MS
        {
            self.chord_done = true;
            return Some(Input::Pair);
        }
        if let Some(at) = self.pressed_at[Button::Sync.index()]
            && !self.long_press_done
            && now_ms >= at + LONG_PRESS_MS
        {
            self.long_press_done = true;
            return Some(Input::NextSlot);
        }
        if let Some(at) = self.pressed_at[Button::Jump.index()]
            && !self.jump_done
            && now_ms >= at + LONG_PRESS_MS
        {
            self.jump_done = true;
            return Some(Input::Jump);
        }
        for (i, input) in [(0, Input::Up), (1, Input::Down)] {
            if let Some(due) = self.next_repeat[i]
                && now_ms >= due
            {
                // Repeats missed while busy are not replayed: one per tick, on a fixed cadence.
                self.next_repeat[i] = Some(now_ms.max(due) + REPEAT_INTERVAL_MS);
                return Some(input);
            }
        }
        None
    }

    /// True while any button is down.
    pub fn any_held(&self) -> bool {
        self.pressed_at.iter().any(Option::is_some)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::vec::Vec;

    use super::*;

    /// Run the decoder over `edges` (time, button, down?), ticking at every deadline in between,
    /// up to `end_ms`. Returns (time, input) pairs.
    fn run(edges: &[(u64, Button, bool)], end_ms: u64) -> Vec<(u64, Input)> {
        let mut d = ButtonDecoder::new();
        let mut out = Vec::new();
        let mut edges = edges.iter().peekable();
        loop {
            let next_edge = edges.peek().map(|e| e.0);
            let next_tick = d.deadline();
            let now = match (next_edge, next_tick) {
                (Some(e), Some(t)) => e.min(t),
                (Some(e), None) => e,
                (None, Some(t)) => t,
                (None, None) => break,
            };
            if now > end_ms {
                break;
            }
            if next_tick.is_some_and(|t| t <= now) {
                while let Some(i) = d.tick(now) {
                    out.push((now, i));
                }
            }
            if next_edge == Some(now) {
                let &(t, b, down) = edges.next().unwrap();
                let input = if down { d.press(b, t) } else { d.release(b, t) };
                out.extend(input.map(|i| (t, i)));
            }
        }
        out
    }

    #[test]
    fn short_presses_map_one_to_one() {
        use Button::*;
        let out =
            run(&[(0, Up, true), (80, Up, false), (200, Down, true), (300, Down, false), (400, Sync, true), (550, Sync, false)], 10_000);
        assert_eq!(out, [(0, Input::Up), (200, Input::Down), (550, Input::Sync)]);
    }

    #[test]
    fn long_sync_is_next_slot_while_held_and_release_is_silent() {
        let out = run(&[(0, Button::Sync, true), (3000, Button::Sync, false)], 10_000);
        assert_eq!(out, [(LONG_PRESS_MS, Input::NextSlot)]);
    }

    #[test]
    fn sync_released_just_before_long_press_is_sync() {
        let out = run(&[(0, Button::Sync, true), (LONG_PRESS_MS - 1, Button::Sync, false)], 10_000);
        assert_eq!(out, [(LONG_PRESS_MS - 1, Input::Sync)]);
    }

    #[test]
    fn missed_long_press_tick_still_counts_on_release() {
        let mut d = ButtonDecoder::new();
        assert_eq!(d.press(Button::Sync, 100), None);
        assert_eq!(d.deadline(), Some(100 + LONG_PRESS_MS));
        assert_eq!(d.release(Button::Sync, 1500), Some(Input::NextSlot));
        assert_eq!(d.deadline(), None);
    }

    #[test]
    fn slot_button_is_next_slot_on_press() {
        let out = run(&[(10, Button::Slot, true), (2000, Button::Slot, false)], 10_000);
        assert_eq!(out, [(10, Input::NextSlot)]);
    }

    #[test]
    fn held_up_repeats_after_delay() {
        // Held for 1.5 s: press, then repeats at 600, 800, 1000, 1200, 1400.
        let out = run(&[(0, Button::Up, true), (1500, Button::Up, false)], 10_000);
        let times: Vec<u64> = out.iter().map(|o| o.0).collect();
        assert_eq!(times, [0, 600, 800, 1000, 1200, 1400]);
        assert!(out.iter().all(|o| o.1 == Input::Up));
    }

    #[test]
    fn late_tick_does_not_burst() {
        let mut d = ButtonDecoder::new();
        d.press(Button::Down, 0);
        // The firmware was busy (e.g. a full e-ink refresh) until 2 s.
        assert_eq!(d.tick(2000), Some(Input::Down));
        assert_eq!(d.tick(2000), None, "one repeat, not the 7 that were missed");
        assert_eq!(d.deadline(), Some(2000 + REPEAT_INTERVAL_MS));
    }

    #[test]
    fn duplicate_and_orphan_edges_are_ignored() {
        let mut d = ButtonDecoder::new();
        assert_eq!(d.release(Button::Up, 0), None);
        assert_eq!(d.press(Button::Up, 10), Some(Input::Up));
        assert_eq!(d.press(Button::Up, 20), None);
        assert!(d.any_held());
        assert_eq!(d.release(Button::Up, 30), None);
        assert!(!d.any_held());
        assert_eq!(d.deadline(), None);
    }

    #[test]
    fn holding_up_and_down_enters_pairing_once() {
        use Button::*;
        // Up, then Down 200 ms later, both held 6 s.
        let out = run(&[(0, Up, true), (200, Down, true), (6200, Down, false), (6300, Up, false)], 20_000);
        assert_eq!(out, [(0, Input::Up), (200, Input::Down), (200 + PAIR_HOLD_MS, Input::Pair)], "no repeats, one Pair");
    }

    #[test]
    fn releasing_early_cancels_the_chord() {
        use Button::*;
        let out = run(&[(0, Up, true), (100, Down, true), (3000, Down, false), (9000, Up, false)], 20_000);
        assert_eq!(out, [(0, Input::Up), (100, Input::Down)], "no Pair, and Up does not start repeating after the chord");
    }

    #[test]
    fn chord_counts_from_the_second_button() {
        use Button::*;
        // Up held alone repeats until Down joins at 1000 ms.
        let out = run(&[(0, Up, true), (1000, Down, true), (8000, Up, false), (8000, Down, false)], 20_000);
        let pair: Vec<_> = out.iter().filter(|o| o.1 == Input::Pair).collect();
        assert_eq!(pair, [&(1000 + PAIR_HOLD_MS, Input::Pair)]);
        assert!(out.iter().all(|o| o.0 <= 1000 || o.1 == Input::Pair), "no repeats once both are held: {out:?}");
    }

    #[test]
    fn a_new_chord_after_release_pairs_again() {
        use Button::*;
        let mut d = ButtonDecoder::new();
        d.press(Up, 0);
        d.press(Down, 0);
        assert_eq!(d.tick(PAIR_HOLD_MS), Some(Input::Pair));
        assert_eq!(d.tick(PAIR_HOLD_MS * 2), None);
        assert_eq!(d.deadline(), None);
        d.release(Up, 7000);
        d.release(Down, 7000);
        assert_eq!(d.press(Up, 8000), Some(Input::Up));
        assert_eq!(d.deadline(), Some(8000 + REPEAT_DELAY_MS), "repeat works again after the chord");
        d.press(Down, 8000);
        assert_eq!(d.deadline(), Some(8000 + PAIR_HOLD_MS));
    }

    #[test]
    fn jump_needs_a_hold_and_fires_once() {
        use Button::*;
        // A brief pass through Back's band (another key's release) does nothing.
        assert_eq!(run(&[(0, Jump, true), (60, Jump, false)], 5000), []);
        // Held: one Jump at 1 s, nothing on release, nothing more while held.
        assert_eq!(run(&[(0, Jump, true), (4000, Jump, false)], 8000), [(LONG_PRESS_MS, Input::Jump)]);
        let mut d = ButtonDecoder::new();
        assert_eq!(d.press(Jump, 100), None);
        assert_eq!(d.deadline(), Some(100 + LONG_PRESS_MS));
        assert_eq!(d.tick(100 + LONG_PRESS_MS), Some(Input::Jump));
        assert_eq!(d.deadline(), None);
        assert_eq!(d.release(Jump, 3000), None);
    }

    #[test]
    fn nothing_held_means_no_deadline() {
        let mut d = ButtonDecoder::new();
        assert_eq!(d.deadline(), None);
        assert_eq!(d.tick(1_000_000), None);
    }
}
