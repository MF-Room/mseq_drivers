//! The screen's image, on which embedded-graphics draws: 128 × 64 pixels, 1 bit each, in the
//! layout of the SSD1309's RAM, which [`Ssd1309::show`](crate::ssd1309::Ssd1309::show) then
//! takes as is.

use core::convert::Infallible;

use embedded_graphics::{
    Drawable, Pixel,
    draw_target::DrawTarget,
    geometry::{OriginDimensions, Point, Size},
    mono_font::{MonoTextStyle, ascii::FONT_6X10},
    pixelcolor::BinaryColor,
    text::{Baseline, Text},
};

use crate::ssd1309::{Frame, HEIGHT, PAGES, WIDTH};

/// The height of a line of text: its font's, 6 × 10.
const LINE_HEIGHT: usize = 10;
/// The characters a line of text shows, at most.
pub const COLUMNS: usize = WIDTH / 6;
/// The lines of text the screen shows, at most.
pub const LINES: usize = HEIGHT / LINE_HEIGHT;

/// The screen's image, to draw on.
pub struct Canvas {
    frame: Frame,
}

impl Canvas {
    /// A blank canvas.
    pub const fn new() -> Self {
        Self {
            frame: [[0; WIDTH]; PAGES],
        }
    }

    /// The image, for [`Ssd1309::show`](crate::ssd1309::Ssd1309::show).
    pub fn frame(&self) -> &Frame {
        &self.frame
    }

    /// Draws `lines`, alone, one under the other from the top left, in the 6 × 10 font: the first
    /// [`LINES`] lines show, of [`COLUMNS`] characters each, the rest is cut. The font's
    /// characters are ASCII's: others show as `?`.
    pub fn draw_lines<'a>(&mut self, lines: impl IntoIterator<Item = &'a str>) {
        let Ok(()) = self.clear(BinaryColor::Off);
        let style = MonoTextStyle::new(&FONT_6X10, BinaryColor::On);
        for (row, line) in (0..LINES as i32).zip(lines) {
            // Not a part of the next character.
            let line = match line.char_indices().nth(COLUMNS) {
                Some((end, _)) => &line[..end],
                None => line,
            };
            let origin = Point::new(0, LINE_HEIGHT as i32 * row);
            let Ok(_) = Text::with_baseline(line, origin, style, Baseline::Top).draw(self);
        }
    }
}

impl Default for Canvas {
    fn default() -> Self {
        Self::new()
    }
}

impl OriginDimensions for Canvas {
    fn size(&self) -> Size {
        Size::new(WIDTH as u32, HEIGHT as u32)
    }
}

impl DrawTarget for Canvas {
    type Color = BinaryColor;
    type Error = Infallible;

    fn draw_iter<I>(&mut self, pixels: I) -> Result<(), Infallible>
    where
        I: IntoIterator<Item = Pixel<BinaryColor>>,
    {
        for Pixel(point, color) in pixels {
            let (Ok(x), Ok(y)) = (usize::try_from(point.x), usize::try_from(point.y)) else {
                continue;
            };
            if x >= WIDTH || y >= HEIGHT {
                continue;
            }
            let byte = &mut self.frame[y / 8][x];
            let bit = 1 << (y % 8);
            match color {
                BinaryColor::On => *byte |= bit,
                BinaryColor::Off => *byte &= !bit,
            }
        }
        Ok(())
    }

    fn clear(&mut self, color: BinaryColor) -> Result<(), Infallible> {
        let byte = match color {
            BinaryColor::On => 0xFF,
            BinaryColor::Off => 0x00,
        };
        self.frame = [[byte; WIDTH]; PAGES];
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows with a pixel on, in `frame`.
    fn rows_on(frame: &Frame) -> Vec<usize> {
        (0..HEIGHT)
            .filter(|&y| frame[y / 8].iter().any(|byte| byte & 1 << (y % 8) != 0))
            .collect()
    }

    #[test]
    fn a_pixel_is_its_page_s_bit_for_its_row() {
        let mut canvas = Canvas::new();
        let pixels = [
            Pixel(Point::new(3, 10), BinaryColor::On),
            Pixel(Point::new(127, 63), BinaryColor::On),
        ];
        let Ok(()) = canvas.draw_iter(pixels);
        assert_eq!(canvas.frame()[1][3], 1 << 2);
        assert_eq!(canvas.frame()[7][127], 1 << 7);
        let Ok(()) = canvas.draw_iter([Pixel(Point::new(3, 10), BinaryColor::Off)]);
        assert_eq!(canvas.frame()[1][3], 0);
    }

    #[test]
    fn pixels_off_the_panel_are_left_out() {
        let mut canvas = Canvas::new();
        let pixels = [
            Point::new(-1, 0),
            Point::new(0, -1),
            Point::new(WIDTH as i32, 0),
            Point::new(0, HEIGHT as i32),
        ]
        .map(|point| Pixel(point, BinaryColor::On));
        let Ok(()) = canvas.draw_iter(pixels);
        assert_eq!(canvas.frame(), Canvas::new().frame());
    }

    #[test]
    fn lines_go_one_under_the_other_alone() {
        let mut canvas = Canvas::new();
        let Ok(()) = canvas.clear(BinaryColor::On);
        canvas.draw_lines(["", "M"]);
        let rows = rows_on(canvas.frame());
        assert!(!rows.is_empty());
        assert!(
            rows.iter()
                .all(|row| (LINE_HEIGHT..2 * LINE_HEIGHT).contains(row))
        );
    }

    #[test]
    fn what_does_not_fit_is_cut() {
        let long = "M".repeat(COLUMNS + 5);
        let mut canvas = Canvas::new();
        canvas.draw_lines([long.as_str(); LINES + 2]);
        let mut fitting = Canvas::new();
        fitting.draw_lines([&long[..COLUMNS]; LINES]);
        assert_eq!(canvas.frame(), fitting.frame());
        assert!(
            rows_on(canvas.frame())
                .iter()
                .all(|&row| row < LINES * LINE_HEIGHT)
        );
    }
}
