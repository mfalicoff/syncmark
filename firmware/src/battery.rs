//! Battery voltage from the SAADC, read just before each sync.
//!
//! Gain 1/6 with the 0.6 V internal reference gives a 3.6 V full scale at the pin.
//!
//! - **DK**: the nRF52840 runs from VDD (3.0 V from USB, or the Li-Po input through the DK's
//!   regulator), so this reads VDD directly.
//! - **EN04**: the cell (VBAT) goes through load switch U17, enabled by ADC_EN (P0.05), into a
//!   10k / 10k divider on P0.02 (AIN0): the pin sees half the cell voltage (Seeed's example
//!   multiplies a 12-bit reading by 7.16 V, about 2 x 3.6 V). The switch is only on for the
//!   reading, so the divider draws nothing in between.
//!
//! The custom board runs from the cell on VDDH and should read `VddhDiv5Input` instead (x5, see
//! hardware/parts.md section 8).

#[cfg(feature = "ble")]
pub use hw::Battery;
#[cfg(feature = "sim")]
pub use sim::Battery;

#[cfg(feature = "ble")]
mod hw {
    use embassy_nrf::Peri;
    use embassy_nrf::gpio::{AnyPin, Level, Output, OutputDrive};
    use embassy_nrf::peripherals::SAADC;
    use embassy_nrf::saadc::{AnyInput, ChannelConfig, Config, Saadc};
    use embassy_time::Timer;

    use crate::Irqs;
    use crate::board::BatteryPins;

    /// Full scale at the pin (gain 1/6, 0.6 V reference) over the 12-bit range.
    const FULL_SCALE_MV: i32 = 3600;
    /// Cell voltage over pin voltage.
    #[cfg(feature = "board-dk")]
    const DIVIDER: i32 = 1;
    #[cfg(feature = "board-en04")]
    const DIVIDER: i32 = 2;
    /// After switching the divider on: TPS22916 turn-on (~1 ms) and the 100 nF / 1 nF on its
    /// output settling through 5 kOhm (Seeed recommends 10 ms before reading).
    const SETTLE_MS: u64 = 10;

    pub struct Battery {
        saadc: Peri<'static, SAADC>,
        input: AnyInput<'static>,
        enable: Option<Output<'static>>,
        calibrated: bool,
    }

    impl Battery {
        pub fn new(saadc: Peri<'static, SAADC>, pins: BatteryPins) -> Self {
            let enable = pins.enable.map(|pin: Peri<'static, AnyPin>| Output::new(pin, Level::Low, OutputDrive::Standard));
            Self { saadc, input: pins.input, enable, calibrated: false }
        }

        /// Battery (DK: VDD) in millivolts. The SAADC, and the divider if switched, are only on
        /// for the reading.
        pub async fn read_mv(&mut self) -> u16 {
            if let Some(enable) = &mut self.enable {
                enable.set_high();
                Timer::after_millis(SETTLE_MS).await;
            }
            let mut adc = Saadc::new(self.saadc.reborrow(), Irqs, Config::default(), [ChannelConfig::single_ended(self.input.reborrow())]);
            if !self.calibrated {
                adc.calibrate().await;
                self.calibrated = true;
            }
            let mut sample = [0i16; 1];
            adc.sample(&mut sample).await;
            drop(adc);
            if let Some(enable) = &mut self.enable {
                enable.set_low();
            }
            to_mv(sample[0])
        }
    }

    /// 12-bit sample to millivolts at the battery.
    fn to_mv(sample: i16) -> u16 {
        (i32::from(sample.max(0)) * FULL_SCALE_MV * DIVIDER / 4096).min(i32::from(u16::MAX)) as u16
    }
}

#[cfg(feature = "sim")]
mod sim {
    /// Renode has no SAADC model: report a fixed, plausible voltage.
    pub struct Battery;

    impl Battery {
        pub async fn read_mv(&mut self) -> u16 {
            3700
        }
    }
}
