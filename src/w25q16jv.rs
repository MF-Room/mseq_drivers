//! Blocking driver for the Winbond W25Q16JV, the 2 MiB SPI NOR flash of the MSeq PCB (U7), as
//! the `NorFlash` that [objshelf](https://crates.io/crates/objshelf)'s NOR backend needs: reads
//! and writes of any length at any address, erases by 4 KiB sector.
//!
//! Commands from the datasheet, revision F. With the `log` feature, logs what it finds and does
//! as the `store` target.

use embedded_hal::delay::DelayNs;
use embedded_hal::spi::{Operation, SpiDevice};
use embedded_storage::nor_flash::{
    ErrorType, NorFlash, NorFlashError, NorFlashErrorKind, ReadNorFlash, check_erase, check_read,
    check_write,
};
#[cfg(feature = "log")]
use log::{debug, info};

const WRITE_ENABLE: u8 = 0x06;
/// Read Status Register 1, 2 and 3.
const READ_STATUS: [u8; 3] = [0x05, 0x35, 0x15];
/// Write Status Register 1, 2 and 3.
const WRITE_STATUS: [u8; 3] = [0x01, 0x31, 0x11];
const READ_DATA: u8 = 0x03;
const PAGE_PROGRAM: u8 = 0x02;
const SECTOR_ERASE: u8 = 0x20;
const JEDEC_ID: u8 = 0x9F;
const RELEASE_POWER_DOWN: u8 = 0xAB;

/// Status register 1: set while an erase, a program or a status register write runs.
const STATUS_1_BUSY: u8 = 0x01;
/// Status register 2, SRL: the status registers are locked.
const STATUS_2_SRL: u8 = 0x01;
/// Per status register, the bits that make the chip ignore erases and programs without an error:
/// BP0-2, TB and SEC (block protection) in register 1, CMP (which inverts it) in register 2, and
/// WPS (which switches to per-block locks, all locked at power-up) in register 3.
const PROTECTION: [u8; 3] = [0x7C, 0x40, 0x04];

/// A page program writes inside one page: past its end, it wraps to the page's start.
const PAGE_SIZE: usize = 256;
const SECTOR_SIZE: usize = 4096;
const CAPACITY: usize = 2 * 1024 * 1024;
/// Erases each sector is rated for, at least.
pub const ENDURANCE: u32 = 100_000;

/// What the driver's calls fail with.
#[derive(Debug)]
pub enum Error<E> {
    /// A transfer failed.
    Spi(E),
    /// An erase's bounds are not on a 4 KiB sector's.
    NotAligned,
    /// Past the chip's 2 MiB, or an erase that ends before it starts.
    OutOfBounds,
    /// The JEDEC ID read is not a W25Q16JV's.
    UnexpectedId([u8; 3]),
    /// Write protection is set and could not be cleared: the status registers are locked.
    Protected,
}

impl<E: core::fmt::Debug> NorFlashError for Error<E> {
    fn kind(&self) -> NorFlashErrorKind {
        match self {
            Self::NotAligned => NorFlashErrorKind::NotAligned,
            Self::OutOfBounds => NorFlashErrorKind::OutOfBounds,
            _ => NorFlashErrorKind::Other,
        }
    }
}

/// From the `check_*` helpers, which only fail with these two.
impl<E> From<NorFlashErrorKind> for Error<E> {
    fn from(kind: NorFlashErrorKind) -> Self {
        match kind {
            NorFlashErrorKind::NotAligned => Self::NotAligned,
            _ => Self::OutOfBounds,
        }
    }
}

/// The NOR flash, on its SPI device.
pub struct W25q16jv<S> {
    spi: S,
    jedec_id: [u8; 3],
}

impl<S: SpiDevice> W25q16jv<S> {
    /// Wakes the chip up, in case it was powered down, waits until it is idle, checks its JEDEC
    /// ID, and clears its write protection if any is set.
    pub fn new(spi: S, delay: &mut impl DelayNs) -> Result<Self, Error<S::Error>> {
        let mut flash = Self {
            spi,
            jedec_id: [0; 3],
        };
        flash.spi.write(&[RELEASE_POWER_DOWN]).map_err(Error::Spi)?;
        // tRES1.
        delay.delay_us(3);
        // The chip is not reset with the MCU: after an MCU reset during an erase, it finishes it,
        // up to 400 ms for a sector. Until then, reads return zeros, which a mount would take for
        // unformatted sectors, while the JEDEC ID still reads right. A busy chip was not powered
        // down either, which needs it idle, so the wake-up above did not matter. A missing chip
        // may read busy forever, so after 500 ms the ID check below fails instead.
        for _ in 0..500 {
            if !flash.is_busy()? {
                break;
            }
            delay.delay_ms(1);
        }
        let mut id = [0; 3];
        flash
            .spi
            .transaction(&mut [Operation::Write(&[JEDEC_ID]), Operation::Read(&mut id)])
            .map_err(Error::Spi)?;
        // Winbond, IQ (0x40) or IM (0x70) series, 16 Mbit.
        if id[0] != 0xEF || !matches!(id[1], 0x40 | 0x70) || id[2] != 0x15 {
            return Err(Error::UnexpectedId(id));
        }
        #[cfg(feature = "log")]
        debug!(target: "store", "W25Q16JV, JEDEC ID {id:02X?}");
        flash.jedec_id = id;
        flash.clear_protection()?;
        Ok(flash)
    }

    /// The JEDEC ID the chip answered with: manufacturer, memory type, capacity.
    pub fn jedec_id(&self) -> [u8; 3] {
        self.jedec_id
    }

    /// Clears the bits of [`PROTECTION`]: a protected chip ignores erases and programs, and the
    /// backend would only find out when its read-back fails. They are non-volatile, so this
    /// writes them once in the chip's life.
    fn clear_protection(&mut self) -> Result<(), Error<S::Error>> {
        for (register, mask) in PROTECTION.into_iter().enumerate() {
            let value = self.read_status(register)?;
            if value & mask == 0 {
                continue;
            }
            if self.read_status(1)? & STATUS_2_SRL != 0 {
                return Err(Error::Protected);
            }
            #[cfg(feature = "log")]
            info!(
                target: "store",
                "Clearing the W25Q16JV's write protection ({:#04x}) in status register {}",
                value & mask,
                register + 1
            );
            self.spi.write(&[WRITE_ENABLE]).map_err(Error::Spi)?;
            self.spi
                .write(&[WRITE_STATUS[register], value & !mask])
                .map_err(Error::Spi)?;
            self.wait_idle()?;
            if self.read_status(register)? & mask != 0 {
                return Err(Error::Protected);
            }
        }
        Ok(())
    }

    /// Sends `command` with the 24-bit address `addr`, then `data`, after a write enable, and
    /// waits until the chip is done: up to 400 ms for a sector erase, 3 ms for a page program.
    fn modify(&mut self, command: u8, addr: u32, data: &[u8]) -> Result<(), Error<S::Error>> {
        self.spi.write(&[WRITE_ENABLE]).map_err(Error::Spi)?;
        self.spi
            .transaction(&mut [
                Operation::Write(&with_addr(command, addr)),
                Operation::Write(data),
            ])
            .map_err(Error::Spi)?;
        self.wait_idle()
    }

    fn wait_idle(&mut self) -> Result<(), Error<S::Error>> {
        while self.is_busy()? {}
        Ok(())
    }

    fn is_busy(&mut self) -> Result<bool, Error<S::Error>> {
        Ok(self.read_status(0)? & STATUS_1_BUSY != 0)
    }

    /// Reads status register `register + 1`.
    fn read_status(&mut self, register: usize) -> Result<u8, Error<S::Error>> {
        let mut status = [0];
        self.spi
            .transaction(&mut [
                Operation::Write(&[READ_STATUS[register]]),
                Operation::Read(&mut status),
            ])
            .map_err(Error::Spi)?;
        Ok(status[0])
    }
}

fn with_addr(command: u8, addr: u32) -> [u8; 4] {
    let [_, a2, a1, a0] = addr.to_be_bytes();
    [command, a2, a1, a0]
}

impl<S: SpiDevice> ErrorType for W25q16jv<S> {
    type Error = Error<S::Error>;
}

impl<S: SpiDevice> ReadNorFlash for W25q16jv<S> {
    const READ_SIZE: usize = 1;

    fn read(&mut self, offset: u32, bytes: &mut [u8]) -> Result<(), Self::Error> {
        check_read(self, offset, bytes.len())?;
        self.spi
            .transaction(&mut [
                Operation::Write(&with_addr(READ_DATA, offset)),
                Operation::Read(bytes),
            ])
            .map_err(Error::Spi)
    }

    fn capacity(&self) -> usize {
        CAPACITY
    }
}

impl<S: SpiDevice> NorFlash for W25q16jv<S> {
    const WRITE_SIZE: usize = 1;
    const ERASE_SIZE: usize = SECTOR_SIZE;

    fn erase(&mut self, from: u32, to: u32) -> Result<(), Self::Error> {
        check_erase(self, from, to)?;
        for addr in (from..to).step_by(SECTOR_SIZE) {
            self.modify(SECTOR_ERASE, addr, &[])?;
        }
        Ok(())
    }

    fn write(&mut self, offset: u32, bytes: &[u8]) -> Result<(), Self::Error> {
        check_write(self, offset, bytes.len())?;
        let mut addr = offset;
        let mut rest = bytes;
        while !rest.is_empty() {
            // Up to the end of the page.
            let len = rest.len().min(PAGE_SIZE - addr as usize % PAGE_SIZE);
            let (chunk, after) = rest.split_at(len);
            self.modify(PAGE_PROGRAM, addr, chunk)?;
            addr += len as u32;
            rest = after;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use core::convert::Infallible;
    use core::mem;

    use embedded_hal::spi::ErrorType as SpiErrorType;

    use super::*;

    /// The chip, as far as the driver uses it.
    struct Chip {
        id: [u8; 3],
        status: [u8; 3],
        write_enabled: bool,
        memory: Vec<u8>,
        page_programs: usize,
    }

    fn chip() -> Chip {
        Chip {
            id: [0xEF, 0x40, 0x15],
            status: [0; 3],
            write_enabled: false,
            memory: vec![0xFF; CAPACITY],
            page_programs: 0,
        }
    }

    impl SpiErrorType for Chip {
        type Error = Infallible;
    }

    impl SpiDevice for Chip {
        fn transaction(&mut self, operations: &mut [Operation<'_, u8>]) -> Result<(), Infallible> {
            let mut sent = Vec::new();
            let mut answered = false;
            for operation in operations {
                match operation {
                    Operation::Write(bytes) => sent.extend_from_slice(bytes),
                    Operation::Read(bytes) => {
                        self.answer(&sent, bytes);
                        answered = true;
                    }
                    _ => panic!("the driver only writes and reads"),
                }
            }
            if !answered {
                self.execute(&sent);
            }
            Ok(())
        }
    }

    impl Chip {
        fn answer(&self, sent: &[u8], bytes: &mut [u8]) {
            match sent[0] {
                JEDEC_ID => bytes.copy_from_slice(&self.id),
                READ_DATA => {
                    let addr = address(sent);
                    bytes.copy_from_slice(&self.memory[addr..addr + bytes.len()]);
                }
                command => {
                    let register = READ_STATUS.iter().position(|&read| read == command);
                    bytes[0] = self.status[register.expect("a read command")];
                }
            }
        }

        fn execute(&mut self, sent: &[u8]) {
            match sent[0] {
                RELEASE_POWER_DOWN => {}
                WRITE_ENABLE => self.write_enabled = true,
                PAGE_PROGRAM => {
                    if mem::take(&mut self.write_enabled) {
                        let addr = address(sent);
                        let page = addr - addr % PAGE_SIZE;
                        // Past the page's end, back to its start.
                        for (i, byte) in sent[4..].iter().enumerate() {
                            self.memory[page + (addr + i) % PAGE_SIZE] &= byte;
                        }
                        self.page_programs += 1;
                    }
                }
                SECTOR_ERASE => {
                    if mem::take(&mut self.write_enabled) {
                        let addr = address(sent);
                        let sector = addr - addr % SECTOR_SIZE;
                        self.memory[sector..sector + SECTOR_SIZE].fill(0xFF);
                    }
                }
                command => {
                    let register = WRITE_STATUS.iter().position(|&write| write == command);
                    let register = register.expect("a write command");
                    if mem::take(&mut self.write_enabled) && self.status[1] & STATUS_2_SRL == 0 {
                        self.status[register] = sent[1];
                    }
                }
            }
        }
    }

    fn address(sent: &[u8]) -> usize {
        usize::from(sent[1]) << 16 | usize::from(sent[2]) << 8 | usize::from(sent[3])
    }

    struct NoDelay;

    impl DelayNs for NoDelay {
        fn delay_ns(&mut self, _: u32) {}
    }

    #[test]
    fn both_series_are_found_with_their_jedec_id() {
        for id in [[0xEF, 0x40, 0x15], [0xEF, 0x70, 0x15]] {
            let flash = W25q16jv::new(Chip { id, ..chip() }, &mut NoDelay).unwrap();
            assert_eq!(flash.jedec_id(), id);
        }
    }

    #[test]
    fn another_chip_is_refused() {
        let id = [0xC2, 0x20, 0x15];
        let result = W25q16jv::new(Chip { id, ..chip() }, &mut NoDelay);
        assert!(matches!(result, Err(Error::UnexpectedId(unexpected)) if unexpected == id));
    }

    #[test]
    fn write_protection_is_cleared_and_the_other_bits_kept() {
        // BP0-2, then CMP and QE, then WPS.
        let status = [0x1C, 0x40 | 0x02, 0x04];
        let flash = W25q16jv::new(Chip { status, ..chip() }, &mut NoDelay).unwrap();
        assert_eq!(flash.spi.status, [0x00, 0x02, 0x00]);
    }

    #[test]
    fn locked_write_protection_is_refused() {
        let status = [0x04, STATUS_2_SRL, 0x00];
        let result = W25q16jv::new(Chip { status, ..chip() }, &mut NoDelay);
        assert!(matches!(result, Err(Error::Protected)));
    }

    #[test]
    fn writes_are_split_at_page_ends() {
        let mut flash = W25q16jv::new(chip(), &mut NoDelay).unwrap();
        let data: Vec<u8> = (0..300).map(|i| i as u8).collect();
        flash.write(250, &data).unwrap();
        // 250 to 256, 256 to 512, 512 to 550.
        assert_eq!(flash.spi.page_programs, 3);
        let mut read = vec![0; data.len()];
        flash.read(250, &mut read).unwrap();
        assert_eq!(read, data);
    }

    #[test]
    fn erases_go_by_sector_within_the_chip() {
        let mut flash = W25q16jv::new(chip(), &mut NoDelay).unwrap();
        flash.write(0, &[0; 3 * SECTOR_SIZE]).unwrap();
        flash
            .erase(SECTOR_SIZE as u32, 2 * SECTOR_SIZE as u32)
            .unwrap();
        let mut read = vec![0; 3 * SECTOR_SIZE];
        flash.read(0, &mut read).unwrap();
        assert!(read[..SECTOR_SIZE].iter().all(|&byte| byte == 0));
        assert!(
            read[SECTOR_SIZE..2 * SECTOR_SIZE]
                .iter()
                .all(|&byte| byte == 0xFF)
        );
        assert!(read[2 * SECTOR_SIZE..].iter().all(|&byte| byte == 0));
        assert!(matches!(flash.erase(1, 4096), Err(Error::NotAligned)));
        let end = CAPACITY as u32;
        assert!(matches!(flash.read(end, &mut [0]), Err(Error::OutOfBounds)));
    }
}
