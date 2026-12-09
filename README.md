# mseq_drivers

[![crates.io](https://img.shields.io/crates/v/mseq_drivers.svg)](https://crates.io/crates/mseq_drivers)
[![docs.rs](https://img.shields.io/docsrs/mseq_drivers)](https://docs.rs/mseq_drivers)
[![CI](https://github.com/MF-Room/mseq_drivers/actions/workflows/ci.yml/badge.svg)](https://github.com/MF-Room/mseq_drivers/actions/workflows/ci.yml)
[![License: LGPL v2.1](https://img.shields.io/badge/License-LGPL_v2.1-blue.svg)](LICENSE)

Drivers for the chips of the [MSeq board](https://github.com/MF-Room/mseq_pcb), generic over the
[embedded-hal](https://crates.io/crates/embedded-hal) 1.0 traits.

They are the ones of [mseq_rt](https://github.com/MF-Room/mseq_rt), which runs MIDI sequencers on
the board, and of [mseq_link](https://github.com/MF-Room/mseq_link), which programs the board
through its USB-C port. To write an app for the board, start there.

## API

| Chip | API | What it does |
|---|---|---|
| OLED, SSD1309 | `ssd1309::Ssd1309::new(i2c)` | Finds the module at 0x3C or 0x3D, initializes it, blanks it |
| | `.show(&frame)` | Writes the bytes of the frame that changed, and returns how many |
| | `canvas::Canvas` | The 128 × 64 frame, as an embedded-graphics `DrawTarget` |
| | `.draw_lines(lines)` | Text: up to 6 lines of 21 characters, in the 6 × 10 font |
| | `i2c::free_bus(&mut scl, &mut sda, &mut delay)` | Before I2C takes the lines: checks that the module is there, and frees the bus if a reset cut a transfer, which would leave the screen blank |
| NOR flash, W25Q16JV | `w25q16jv::W25q16jv::new(spi, &mut delay)` | Wakes the chip, checks its JEDEC ID, clears its write protection |
| | `NorFlash`, `ReadNorFlash` | embedded-storage's: reads and writes of any length, erases by 4 KiB sector |

```rust,ignore
let mut panel = Ssd1309::new(i2c)?;
let mut canvas = Canvas::new();
canvas.draw_lines(["mseq", "Playing"]);
panel.show(canvas.frame())?;

let mut nor = W25q16jv::new(spi, &mut delay)?;
nor.write(0, b"objects")?;
```

The `log` feature turns on the NOR driver's logs, under the `store` target.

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
