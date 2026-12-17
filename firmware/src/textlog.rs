//! Text log lines, for builds without a debug probe: `[seconds.millis] LEVEL message`.
//!
//! - Renode build (`sim`): written straight to UARTE0, which Renode shows and the Robot tests
//!   read.
//! - EN04 (`usb`): queued for the USB CDC-ACM serial port (`usb::LOG`); lines are dropped,
//!   never waited for, when no terminal reads them.

use core::fmt::Write;

use embassy_time::Instant;
use syncmark_core::protocol;

/// One log line. Room for a full sync frame as hex (`sim::log_frame`) plus the prefix.
pub type Line = heapless::String<{ 2 * protocol::MAX_FRAME + 64 }>;

pub fn log(level: &str, args: core::fmt::Arguments<'_>) {
    let mut line = Line::new();
    let ms = Instant::now().as_millis();
    let _ = write!(line, "[{:>4}.{:03}] {} ", ms / 1000, ms % 1000, level);
    let _ = line.write_fmt(args);
    let _ = line.push_str("\r\n");
    sink::write(line.as_bytes());
}

#[cfg(feature = "sim")]
mod sink {
    use core::cell::RefCell;

    use embassy_nrf::uarte::UarteTx;
    use embassy_sync::blocking_mutex::Mutex;
    use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;

    static UART: Mutex<CriticalSectionRawMutex, RefCell<Option<UarteTx<'static>>>> = Mutex::new(RefCell::new(None));

    pub fn init(uart: UarteTx<'static>) {
        UART.lock(|u| *u.borrow_mut() = Some(uart));
    }

    pub fn write(bytes: &[u8]) {
        UART.lock(|u| {
            if let Some(uart) = u.borrow_mut().as_mut() {
                let _ = uart.blocking_write(bytes);
            }
        });
    }
}

#[cfg(feature = "sim")]
pub use sink::init as init_uart;

#[cfg(all(feature = "usb", not(feature = "sim")))]
mod sink {
    pub fn write(bytes: &[u8]) {
        crate::usb::queue_log(bytes);
    }
}

#[cfg(feature = "sim")]
#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    log("PANIC", format_args!("{}", info));
    loop {
        cortex_m::asm::wfe();
    }
}

#[cfg(all(feature = "usb", not(feature = "sim")))]
pub use last_panic::take as take_last_panic;

/// No probe, and USB cannot be flushed from a panic: the message is kept in RAM that survives a
/// reset (`.uninit`, not zeroed at boot), then the chip resets so the bookmark comes back by
/// itself, and the next boot logs it. The record carries a magic and a checksum: if the UF2
/// bootloader, which runs between the reset and the firmware, used that RAM, it is simply not
/// shown (**unverified** whether it survives on the EN04). A double tap on reset still reaches
/// the bootloader even if the firmware panics in a loop.
#[cfg(all(feature = "usb", not(feature = "sim")))]
mod last_panic {
    use core::fmt::Write;
    use core::mem::MaybeUninit;
    use core::ptr::addr_of_mut;

    const MAGIC: u32 = 0x5041_4e43; // "PANC"
    const LEN: usize = 160;

    struct Record {
        magic: u32,
        check: u32,
        len: u32,
        text: [u8; LEN],
    }

    #[unsafe(link_section = ".uninit.syncmark_panic")]
    static mut RECORD: MaybeUninit<Record> = MaybeUninit::uninit();

    fn checksum(len: u32, text: &[u8]) -> u32 {
        text.iter().fold(len.wrapping_mul(0x9E37_79B9), |h, &b| h.rotate_left(5) ^ u32::from(b))
    }

    struct Buf<'a> {
        text: &'a mut [u8; LEN],
        len: usize,
    }

    impl Write for Buf<'_> {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            for &b in s.as_bytes() {
                if self.len == LEN {
                    break;
                }
                // Keep the record printable on one line.
                self.text[self.len] = if b == b'\n' || b == b'\r' { b' ' } else { b };
                self.len += 1;
            }
            Ok(())
        }
    }

    #[panic_handler]
    fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
        // SAFETY: single core, interrupts are irrelevant: we never return, and nothing else
        // touches RECORD until the next boot.
        let record = unsafe { (*addr_of_mut!(RECORD)).as_mut_ptr() };
        unsafe {
            let mut text = [0u8; LEN];
            let mut buf = Buf { text: &mut text, len: 0 };
            let _ = write!(buf, "{}", info);
            let len = buf.len as u32;
            (*record).text = text;
            (*record).len = len;
            (*record).check = checksum(len, &text[..len as usize]);
            (*record).magic = MAGIC;
        }
        cortex_m::peripheral::SCB::sys_reset()
    }

    /// The previous run's panic message, once (cleared by reading it).
    pub fn take() -> Option<heapless::String<LEN>> {
        // SAFETY: called once from main before any task runs; any bit pattern is a valid Record
        // (plain integers and bytes), and it is only trusted after the magic and checksum match.
        unsafe {
            let record = &mut *(*addr_of_mut!(RECORD)).as_mut_ptr();
            if record.magic != MAGIC {
                return None;
            }
            record.magic = 0;
            let len = (record.len as usize).min(LEN);
            if record.len as usize != len || record.check != checksum(record.len, &record.text[..len]) {
                return None;
            }
            let bytes = &record.text[..len];
            // A message cut in the middle of a character keeps its valid start.
            let text = match core::str::from_utf8(bytes) {
                Ok(text) => text,
                Err(e) => core::str::from_utf8(&bytes[..e.valid_up_to()]).ok()?,
            };
            heapless::String::try_from(text).ok()
        }
    }
}
