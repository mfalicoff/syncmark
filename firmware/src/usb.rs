//! Logs over USB CDC-ACM serial (embassy-usb), for the EN04 where there is no debug probe.
//!
//! The XIAO's USB-C port shows up as a serial port (`/dev/ttyACM0` on Linux) when the
//! firmware runs; open it with any terminal (`picocom /dev/ttyACM0`, the baud rate is ignored)
//! and the text log lines (`textlog`) stream out. Lines logged before a terminal is open are
//! kept (up to [`LOG_BUFFER`] bytes), newer ones are dropped and counted while nobody reads.
//!
//! **Low power when unplugged:** the USB peripheral only runs while VBUS is present. The POWER
//! peripheral's USBDETECTED / USBREMOVED / USBPWRRDY events (shared CLOCK_POWER interrupt, also
//! MPSL's clock interrupt) drive embassy-nrf's VBUS detection, which enables USBD when the cable
//! is plugged in and disables it when it is pulled. The crystal oscillator (HFXO), which USBD
//! needs, is requested through MPSL (which owns the clocks) only while VBUS is there
//! ([`hfxo_task`]). Unplugged, both tasks sleep on their signals: no polling, no clock.
//!
//! **Back to the bootloader from the serial port:** setting the port to 1200 baud and closing
//! it (the Arduino "1200 bps touch": `stty -F /dev/ttyACM0 1200`) restarts into the UF2
//! bootloader, as if reset had been double-tapped.

use core::sync::atomic::{AtomicU32, Ordering};

use embassy_futures::join::join3;
use embassy_nrf::interrupt::typelevel::{CLOCK_POWER, Handler};
use embassy_nrf::usb::Driver;
use embassy_nrf::usb::vbus_detect::HardwareVbusDetect;
use embassy_nrf::{Peri, pac, peripherals};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::pipe::Pipe;
use embassy_sync::signal::Signal;
use embassy_usb::class::cdc_acm::{CdcAcmClass, ControlChanged, Receiver, Sender, State};
use embassy_usb::{Builder, Config, UsbDevice};
use nrf_sdc::mpsl::MultiprotocolServiceLayer;
use static_cell::StaticCell;

use crate::Irqs;

/// Bytes of log kept while no terminal reads them.
pub const LOG_BUFFER: usize = 4096;

static LOG: Pipe<CriticalSectionRawMutex, LOG_BUFFER> = Pipe::new();
/// Lines dropped because the buffer was full.
static DROPPED: AtomicU32 = AtomicU32::new(0);
/// VBUS came (true: the USB regulator's output is ready) or went (false).
static VBUS: Signal<CriticalSectionRawMutex, bool> = Signal::new();

/// The Adafruit / Seeed bootloader's GPREGRET magic for "start in UF2 mode".
const DFU_MAGIC_UF2_RESET: u8 = 0x57;

type UsbDriver = Driver<'static, HardwareVbusDetect>;

/// Queue one log line (whole or not at all). Never blocks.
pub fn queue_log(line: &[u8]) {
    if LOG.free_capacity() < line.len() {
        DROPPED.fetch_add(1, Ordering::Relaxed);
        return;
    }
    let mut rest = line;
    while !rest.is_empty() {
        match LOG.try_write(rest) {
            Ok(n) => rest = &rest[n..],
            Err(_) => break,
        }
    }
}

/// Listens to the POWER peripheral's USB events on the shared CLOCK_POWER interrupt, next to
/// MPSL's clock handler and embassy-nrf's VBUS handler (which clears the events: it must be bound
/// after this one).
pub struct VbusInterruptHandler;

impl Handler<CLOCK_POWER> for VbusInterruptHandler {
    unsafe fn on_interrupt() {
        let power = pac::POWER;
        if power.events_usbremoved().read() != 0 {
            VBUS.signal(false);
        }
        if power.events_usbpwrrdy().read() != 0 {
            VBUS.signal(true);
        }
    }
}

/// Start USB: VBUS detection now, the device itself whenever a cable is plugged in.
pub fn start(spawner: embassy_executor::Spawner, usbd: Peri<'static, peripherals::USBD>, mpsl: &'static MultiprotocolServiceLayer<'static>) {
    let driver = Driver::new(usbd, Irqs, HardwareVbusDetect::new(Irqs));

    let mut config = Config::new(0x1209, 0x0001); // pid.codes test VID/PID: private use only
    config.manufacturer = Some("SyncMark");
    config.product = Some("SyncMark bookmark (EN04)");
    config.serial_number = Some(serial_number());
    config.max_power = 100;
    config.max_packet_size_0 = 64;

    static CONFIG_DESC: StaticCell<[u8; 256]> = StaticCell::new();
    static BOS_DESC: StaticCell<[u8; 256]> = StaticCell::new();
    static MSOS_DESC: StaticCell<[u8; 0]> = StaticCell::new();
    static CONTROL_BUF: StaticCell<[u8; 64]> = StaticCell::new();
    static STATE: StaticCell<State> = StaticCell::new();
    let mut builder = Builder::new(
        driver,
        config,
        CONFIG_DESC.init([0; 256]),
        BOS_DESC.init([0; 256]),
        MSOS_DESC.init([0; 0]),
        CONTROL_BUF.init([0; 64]),
    );
    let class = CdcAcmClass::new(&mut builder, STATE.init(State::new()), 64);
    let device = builder.build();

    spawner.spawn(crate::unwrap(usb_task(device, class), "spawn usb"));
    spawner.spawn(crate::unwrap(hfxo_task(mpsl), "spawn hfxo"));
}

/// The chip's device ID as 16 hex digits, so two boards get different serial port names.
fn serial_number() -> &'static str {
    static SERIAL: StaticCell<heapless::String<16>> = StaticCell::new();
    let ficr = pac::FICR;
    let id = (u64::from(ficr.deviceid(1).read()) << 32) | u64::from(ficr.deviceid(0).read());
    let mut s = heapless::String::new();
    for i in (0..16).rev() {
        let digit = ((id >> (i * 4)) & 0xF) as u8;
        let _ = s.push(char::from(if digit < 10 { b'0' + digit } else { b'A' + digit - 10 }));
    }
    SERIAL.init(s).as_str()
}

#[embassy_executor::task]
async fn usb_task(mut device: UsbDevice<'static, UsbDriver>, class: CdcAcmClass<'static, UsbDriver>) {
    let (mut tx, rx, control) = class.split_with_control();
    join3(device.run(), drain_log(&mut tx), bootloader_touch(&rx, &control)).await;
}

/// Copy queued log lines to the host while a terminal has the port open (DTR set). With the
/// port closed the host does not read, so nothing is written and the lines wait in [`LOG`].
async fn drain_log(tx: &mut Sender<'static, UsbDriver>) {
    let mut packet = [0u8; 64];
    loop {
        tx.wait_connection().await;
        while !tx.dtr() {
            embassy_time::Timer::after_millis(100).await;
        }
        let dropped = DROPPED.swap(0, Ordering::Relaxed);
        if dropped > 0 {
            info!("usb: {} log lines dropped while no terminal was open", dropped);
        }
        loop {
            let n = LOG.read(&mut packet).await;
            if tx.write_packet(&packet[..n]).await.is_err() {
                break; // unplugged or reset by the host: wait for the next connection
            }
            if !tx.dtr() {
                break;
            }
        }
    }
}

/// 1200 baud then DTR dropped: restart into the UF2 bootloader.
async fn bootloader_touch(rx: &Receiver<'static, UsbDriver>, control: &ControlChanged<'static>) {
    loop {
        control.control_changed().await;
        if !control.dtr() && rx.line_coding().data_rate() == 1200 {
            warn!("usb: 1200 bps touch, restarting into the bootloader");
            embassy_time::Timer::after_millis(50).await;
            pac::POWER.gpregret().write(|w| w.set_gpregret(DFU_MAGIC_UF2_RESET));
            cortex_m::peripheral::SCB::sys_reset();
        }
    }
}

/// Holds the crystal oscillator (through MPSL, which owns the clocks) while VBUS is present:
/// USBD needs it, and MPSL would otherwise stop it between radio events.
#[embassy_executor::task]
async fn hfxo_task(mpsl: &'static MultiprotocolServiceLayer<'static>) {
    let mut held = None;
    let mut present = pac::POWER.usbregstatus().read().vbusdetect();
    loop {
        if present && held.is_none() {
            match mpsl.request_hfclk().await {
                Ok(guard) => {
                    held = Some(guard);
                    info!("usb: VBUS present, crystal on");
                }
                Err(_) => warn!("usb: HFXO request failed"),
            }
        } else if !present && held.is_some() {
            held = None; // drop: released to MPSL
            info!("usb: VBUS removed, crystal released");
        }
        present = VBUS.wait().await;
    }
}
