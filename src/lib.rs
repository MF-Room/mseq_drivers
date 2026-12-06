//! Drivers for the chips of the MSeq board, generic over the embedded-hal traits: what both its
//! kernel, [mseq_rt](https://github.com/MF-Room/mseq_rt), and the server that
//! [mseq_link](https://github.com/MF-Room/mseq_link) loads into its RAM need.
//!
//! | Module | Chip | Bus |
//! |---|---|---|
//! | [`ssd1309`], [`i2c`], [`canvas`] | The OLED module (HS242L03B2C01, SSD1309, 128 × 64), on the I2C header J1 | I2C, pulled up on the module |
//! | [`w25q16jv`] | The 2 MiB NOR flash, W25Q16JV (U7) | SPI |
//!
//! The `log` feature turns on the NOR driver's logs.

#![cfg_attr(not(test), no_std)]

pub mod canvas;
pub mod i2c;
pub mod ssd1309;
pub mod w25q16jv;
