//! Renode build: text logs on UARTE0 and a loopback "phone".
//!
//! Renode's nRF52840 model has no SAADC or NVMC and only an initial BLE radio model, so this build
//! leaves the SoftDevice Controller out. The rest (buttons, state machine, flash layout, display
//! driver, refresh policy, sync session) is the same code as on the DK.

use core::cell::RefCell;
use core::fmt::Write;

use embassy_nrf::uarte::UarteTx;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Instant, Timer};
use syncmark_core::protocol::{self, Control, MAX_FRAME};
use syncmark_display::Link;

use crate::app::{AppEvent, EVENTS, SESSION, SYNC_REQUEST, SharedBookmark};

static UART: Mutex<CriticalSectionRawMutex, RefCell<Option<UarteTx<'static>>>> = Mutex::new(RefCell::new(None));

pub fn init_log(uart: UarteTx<'static>) {
    UART.lock(|u| *u.borrow_mut() = Some(uart));
}

/// One log line: `[seconds.millis] LEVEL message`.
pub fn log(level: &str, args: core::fmt::Arguments<'_>) {
    let mut line: heapless::String<160> = heapless::String::new();
    let ms = Instant::now().as_millis();
    let _ = write!(line, "[{:>4}.{:03}] {} ", ms / 1000, ms % 1000, level);
    let _ = line.write_fmt(args);
    let _ = line.push_str("\r\n");
    UART.lock(|u| {
        if let Some(uart) = u.borrow_mut().as_mut() {
            let _ = uart.blocking_write(line.as_bytes());
        }
    });
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    log("PANIC", format_args!("{}", info));
    loop {
        cortex_m::asm::wfe();
    }
}

/// Stands in for the BLE link: on a Sync request it "connects", logs every frame as hex and
/// acknowledges all events, as the companion app would.
#[embassy_executor::task]
pub async fn link_task(bookmark: &'static SharedBookmark) {
    loop {
        SYNC_REQUEST.wait().await;
        EVENTS.send(AppEvent::Link(Link::Searching)).await;
        Timer::after_millis(500).await;
        EVENTS.send(AppEvent::Link(Link::Connected)).await;

        SESSION.reset();
        EVENTS.send(AppEvent::StartSync).await;
        let control = match SESSION.wait().await {
            Some(sync) => {
                let per_frame = protocol::EVENTS_PER_FRAME;
                let mut buf = [0u8; MAX_FRAME];
                for index in 0..sync.frame_count(per_frame) {
                    let bm = bookmark.lock().await;
                    let Some(frame) = sync.frame(&bm, index, per_frame, &mut buf) else { break };
                    log_frame(index, frame);
                }
                Control::Ack { count: sync.status().pending }
            }
            None => Control::SyncFailed,
        };
        Timer::after_millis(200).await;
        info!(
            "sim link: ack {}",
            match control {
                Control::Ack { count } => count,
                Control::SyncFailed => 0,
            }
        );
        EVENTS.send(AppEvent::Control(control)).await;
        EVENTS.send(AppEvent::Link(Link::Off)).await;
    }
}

fn log_frame(index: usize, frame: &[u8]) {
    let mut hex: heapless::String<128> = heapless::String::new();
    for b in frame.iter().take(60) {
        let _ = write!(hex, "{:02x}", b);
    }
    let more = if frame.len() > 60 { "..." } else { "" };
    info!("sim link: frame {} ({} bytes) {}{}", index, frame.len(), hex.as_str(), more);
}
