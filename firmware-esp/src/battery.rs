//! Battery voltage for the shared app task (`app.rs`): GPIO0 through the X4's 10k / 10k divider
//! (Adafruit's pinout, CircuitPython, CrossPoint `batteryDividerMultiplier = 2.0`, and the
//! community schematic agree), read with ADC1 when the app asks (at boot and before each sync).

use crate::analog::SharedAnalog;

pub struct Battery {
    analog: &'static SharedAnalog,
}

impl Battery {
    pub fn new(analog: &'static SharedAnalog) -> Self {
        Self { analog }
    }

    /// Battery in millivolts.
    pub async fn read_mv(&mut self) -> u16 {
        self.analog.lock().await.battery_mv()
    }
}
