# mseq_drivers

[![crates.io](https://img.shields.io/crates/v/mseq_drivers.svg)](https://crates.io/crates/mseq_drivers)
[![docs.rs](https://img.shields.io/docsrs/mseq_drivers)](https://docs.rs/mseq_drivers)
[![CI](https://github.com/MF-Room/mseq_drivers/actions/workflows/ci.yml/badge.svg)](https://github.com/MF-Room/mseq_drivers/actions/workflows/ci.yml)
[![License: LGPL v2.1](https://img.shields.io/badge/License-LGPL_v2.1-blue.svg)](LICENSE)

Drivers for the chips of the MSeq board, generic over the
[embedded-hal](https://crates.io/crates/embedded-hal) 1.0 traits. Two programs on the board share
them:
- its kernel, [mseq_rt](https://github.com/MF-Room/mseq_rt), which runs the board's apps;
- the server that [mseq_link](https://github.com/MF-Room/mseq_link) loads into its RAM, to write
  the board's flashes over USB.

| Module | What it does | Chip |
|---|---|---|
| `ssd1309` | Initializes the OLED module and shows frames on it, writing only the bytes that changed | SSD1309, on the HS242L03B2C01 module (128 × 64) plugged into the I2C header J1 |
| `i2c` | Checks that the module is there, and frees the bus when a reset cut a transfer | The same, before the I2C peripheral takes the lines |
| `canvas` | The frame, as an embedded-graphics `DrawTarget`, and lines of text in the 6 × 10 font | |
| `w25q16jv` | The 2 MiB NOR flash, as embedded-storage's `NorFlash` | W25Q16JV (U7), on SPI |

The crate depends on no HAL. On the board, the code that uses it does two things:
- it sets the pins up;
- it hands the drivers the HAL's I2C, SPI device and delay.

## The screen after a reset

The MCU's reset, from the board's RESET button, doesn't reset the OLED module. If the reset lands
in the middle of a transfer, the module goes on sending the bit it was at, and holds SDA low until
SCL clocks that bit out. The I2C peripheral then sees a busy bus, and the screen stays blank until
the board is switched off and on.

`i2c::free_bus` clocks SCL until the module lets go of SDA, at most 9 times, then sends a STOP.
Call it before handing the lines to the I2C peripheral. With stm32f4xx-hal, on the board's PB6
(SCL) and PB7 (SDA):

```rust,ignore
// Open drain, released, against pull-downs: without the module, nothing pulls the lines up.
let mut scl = pb6.into_open_drain_output_in_state(PinState::High).internal_resistor(Pull::Down);
let mut sda = pb7.into_open_drain_output_in_state(PinState::High).internal_resistor(Pull::Down);
match mseq_drivers::i2c::free_bus(&mut scl, &mut sda, &mut delay) {
    Ok(clocks) => {
        // Freed after `clocks` clocks, 0 if the bus was idle: hand the lines to I2C1.
        let scl = scl.into_alternate::<4>().set_open_drain().internal_resistor(Pull::None);
        let sda = sda.into_alternate::<4>().set_open_drain().internal_resistor(Pull::None);
        let panel = Ssd1309::new(I2c::new(i2c1, (scl, sda), 400.kHz(), &mut rcc));
    }
    // No module, or a line held low: the HAL's I2C would wait on the bus forever.
    Err(NotIdle { scl_high, sda_high }) => {}
}
```

## Features

`log` turns on the NOR driver's logs, under the `store` target: the chip's JEDEC ID, and the write
protection it clears. It is off by default.

## Development

```sh
make lint  # rustfmt, and clippy for the PC and the board, with and without `log`
make test  # the tests, on the PC, against fakes of the chips
```

## License

Licensed under the GNU Lesser General Public License, version 2.1 only (`LGPL-2.1-only`). See
[LICENSE](LICENSE).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
mseq_drivers by you shall be licensed as LGPL-2.1-only, without any additional terms or
conditions.
