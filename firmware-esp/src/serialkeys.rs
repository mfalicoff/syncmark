//! TEST HOOK (feature `serial-keys`, off by default): drive the bookmark from the USB serial
//! port, for tests on a device nobody is pressing buttons on.
//!
//! One command per line (send `\n` after each):
//!
//! | Line | Does |
//! |---|---|
//! | `n` / `p` | Up (next page) / Down (previous page) |
//! | `n12` | Up twelve times, back to back (like holding NEXT) |
//! | `b` | next book slot (a long Sync press) |
//! | `j` | the X4's Back key: jump to the ebook's page |
//! | `r<slot> <page>` | the phone's RemotePage for `slot` (0-based), as the BLE task delivers it |
//! | `f` | a fake sync: exactly the events the BLE task sends the app for a sync with the bonded phone (searching, connected, start, RemotePage for slot 0 if `R<page>` set one, Ack), without the radio |
//! | `R<page>` | the ebook page the next fake sync reports for slot 0 (0: none) |
//! | `L` / `l` | the radio busy (searching) / off again, as the BLE task reports it, with nothing else |
//!
//! Only reads the USB-Serial-JTAG's OUT endpoint FIFO (two registers, no configuration), so the
//! log output and esptool's reset into the ROM bootloader are untouched.

use embassy_time::{Duration, Timer};
use syncmark_core::Input;
use syncmark_core::protocol::{Control, RemotePage};
use syncmark_display::Link;

use crate::app::{AppEvent, EVENTS, SESSION};

/// USB_SERIAL_JTAG on the ESP32-C3 (TRM 30.5): EP1 (`rdwr_byte`) and EP1_CONF
/// (`serial_out_ep_data_avail`, bit 2).
const EP1: *const u32 = 0x6004_3000 as *const u32;
const EP1_CONF: *const u32 = 0x6004_3004 as *const u32;
const DATA_AVAIL: u32 = 1 << 2;

fn read_byte() -> Option<u8> {
    // SAFETY: fixed, always-mapped peripheral registers; reads only.
    unsafe {
        if core::ptr::read_volatile(EP1_CONF) & DATA_AVAIL != 0 { Some(core::ptr::read_volatile(EP1) as u8) } else { None }
    }
}

fn number(s: &[u8]) -> Option<u32> {
    let s = core::str::from_utf8(s).ok()?.trim();
    s.parse().ok()
}

#[embassy_executor::task]
pub async fn task() {
    let mut line = heapless::Vec::<u8, 32>::new();
    let mut fake_remote: u16 = 0;
    info!("serial-keys: ready (n, p, b, j, r<slot> <page>, R<page>, f, L, l)");
    loop {
        while let Some(b) = read_byte() {
            if b != b'\n' && b != b'\r' {
                let _ = line.push(b);
                continue;
            }
            if line.is_empty() {
                continue;
            }
            let (cmd, rest) = (line[0], &line[1..]);
            match cmd {
                b'n' | b'p' => {
                    let input = if cmd == b'n' { Input::Up } else { Input::Down };
                    let times = number(rest).unwrap_or(1).clamp(1, 500);
                    for _ in 0..times {
                        EVENTS.send(AppEvent::Input(input)).await;
                        // The decoder's auto-repeat rate.
                        if times > 1 {
                            Timer::after(Duration::from_millis(200)).await;
                        }
                    }
                }
                b'b' => EVENTS.send(AppEvent::Input(Input::NextSlot)).await,
                b'L' => EVENTS.send(AppEvent::Link(Link::Searching)).await,
                b'l' => EVENTS.send(AppEvent::Link(Link::Off)).await,
                b'j' => EVENTS.send(AppEvent::Input(Input::Jump)).await,
                b'r' => {
                    let text = core::str::from_utf8(rest).unwrap_or("");
                    let mut parts = text.split_whitespace().map(|p| p.parse::<u16>().ok());
                    if let (Some(Some(slot)), Some(Some(page))) = (parts.next(), parts.next()) {
                        EVENTS.send(AppEvent::RemotePage(RemotePage { slot: slot as u8, page })).await;
                    }
                }
                b'R' => fake_remote = number(rest).unwrap_or(0) as u16,
                b'f' => fake_sync(fake_remote).await,
                _ => warn!("serial-keys: unknown command"),
            }
            line.clear();
        }
        Timer::after(Duration::from_millis(20)).await;
    }
}

/// The app-side events of a sync, in the BLE task's order and with a phone's typical gaps.
async fn fake_sync(remote: u16) {
    info!("serial-keys: fake sync");
    EVENTS.send(AppEvent::Link(Link::Searching)).await;
    Timer::after(Duration::from_millis(1500)).await;
    EVENTS.send(AppEvent::Link(Link::Connected)).await;
    Timer::after(Duration::from_millis(800)).await;
    SESSION.reset();
    EVENTS.send(AppEvent::StartSync).await;
    let pending = match SESSION.wait().await {
        Some(session) => session.status().pending,
        None => 0,
    };
    Timer::after(Duration::from_millis(400)).await;
    if remote != 0 {
        EVENTS.send(AppEvent::RemotePage(RemotePage { slot: 0, page: remote })).await;
    }
    Timer::after(Duration::from_millis(100)).await;
    EVENTS.send(AppEvent::Control(Control::Ack { count: pending })).await;
    Timer::after(Duration::from_millis(300)).await;
    EVENTS.send(AppEvent::Link(Link::Off)).await;
}
