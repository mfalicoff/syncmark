//! ADC1, shared by the two button ladders (GPIO1, GPIO2) and the battery divider (GPIO0).
//!
//! The ESP32-C3 has one usable ADC (ADC2 is not exposed by esp-hal, hardware errata), so the
//! button poll and the battery reading take turns through an async mutex. All three channels use
//! 11 dB attenuation, as CrossPoint (Arduino `analogSetAttenuation(ADC_11db)`) does; the ladder
//! thresholds in `syncmark_core::ladder` are raw 12-bit readings at that setting, so the ladders
//! are read with only the eFuse offset calibration (`AdcCalBasic`), which returns raw counts. The
//! battery uses esp-hal's curve-fitting calibration (eFuse values, with esp-hal's own fallback on
//! chips without them), which returns millivolts at the pin.

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use esp_hal::Blocking;
use esp_hal::analog::adc::{Adc, AdcCalBasic, AdcCalCurve, AdcConfig, AdcPin, Attenuation};
use esp_hal::peripherals::{ADC1, GPIO0, GPIO1, GPIO2};

use crate::board::BATTERY_DIVIDER;

type Adc1 = ADC1<'static>;

pub struct Analog {
    adc: Adc<'static, Adc1, Blocking>,
    battery: AdcPin<GPIO0<'static>, Adc1, AdcCalCurve<Adc1>>,
    ladder1: AdcPin<GPIO1<'static>, Adc1, AdcCalBasic<Adc1>>,
    ladder2: AdcPin<GPIO2<'static>, Adc1, AdcCalBasic<Adc1>>,
}

pub type SharedAnalog = Mutex<CriticalSectionRawMutex, Analog>;

/// Battery samples averaged per reading.
const BATTERY_SAMPLES: u32 = 8;

impl Analog {
    pub fn new(adc1: Adc1, battery: GPIO0<'static>, ladder1: GPIO1<'static>, ladder2: GPIO2<'static>) -> Self {
        let mut config = AdcConfig::new();
        // Basic calibration loads the ADC's eFuse offset ("init code") and still returns raw
        // counts, as Arduino's `analogRead` does. Without it esp-hal sets the offset to 0, which
        // on the C3 reads about 1650 counts high: Right and Side Down (~5 raw on CrossPoint) read
        // ~1650 (Left / Side Up) and Confirm, Back and Side Up read as no button at all.
        let ladder1 = config.enable_pin_with_cal::<_, AdcCalBasic<Adc1>>(ladder1, Attenuation::_11dB);
        let ladder2 = config.enable_pin_with_cal::<_, AdcCalBasic<Adc1>>(ladder2, Attenuation::_11dB);
        let battery = config.enable_pin_with_cal::<_, AdcCalCurve<Adc1>>(battery, Attenuation::_11dB);
        let adc = Adc::new(adc1, config);
        Self { adc, battery, ladder1, ladder2 }
    }

    /// Raw 12-bit readings of the two ladders (idle: near 4095).
    pub fn ladders(&mut self) -> (u16, u16) {
        let a = nb::block!(self.adc.read_oneshot(&mut self.ladder1)).unwrap_or(u16::MAX);
        let b = nb::block!(self.adc.read_oneshot(&mut self.ladder2)).unwrap_or(u16::MAX);
        (a, b)
    }

    /// Battery voltage in millivolts (the pin sees half of it), averaged.
    pub fn battery_mv(&mut self) -> u16 {
        let mut sum: u32 = 0;
        for _ in 0..BATTERY_SAMPLES {
            sum += u32::from(nb::block!(self.adc.read_oneshot(&mut self.battery)).unwrap_or(0));
        }
        (sum / BATTERY_SAMPLES * BATTERY_DIVIDER).min(u32::from(u16::MAX)) as u16
    }
}
