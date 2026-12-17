//! The board's buttons: debounce, then `syncmark_core::buttons::ButtonDecoder`.
//!
//! The task sleeps on GPIO SENSE / PORT events (the low-power way to wake on a pin) or on the
//! decoder's next deadline (long press, auto-repeat). No polling.
//!
//! DK: buttons 1-4 are Up, Down, Sync, Slot. EN04: KEY1-KEY3 are Up, Down, Sync (no slot button:
//! hold Sync 1 s). Both: hold Up + Down 5 s to pair. The order is `board::BUTTONS`.

#[cfg(feature = "ble")]
use embassy_futures::select::select_array;
use embassy_futures::select::{Either, select};
use embassy_nrf::gpio::Input;
use embassy_time::Timer;
use syncmark_core::buttons::ButtonDecoder;

use crate::app::{AppEvent, EVENTS};
use crate::board::{BUTTON_COUNT, BUTTONS};
use crate::clock;

/// Contacts settle within this after an edge (typical tactile switch bounce is < 10 ms).
const DEBOUNCE_MS: u64 = 20;

/// Active low (internal pull-ups; the EN04 also has 10k external ones).
#[cfg_attr(feature = "sim", allow(unused_mut))]
#[embassy_executor::task]
pub async fn task(mut pins: [Input<'static>; BUTTON_COUNT]) {
    let mut decoder = ButtonDecoder::new();
    let mut pressed = [false; BUTTON_COUNT];
    loop {
        #[cfg(feature = "ble")]
        let edge = select_array(pins.each_mut().map(|pin| pin.wait_for_any_edge()));
        #[cfg(feature = "sim")]
        let edge = crate::sim::wait_for_button_change(&pins, &pressed);
        let by_edge = match decoder.deadline() {
            Some(due) => matches!(select(edge, Timer::at(clock::instant_ms(due))).await, Either::First(_)),
            None => {
                edge.await;
                true
            }
        };

        if by_edge {
            let edge_ms = clock::now_ms();
            Timer::after_millis(DEBOUNCE_MS).await;
            for (i, pin) in pins.iter().enumerate() {
                let down = pin.is_low();
                if down == pressed[i] {
                    continue;
                }
                pressed[i] = down;
                let button = BUTTONS[i];
                let input = if down { decoder.press(button, edge_ms) } else { decoder.release(button, edge_ms) };
                if let Some(input) = input {
                    EVENTS.send(AppEvent::Input(input)).await;
                }
            }
        }

        let now = clock::now_ms();
        while let Some(input) = decoder.tick(now) {
            EVENTS.send(AppEvent::Input(input)).await;
        }
    }
}
