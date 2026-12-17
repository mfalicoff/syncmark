//! Text log lines over the ESP32-C3's USB-Serial-JTAG (esp-println, `jtag-serial`):
//! `[seconds.millis] LEVEL message`, the same format as the EN04 and Renode builds.
//!
//! The USB-Serial-JTAG is a fixed-function peripheral on GPIO18 / GPIO19; this firmware never
//! reconfigures those pins, so the port (and esptool's reset into the ROM bootloader through it)
//! works whatever the firmware does. With no terminal reading, esp-println drops the output
//! after a short timeout instead of blocking.

use core::fmt::Write;

use embassy_time::Instant;

pub type Line = heapless::String<256>;

pub fn log(level: &str, args: core::fmt::Arguments<'_>) {
    let mut line = Line::new();
    let ms = Instant::now().as_millis();
    let _ = write!(line, "[{:>4}.{:03}] {} ", ms / 1000, ms % 1000, level);
    let _ = line.write_fmt(args);
    let _ = line.push_str("\r\n");
    esp_println::print!("{}", line.as_str());
}

/// DIAGNOSTIC (temporary): forwards the `log` crate (TrouBLE's SMP trace) into these lines.
struct Forward;

impl log::Log for Forward {
    fn enabled(&self, m: &log::Metadata<'_>) -> bool {
        let t = m.target();
        if t.starts_with("trouble_host::security_manager") || t.starts_with("trouble_host::connection") {
            true
        } else if t.starts_with("trouble_host") {
            m.level() <= log::Level::Info
        } else {
            m.level() <= log::Level::Warn
        }
    }
    fn log(&self, r: &log::Record<'_>) {
        if self.enabled(r.metadata()) {
            log(r.level().as_str(), format_args!("{}: {}", r.target(), r.args()));
        }
    }
    fn flush(&self) {}
}

static FORWARD: Forward = Forward;

pub fn init_forward() {
    // SAFETY: called once, first thing in `main`, before any other task runs.
    unsafe {
        let _ = log::set_logger_racy(&FORWARD);
        log::set_max_level_racy(log::LevelFilter::Trace);
    }
}
