//! The I2C bus to the OLED module, before its first transfer: [`free_bus`] checks that the module
//! is there, and ends a transfer that a reset cut.
//!
//! A reset of the MCU, as BOOT and RESET do, does not reset the module: if it lands while the
//! MCU draws, the module keeps sending the bit it was at, an acknowledge or a 0 of a byte, and
//! holds SDA low for it until SCL clocks it out. The MCU's I2C peripheral then sees a busy bus,
//! and the screen stays blank until the board is switched off and on.
//!
//! An I2C peripheral usually waits for a busy bus without a timeout: call [`free_bus`] before you
//! hand it the lines, and run without a screen on [`NotIdle`].

use core::convert::Infallible;

use embedded_hal::delay::DelayNs;
use embedded_hal::digital::{InputPin, OutputPin};

/// The most clocks the module may need to let go of SDA: the rest of a byte, and its acknowledge.
pub const MAX_CLOCKS: u8 = 9;

/// Half a clock period at 100 kHz, I2C's standard mode, which any device takes, in µs.
const HALF_PERIOD_US: u32 = 5;
/// How long the lines take to settle once the caller has set them up, in µs.
const SETTLE_US: u32 = 10;

/// The lines were not both high once freed: no module holds them up, or something holds one of
/// them down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotIdle {
    /// SCL read high.
    pub scl_high: bool,
    /// SDA read high.
    pub sda_high: bool,
}

/// Checks that both lines are idle high, as the module's pull-ups hold them, after ending a
/// transfer that a reset cut: if SDA is low while SCL is high, clocks SCL, up to [`MAX_CLOCKS`]
/// times, until the module lets go of SDA, then sends a STOP. Returns the clocks it took, 0 on
/// an idle bus.
///
/// `scl` and `sda` are open-drain outputs, released (high), each with a pull-down: without the
/// module, nothing pulls the lines up, and they read low.
pub fn free_bus<SCL, SDA>(
    scl: &mut SCL,
    sda: &mut SDA,
    delay: &mut impl DelayNs,
) -> Result<u8, NotIdle>
where
    SCL: InputPin + OutputPin<Error = Infallible>,
    SDA: InputPin + OutputPin<Error = Infallible>,
{
    delay.delay_us(SETTLE_US);
    let mut clocks = 0;
    if is_high(scl) && !is_high(sda) {
        while clocks < MAX_CLOCKS {
            clocks += 1;
            set(scl, false);
            delay.delay_us(HALF_PERIOD_US);
            set(scl, true);
            delay.delay_us(HALF_PERIOD_US);
            if is_high(sda) {
                break;
            }
        }
        // The STOP: SDA rises while SCL is high.
        set(scl, false);
        delay.delay_us(HALF_PERIOD_US);
        set(sda, false);
        delay.delay_us(HALF_PERIOD_US);
        set(scl, true);
        delay.delay_us(HALF_PERIOD_US);
        set(sda, true);
        delay.delay_us(HALF_PERIOD_US);
    }
    let (scl_high, sda_high) = (is_high(scl), is_high(sda));
    if scl_high && sda_high {
        Ok(clocks)
    } else {
        Err(NotIdle { scl_high, sda_high })
    }
}

fn is_high(line: &mut impl InputPin<Error = Infallible>) -> bool {
    let Ok(high) = line.is_high();
    high
}

/// Releases `line`, or pulls it low.
fn set(line: &mut impl OutputPin<Error = Infallible>, high: bool) {
    let Ok(()) = if high {
        line.set_high()
    } else {
        line.set_low()
    };
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use embedded_hal::digital::ErrorType;

    use super::*;

    /// Both lines, with the module's pull-ups if it is there.
    #[derive(Default)]
    struct Bus {
        module: bool,
        /// The MCU pulls the line low.
        scl_low: bool,
        sda_low: bool,
        /// The clocks after which the module lets go of SDA, as it sends its bits: `None` if it
        /// never does.
        module_holds_sda: Option<u8>,
        /// The clocks seen: SCL's falling edges.
        clocks: u8,
        stops: u8,
    }

    impl Bus {
        fn scl(&self) -> bool {
            self.module && !self.scl_low
        }

        fn sda(&self) -> bool {
            self.module && !self.sda_low && self.module_holds_sda == Some(0)
        }

        fn set_scl_low(&mut self, low: bool) {
            if low && self.scl() {
                self.clocks += 1;
                if let Some(bits) = &mut self.module_holds_sda {
                    *bits = bits.saturating_sub(1);
                }
            }
            self.scl_low = low;
        }

        fn set_sda_low(&mut self, low: bool) {
            if !low && self.sda_low && self.scl() {
                self.stops += 1;
            }
            self.sda_low = low;
        }
    }

    #[derive(Clone, Copy)]
    enum Which {
        Scl,
        Sda,
    }

    struct Line(Rc<RefCell<Bus>>, Which);

    impl ErrorType for Line {
        type Error = Infallible;
    }

    impl InputPin for Line {
        fn is_high(&mut self) -> Result<bool, Infallible> {
            let bus = self.0.borrow();
            Ok(match self.1 {
                Which::Scl => bus.scl(),
                Which::Sda => bus.sda(),
            })
        }

        fn is_low(&mut self) -> Result<bool, Infallible> {
            self.is_high().map(|high| !high)
        }
    }

    impl OutputPin for Line {
        fn set_low(&mut self) -> Result<(), Infallible> {
            self.set(true);
            Ok(())
        }

        fn set_high(&mut self) -> Result<(), Infallible> {
            self.set(false);
            Ok(())
        }
    }

    impl Line {
        fn set(&mut self, low: bool) {
            let mut bus = self.0.borrow_mut();
            match self.1 {
                Which::Scl => bus.set_scl_low(low),
                Which::Sda => bus.set_sda_low(low),
            }
        }
    }

    struct NoDelay;

    impl DelayNs for NoDelay {
        fn delay_ns(&mut self, _: u32) {}
    }

    /// Runs [`free_bus`] on `bus`, and returns what it returned, and the bus.
    fn free(bus: Bus) -> (Result<u8, NotIdle>, Bus) {
        let bus = Rc::new(RefCell::new(bus));
        let mut scl = Line(bus.clone(), Which::Scl);
        let mut sda = Line(bus.clone(), Which::Sda);
        let result = free_bus(&mut scl, &mut sda, &mut NoDelay);
        drop((scl, sda));
        (result, Rc::into_inner(bus).unwrap().into_inner())
    }

    #[test]
    fn an_idle_bus_is_left_alone() {
        let (result, bus) = free(Bus {
            module: true,
            module_holds_sda: Some(0),
            ..Bus::default()
        });
        assert_eq!(result, Ok(0));
        assert_eq!((bus.clocks, bus.stops), (0, 0));
    }

    #[test]
    fn a_module_holding_sda_is_clocked_until_it_lets_go_then_stopped() {
        for bits in 1..=MAX_CLOCKS {
            let (result, bus) = free(Bus {
                module: true,
                module_holds_sda: Some(bits),
                ..Bus::default()
            });
            assert_eq!(result, Ok(bits));
            // The STOP's own falling edge, before SDA goes low.
            assert_eq!(bus.clocks, bits + 1);
            assert_eq!(bus.stops, 1);
        }
    }

    #[test]
    fn a_line_held_for_good_is_not_idle() {
        let (result, bus) = free(Bus {
            module: true,
            module_holds_sda: None,
            ..Bus::default()
        });
        assert_eq!(
            result,
            Err(NotIdle {
                scl_high: true,
                sda_high: false
            })
        );
        assert_eq!(bus.clocks, MAX_CLOCKS + 1);
    }

    #[test]
    fn without_the_module_the_lines_read_low_and_are_left_alone() {
        let (result, bus) = free(Bus::default());
        assert_eq!(
            result,
            Err(NotIdle {
                scl_high: false,
                sda_high: false
            })
        );
        assert_eq!(bus.clocks, 0);
    }
}
