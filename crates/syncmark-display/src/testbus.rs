//! A recording panel for the driver tests: every command with its data, reset pulses, and a
//! BUSY line that is idle at once (or never).

extern crate std;
use std::cell::RefCell;
use std::rc::Rc;
use std::vec::Vec;

use embedded_hal::digital::{ErrorType as PinErrorType, OutputPin};
use embedded_hal_async::delay::DelayNs;
use embedded_hal_async::digital::Wait;
use embedded_hal_async::spi::{ErrorType as SpiErrorType, Operation, SpiDevice};

/// What the panel saw: (command, data) pairs, plus reset pulses.
#[derive(Default)]
pub struct Bus {
    pub dc_high: bool,
    pub log: Vec<(u8, Vec<u8>)>,
    pub resets: usize,
}

pub type Shared = Rc<RefCell<Bus>>;

#[derive(Clone)]
pub struct Spi(pub Shared);
impl SpiErrorType for Spi {
    type Error = core::convert::Infallible;
}
impl SpiDevice for Spi {
    async fn transaction(&mut self, ops: &mut [Operation<'_, u8>]) -> Result<(), Self::Error> {
        let mut bus = self.0.borrow_mut();
        for op in ops {
            let Operation::Write(bytes) = op else { panic!("driver only writes") };
            if bus.dc_high {
                bus.log.last_mut().expect("data before any command").1.extend_from_slice(bytes);
            } else {
                assert_eq!(bytes.len(), 1, "one command byte per DC-low write");
                bus.log.push((bytes[0], Vec::new()));
            }
        }
        Ok(())
    }
}

pub struct Dc(pub Shared);
impl PinErrorType for Dc {
    type Error = core::convert::Infallible;
}
impl OutputPin for Dc {
    fn set_low(&mut self) -> Result<(), Self::Error> {
        self.0.borrow_mut().dc_high = false;
        Ok(())
    }
    fn set_high(&mut self) -> Result<(), Self::Error> {
        self.0.borrow_mut().dc_high = true;
        Ok(())
    }
}

pub struct Rst(pub Shared);
impl PinErrorType for Rst {
    type Error = core::convert::Infallible;
}
impl OutputPin for Rst {
    fn set_low(&mut self) -> Result<(), Self::Error> {
        self.0.borrow_mut().resets += 1;
        Ok(())
    }
    fn set_high(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// BUSY that is idle at once, or never.
pub struct Busy {
    pub stuck: bool,
}
impl PinErrorType for Busy {
    type Error = core::convert::Infallible;
}
impl Wait for Busy {
    async fn wait_for_high(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
    async fn wait_for_low(&mut self) -> Result<(), Self::Error> {
        if self.stuck {
            core::future::pending::<()>().await;
        }
        Ok(())
    }
    async fn wait_for_rising_edge(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
    async fn wait_for_falling_edge(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
    async fn wait_for_any_edge(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// Delays complete at once, so a stuck BUSY times out immediately.
pub struct NoDelay;
impl DelayNs for NoDelay {
    async fn delay_ns(&mut self, _ns: u32) {}
}

pub fn shared() -> Shared {
    Rc::new(RefCell::new(Bus::default()))
}

pub fn data_of(log: &[(u8, Vec<u8>)], command: u8) -> Vec<&Vec<u8>> {
    log.iter().filter(|(c, _)| *c == command).map(|(_, d)| d).collect()
}

pub fn commands(log: &[(u8, Vec<u8>)]) -> Vec<u8> {
    log.iter().map(|(c, _)| *c).collect()
}
