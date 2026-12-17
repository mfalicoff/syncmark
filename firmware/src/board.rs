//! What differs between the boards: pin map, buttons, flash layout, clock accuracy.
//!
//! One cargo feature per board (`board-dk`, the default, or `board-en04`); everything else in
//! the firmware is shared. Pins are taken from `embassy_nrf::Peripherals` by [`board_pins!`]
//! (a macro, so `main` can keep using the peripherals it does not hand out) and type-erased to
//! `AnyPin`. Pin tables with sources: firmware/README.md.

use embassy_nrf::Peri;
use embassy_nrf::gpio::AnyPin;
use syncmark_core::buttons::Button;
use syncmark_core::layout::FlashLayout;

#[cfg(all(feature = "board-dk", feature = "board-en04"))]
compile_error!("enable exactly one board feature (`board-dk` or `board-en04`)");
#[cfg(not(any(feature = "board-dk", feature = "board-en04")))]
compile_error!("enable a board feature: `board-dk` (the default) or `board-en04`");

/// The e-paper panel's lines.
pub struct PanelPins {
    pub sck: Peri<'static, AnyPin>,
    pub mosi: Peri<'static, AnyPin>,
    pub cs: Peri<'static, AnyPin>,
    pub dc: Peri<'static, AnyPin>,
    pub rst: Peri<'static, AnyPin>,
    pub busy: Peri<'static, AnyPin>,
    /// Load switch for the panel's supply (high = on), if the board has one.
    pub power: Option<Peri<'static, AnyPin>>,
}

/// The battery measurement: the SAADC input and, if the divider is switched, its enable pin.
#[cfg_attr(feature = "sim", allow(dead_code, reason = "the simulation has no SAADC"))]
pub struct BatteryPins {
    pub input: embassy_nrf::saadc::AnyInput<'static>,
    /// High while measuring (connects the divider), if the board switches it.
    pub enable: Option<Peri<'static, AnyPin>>,
}

pub struct Pins {
    pub panel: PanelPins,
    /// Active low; in the order of [`BUTTONS`].
    pub buttons: [Peri<'static, AnyPin>; BUTTON_COUNT],
    pub battery: BatteryPins,
}

// --- nRF52840 DK ---------------------------------------------------------------------------------

#[cfg(feature = "board-dk")]
pub const NAME: &str = "nRF52840 DK";

#[cfg(feature = "board-dk")]
pub const LAYOUT: FlashLayout = syncmark_core::layout::DK;

/// DK buttons 1-4. Button 4 is a DK-only shortcut for the next slot.
#[cfg(feature = "board-dk")]
pub const BUTTONS: [Button; 4] = [Button::Up, Button::Down, Button::Sync, Button::Slot];

/// The DK's 32.768 kHz crystal (requirement F9 asks for <= 23 ppm).
#[cfg(feature = "board-dk")]
#[cfg_attr(feature = "sim", allow(dead_code, reason = "no MPSL in the simulation"))]
pub const LFXO_PPM: u16 = 20;

/// Waveshare module on jumper wires (P1.10-P1.15), the DK's buttons, VDD through the SAADC.
#[cfg(feature = "board-dk")]
macro_rules! board_pins {
    ($p:ident) => {{
        use embassy_nrf::saadc::Input as _;
        $crate::board::Pins {
            panel: $crate::board::PanelPins {
                sck: $p.P1_15.into(),
                mosi: $p.P1_13.into(),
                cs: $p.P1_12.into(),
                dc: $p.P1_11.into(),
                rst: $p.P1_10.into(),
                busy: $p.P1_14.into(),
                power: None,
            },
            buttons: [$p.P0_11.into(), $p.P0_12.into(), $p.P0_24.into(), $p.P0_25.into()],
            battery: $crate::board::BatteryPins { input: embassy_nrf::saadc::VddInput.degrade_saadc(), enable: None },
        }
    }};
}

// --- Seeed XIAO ePaper Display Board EN04 ------------------------------------------------------

#[cfg(feature = "board-en04")]
pub const NAME: &str = "XIAO ePaper Display Board EN04";

#[cfg(feature = "board-en04")]
pub const LAYOUT: FlashLayout = syncmark_core::layout::EN04;

/// KEY1 / KEY2 / KEY3. No slot button: a long Sync press is the slot switch (as on the product).
#[cfg(feature = "board-en04")]
pub const BUTTONS: [Button; 3] = [Button::Up, Button::Down, Button::Sync];

/// The XIAO nRF52840 has a 32.768 kHz crystal (Seeed's variant.h: `USE_LFXO`); its tolerance is
/// not published, so MPSL is told 50 ppm (wider receive windows, still correct). **Unverified**.
#[cfg(feature = "board-en04")]
#[cfg_attr(feature = "sim", allow(dead_code, reason = "no MPSL in the simulation"))]
pub const LFXO_PPM: u16 = 50;

/// From the EN04 V1.2 KiCad files (XIAO pad -> net) and Seeed's XIAO nRF52840 Plus variant
/// (pad -> nRF pin):
///
/// - panel (24-pin FPC J2): SCK D8 P1.13, MOSI D10 P1.15, CS D7 P1.12, DC D16 P0.31,
///   RST D11 P0.15, BUSY D3 P0.29; its 3.3 V rail through load switch U16, EN = D6 P1.11 (PWR_EN,
///   100k pull-down: off until we drive it);
/// - KEY1 D1 P0.03, KEY2 D2 P0.28, KEY3 D4 P0.04: to GND, 10k pull-ups to the XIAO's 3V3;
/// - battery: VBAT -> load switch U17 (EN = D5 P0.05, ADC_EN, 100k pull-down) -> 10k / 10k
///   divider -> D0 P0.02 (AIN0).
///
/// Left alone: the board's SPI flash (CS D13 P1.01) and font chip (CS D12 P0.19) have 10k
/// pull-ups to the switched panel rail, so they stay deselected without us driving them (driving
/// them high while the rail is off would back-power the chips).
#[cfg(feature = "board-en04")]
macro_rules! board_pins {
    ($p:ident) => {{
        use embassy_nrf::saadc::Input as _;
        $crate::board::Pins {
            panel: $crate::board::PanelPins {
                sck: $p.P1_13.into(),
                mosi: $p.P1_15.into(),
                cs: $p.P1_12.into(),
                dc: $p.P0_31.into(),
                rst: $p.P0_15.into(),
                busy: $p.P0_29.into(),
                power: Some($p.P1_11.into()),
            },
            buttons: [$p.P0_03.into(), $p.P0_28.into(), $p.P0_04.into()],
            battery: $crate::board::BatteryPins { input: $p.P0_02.degrade_saadc(), enable: Some($p.P0_05.into()) },
        }
    }};
}

pub const BUTTON_COUNT: usize = BUTTONS.len();

/// The storage must never overlap the image or the bootloader: fails the build otherwise (the
/// same check `build.rs` runs before writing `memory.x`).
const _: () = match LAYOUT.check() {
    Ok(()) => (),
    Err(why) => panic!("{}", why),
};
