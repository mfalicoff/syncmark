//! The X4's buttons: the two ADC ladders polled every [`POLL_MS`], debounced and mapped by
//! `syncmark_core::ladder`, then the same `ButtonDecoder` as the nRF boards (long press,
//! auto-repeat, the 5 s pairing chord). The power button (GPIO3, digital) held for
//! [`POWER_OFF_HOLD_MS`] switches the bookmark off (`power::off`).
//!
//! An ADC cannot wake the CPU on a change, so the ladders are polled; the task sleeps in between
//! (the CPU idles in WFI).
//!
//! | Bookmark | X4 |
//! |---|---|
//! | Up (next page) | Right or Side Down |
//! | Down (previous page) | Left or Side Up |
//! | Sync / hold 1 s: next slot | Confirm |
//! | Pairing: hold Up + Down 5 s | Right + Side Up (or Left + Side Down): one button per ladder |
//! | Power off | hold Power 2 s |

use embassy_time::{Duration, Instant, Timer};
use esp_hal::gpio::Input;
use syncmark_core::buttons::ButtonDecoder;
use syncmark_core::ladder::{self, BUTTONS, Debouncer};

use crate::analog::SharedAnalog;
use crate::app::{AppEvent, EVENTS};
use crate::{clock, power};

/// Ladder poll period; a state counts after `ladder::STABLE_SAMPLES` equal polls (30 ms).
pub const POLL_MS: u64 = 10;
/// Hold the power button this long to switch off.
pub const POWER_OFF_HOLD_MS: u64 = 2000;

#[embassy_executor::task]
pub async fn task(analog: &'static SharedAnalog, mut power_button: Input<'static>) {
    let mut decoder = ButtonDecoder::new();
    let mut debouncer = Debouncer::new();
    let mut held = [false; 4];
    let mut power_since: Option<Instant> = None;
    // A power button still held from the boot that it caused must be let go first.
    let mut power_armed = power_button.is_high();
    let mut next = Instant::now();
    // Diagnostics: the raw readings whenever a ladder changes band, and every few seconds.
    let mut last_keys = (None, None);
    let mut last_heartbeat = Instant::now();
    info!("buttons: polling ladders");
    loop {
        let (raw1, raw2) = analog.lock().await.ladders();
        let now_ms = clock::now_ms();
        let keys = (ladder::ladder1(raw1), ladder::ladder2(raw2));
        if keys != last_keys {
            info!("buttons: raw {} {} -> {:?} {:?}", raw1, raw2, keys.0, keys.1);
            last_keys = keys;
        }
        if last_heartbeat.elapsed() >= Duration::from_secs(5) {
            info!("buttons: idle raw {} {}, power {}", raw1, raw2, if power_button.is_low() { "down" } else { "up" });
            last_heartbeat = Instant::now();
        }
        if let Some(state) = debouncer.sample(ladder::state(raw1, raw2)) {
            for (i, &down) in state.iter().enumerate() {
                if down == held[i] {
                    continue;
                }
                held[i] = down;
                let button = BUTTONS[i];
                let input = if down { decoder.press(button, now_ms) } else { decoder.release(button, now_ms) };
                if let Some(input) = input {
                    info!("buttons: {:?}", input);
                    EVENTS.send(AppEvent::Input(input)).await;
                }
            }
        }
        while let Some(input) = decoder.tick(now_ms) {
            info!("buttons: {:?}", input);
            EVENTS.send(AppEvent::Input(input)).await;
        }

        if power_button.is_low() {
            if power_armed {
                let since = *power_since.get_or_insert(Instant::now());
                if since.elapsed() >= Duration::from_millis(POWER_OFF_HOLD_MS) {
                    power::off(&mut power_button).await;
                    // Still here: nothing to switch off with; wait for the next press.
                    power_armed = false;
                    power_since = None;
                }
            }
        } else {
            power_armed = true;
            power_since = None;
        }

        next += Duration::from_millis(POLL_MS);
        if next < Instant::now() {
            next = Instant::now();
        }
        Timer::at(next).await;
    }
}
