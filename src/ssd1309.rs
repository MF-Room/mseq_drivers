//! Blocking driver for the Solomon Systech SSD1309, the controller of the MSeq PCB's OLED module
//! (HS242L03B2C01, 128 × 64, on the I2C header J1), over I2C.
//!
//! The controller holds the image in its own RAM, so the panel needs no refresh: the driver keeps
//! a copy of what that RAM holds, and writes only the bytes of a new frame that differ from it.
//!
//! Commands from the SSD1309 datasheet, initialization from the module's (section 4.2).

use core::ops::Range;

use embedded_hal::i2c::{I2c, Operation};

/// The panel's columns.
pub const WIDTH: usize = 128;
/// The panel's pages: 8 rows each, for its [`HEIGHT`].
pub const PAGES: usize = 8;
/// The panel's rows.
pub const HEIGHT: usize = PAGES * 8;

/// A frame, in the layout of the controller's RAM: [`PAGES`] pages of 8 rows, each a byte per
/// column, whose bit `n` is the page's row `n`.
pub type Frame = [[u8; WIDTH]; PAGES];

/// The 7-bit addresses the module answers at, as its SA0 pin selects.
const ADDRESSES: [u8; 2] = [0x3C, 0x3D];
/// Control bytes: the rest of the transfer is commands, or RAM data.
const COMMANDS: u8 = 0x00;
const DATA: u8 = 0x40;
const NOP: u8 = 0xE3;
const DISPLAY_ON: u8 = 0xAF;
/// In page addressing mode, the reset's: Set Page Start Address, the page in the low 3 bits,
/// then Set Lower and Higher Column Start Address, a nibble each in the low 4 bits. Data written
/// then goes to the following columns of the page.
const PAGE_START: u8 = 0xB0;
const COLUMN_LOW: u8 = 0x00;
const COLUMN_HIGH: u8 = 0x10;

/// Command unlock, display off, clock A0h, 1/64 multiplex, no offset, start line 0, column 127 on
/// SEG0 and remapped COM scan (the module's upright orientation), alternative COM pins, contrast
/// 7Fh, pre-charge 82h, VCOMH 34h, display follows RAM, not inverted. The panel's supply comes from
/// the module's boost converter: unlike an SSD1306, there is no charge pump to enable.
const INIT: &[u8] = &[
    0xFD, 0x12, 0xAE, 0xD5, 0xA0, 0xA8, 0x3F, 0xD3, 0x00, 0x40, 0xA1, 0xC8, 0xDA, 0x12, 0x81, 0x7F,
    0xD9, 0x82, 0xDB, 0x34, 0xA4, 0xA6,
];

/// What [`Ssd1309::new`] fails with.
#[derive(Debug)]
pub enum Error<E> {
    /// Nothing answered at either address.
    NotFound,
    /// A transfer failed.
    I2c(E),
}

/// The OLED module's controller, at the address it answered at.
pub struct Ssd1309<I> {
    i2c: I,
    address: u8,
    /// What the controller's RAM holds: `None` once a failed write left it unknown.
    shown: Option<Frame>,
}

impl<I: I2c> Ssd1309<I> {
    /// Finds the module at either address, initializes it, blanks its RAM, and turns the display
    /// on: after the RAM, so that no image from before shows.
    pub fn new(mut i2c: I) -> Result<Self, Error<I::Error>> {
        let address = ADDRESSES
            .into_iter()
            .find(|&address| i2c.write(address, &[COMMANDS, NOP]).is_ok())
            .ok_or(Error::NotFound)?;
        let mut panel = Self {
            i2c,
            address,
            shown: None,
        };
        panel.commands(INIT).map_err(Error::I2c)?;
        panel.show(&[[0; WIDTH]; PAGES]).map_err(Error::I2c)?;
        panel.commands(&[DISPLAY_ON]).map_err(Error::I2c)?;
        Ok(panel)
    }

    /// The address the module answered at.
    pub fn address(&self) -> u8 {
        self.address
    }

    /// Writes the bytes of `frame` that differ from what the controller's RAM holds: in each page,
    /// those from the first to the last that differ, or the whole page if the RAM is unknown.
    /// Returns how many bytes of RAM it wrote.
    ///
    /// After an error, what the RAM holds is unknown: the next call writes it all.
    pub fn show(&mut self, frame: &Frame) -> Result<usize, I::Error> {
        let shown = self.shown.take();
        let mut written = 0;
        for (page, columns) in (0..).zip(frame) {
            let range = match &shown {
                None => 0..WIDTH,
                Some(shown) => match changed(&shown[usize::from(page)], columns) {
                    Some(range) => range,
                    None => continue,
                },
            };
            let column = range.start as u8;
            self.commands(&[
                PAGE_START | page,
                COLUMN_LOW | column & 0x0F,
                COLUMN_HIGH | column >> 4,
            ])?;
            self.i2c.transaction(
                self.address,
                &mut [
                    Operation::Write(&[DATA]),
                    Operation::Write(&columns[range.clone()]),
                ],
            )?;
            written += range.len();
        }
        self.shown = Some(*frame);
        Ok(written)
    }

    fn commands(&mut self, commands: &[u8]) -> Result<(), I::Error> {
        self.i2c.transaction(
            self.address,
            &mut [Operation::Write(&[COMMANDS]), Operation::Write(commands)],
        )
    }
}

/// The columns from the first to the last whose byte differs between `old` and `new`, if any does.
fn changed(old: &[u8; WIDTH], new: &[u8; WIDTH]) -> Option<Range<usize>> {
    let differs = |(old, new): (&u8, &u8)| old != new;
    let first = old.iter().zip(new).position(differs)?;
    let last = old.iter().zip(new).rposition(differs)?;
    Some(first..last + 1)
}

#[cfg(test)]
mod tests {
    use core::mem;

    use embedded_hal::i2c::{ErrorKind, ErrorType, NoAcknowledgeSource};

    use super::*;

    /// The module, as far as the driver uses it: its RAM, in page addressing mode.
    struct Module {
        address: u8,
        ram: Frame,
        page: usize,
        column: usize,
        on: bool,
        /// Fails the next transfer.
        fail: bool,
    }

    fn module(address: u8) -> Module {
        Module {
            address,
            // What a module holds before it is initialized: anything.
            ram: [[0xA5; WIDTH]; PAGES],
            page: 0,
            column: 0,
            on: false,
            fail: false,
        }
    }

    impl ErrorType for Module {
        type Error = ErrorKind;
    }

    impl I2c for Module {
        fn transaction(
            &mut self,
            address: u8,
            operations: &mut [Operation<'_>],
        ) -> Result<(), ErrorKind> {
            if address != self.address {
                return Err(ErrorKind::NoAcknowledge(NoAcknowledgeSource::Address));
            }
            if mem::take(&mut self.fail) {
                return Err(ErrorKind::Bus);
            }
            let bytes: Vec<u8> = operations
                .iter()
                .flat_map(|operation| match operation {
                    Operation::Write(bytes) => bytes.to_vec(),
                    Operation::Read(_) => panic!("the driver never reads"),
                })
                .collect();
            match bytes.split_first() {
                Some((&COMMANDS, commands)) => self.commands(commands),
                Some((&DATA, data)) => {
                    for &byte in data {
                        self.ram[self.page][self.column] = byte;
                        self.column += 1;
                    }
                }
                _ => panic!("no control byte: {bytes:02X?}"),
            }
            Ok(())
        }
    }

    impl Module {
        /// Only the commands that matter here: those `show` sends to address a page's column, and
        /// display on.
        fn commands(&mut self, commands: &[u8]) {
            match *commands {
                [page, low, high]
                    if page & 0xF8 == PAGE_START
                        && low & 0xF0 == COLUMN_LOW
                        && high & 0xF0 == COLUMN_HIGH =>
                {
                    self.page = usize::from(page & 0x07);
                    self.column = usize::from(high & 0x0F) << 4 | usize::from(low & 0x0F);
                }
                [DISPLAY_ON] => self.on = true,
                _ => {}
            }
        }
    }

    const BLANK: Frame = [[0; WIDTH]; PAGES];

    #[test]
    fn new_finds_the_module_at_either_address_and_blanks_it_before_turning_it_on() {
        let panel = Ssd1309::new(module(0x3D)).unwrap();
        assert_eq!(panel.address(), 0x3D);
        assert_eq!(panel.i2c.ram, BLANK);
        assert!(panel.i2c.on);
    }

    #[test]
    fn without_a_module_new_finds_none() {
        assert!(matches!(Ssd1309::new(module(0x50)), Err(Error::NotFound)));
    }

    #[test]
    fn show_writes_only_the_columns_that_changed() {
        let mut panel = Ssd1309::new(module(0x3C)).unwrap();
        let mut frame = BLANK;
        frame[2][10] = 0x01;
        frame[2][20] = 0x80;
        frame[7][127] = 0xFF;
        // Columns 10 to 20 of page 2, and the last of page 7.
        assert_eq!(panel.show(&frame).unwrap(), 11 + 1);
        assert_eq!(panel.i2c.ram, frame);
        assert_eq!(panel.show(&frame).unwrap(), 0);
    }

    #[test]
    fn after_a_failed_write_show_writes_the_whole_frame() {
        let mut panel = Ssd1309::new(module(0x3C)).unwrap();
        let mut frame = BLANK;
        frame[0][0] = 0x01;
        panel.i2c.fail = true;
        assert!(panel.show(&frame).is_err());
        assert_eq!(panel.show(&frame).unwrap(), WIDTH * PAGES);
        assert_eq!(panel.i2c.ram, frame);
    }

    #[test]
    fn changed_spans_the_first_to_the_last_difference() {
        let old = [0; WIDTH];
        let mut new = old;
        assert_eq!(changed(&old, &new), None);
        new[5] = 1;
        new[9] = 1;
        assert_eq!(changed(&old, &new), Some(5..10));
    }
}
