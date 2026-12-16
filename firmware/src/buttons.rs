//! The DK's buttons: debounce, then `syncmark_core::buttons::ButtonDecoder`.
//!
//! The task sleeps on GPIO SENSE / PORT events (the low-power way to wake on a pin) or on the
//! decoder's next deadline (long press, auto-repeat). No polling.

#[cfg(feature = "ble")]
use embassy_futures::select::select4;
use embassy_futures::select::{Either, select};
use embassy_nrf::gpio::Input;
use embassy_time::Timer;
use syncmark_core::buttons::{Button, ButtonDecoder};

use crate::app::{AppEvent, EVENTS};
use crate::clock;

/// Contacts settle within this after an edge (typical tactile switch bounce is < 10 ms).
const DEBOUNCE_MS: u64 = 20;

/// DK buttons 1-4: Up, Down, Sync, Slot. Active low with internal pull-ups.
#[cfg_attr(feature = "sim", allow(unused_mut))]
#[embassy_executor::task]
pub async fn task(mut pins: [Input<'static>; 4]) {
    let mut decoder = ButtonDecoder::new();
    let mut pressed = [false; 4];
    loop {
        #[cfg(feature = "ble")]
        let edge = {
            let [up, down, sync, slot] = &mut pins;
            select4(up.wait_for_any_edge(), down.wait_for_any_edge(), sync.wait_for_any_edge(), slot.wait_for_any_edge())
        };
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
                let button = Button::ALL[i];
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
