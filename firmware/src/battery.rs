//! Supply voltage from the SAADC, read just before each sync.
//!
//! On the DK the nRF52840 runs from VDD (3.0 V from USB, or the Li-Po input through the DK's
//! regulator), so this reads VDD: gain 1/6 with the 0.6 V internal reference gives a 3.6 V full
//! scale. The custom board runs from the cell on VDDH and should read `VddhDiv5Input` instead
//! (x5, see hardware/parts.md section 8).

#[cfg(feature = "ble")]
pub use hw::Battery;
#[cfg(feature = "sim")]
pub use sim::Battery;

#[cfg(feature = "ble")]
mod hw {
    use embassy_nrf::Peri;
    use embassy_nrf::peripherals::SAADC;
    use embassy_nrf::saadc::{ChannelConfig, Config, Saadc, VddInput};

    use crate::Irqs;

    pub struct Battery {
        saadc: Peri<'static, SAADC>,
        calibrated: bool,
    }

    impl Battery {
        pub fn new(saadc: Peri<'static, SAADC>) -> Self {
            Self { saadc, calibrated: false }
        }

        /// VDD in millivolts. The SAADC is only enabled for the reading.
        pub async fn read_mv(&mut self) -> u16 {
            let mut adc = Saadc::new(self.saadc.reborrow(), Irqs, Config::default(), [ChannelConfig::single_ended(VddInput)]);
            if !self.calibrated {
                adc.calibrate().await;
                self.calibrated = true;
            }
            let mut sample = [0i16; 1];
            adc.sample(&mut sample).await;
            // 12-bit result, 3600 mV full scale.
            (i32::from(sample[0].max(0)) * 3600 / 4096) as u16
        }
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
