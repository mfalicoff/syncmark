//! What the SyncMark e-paper shows, and the panel drivers.
//!
//! - [`Bitmap`]: a 1 bit per pixel image in the RAM layout of the Solomon controllers;
//!   [`Framebuffer`] is the 200 x 200 one of the 1.54" panel, [`screen426::Framebuffer`] the
//!   800 x 480 one of the 4.26" panel (Xteink X4).
//! - [`render`]: draws a [`View`] (the bookmark's [`Screen`] plus battery and radio state) on the
//!   200 x 200 panel with `embedded-graphics`; [`screen426::render`] does the same on the 4.26"
//!   panel held in portrait. Pure, so both are tested on the host.
//! - [`Panel`]: what the firmware's display task needs from a driver. Two drivers share the
//!   command / reset / BUSY handling in [`bus`]:
//!   - [`ssd1681`]: Waveshare 1.54" V2 module on the prototype, GDEY0154D67 on the custom board;
//!   - [`ssd1677`]: Good Display GDEQ0426T82 (4.26", 800 x 480) in the Xteink X4.
#![no_std]

pub mod bus;
pub mod screen426;
pub mod ssd1677;
pub mod ssd1681;
#[cfg(test)]
mod testbus;

use embedded_graphics::mono_font::MonoTextStyle;
use embedded_graphics::mono_font::ascii::FONT_10X20;
use embedded_graphics::pixelcolor::BinaryColor;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{PrimitiveStyle, Rectangle};
use embedded_graphics::text::{Alignment, Baseline, Text, TextStyleBuilder};
use syncmark_core::refresh::Refresh;
use syncmark_core::protocol::Title;
use syncmark_core::{Screen, SyncStatus};

pub const WIDTH: u32 = 200;
pub const HEIGHT: u32 = 200;
/// Bytes in one full image (1 bit per pixel).
pub const BUFFER_LEN: usize = (WIDTH * HEIGHT / 8) as usize;

/// A `W` x `H` 1-bit image laid out as the Solomon controllers (SSD1681, SSD1677) expect it:
/// rows top to bottom, 8 pixels per byte, leftmost pixel in the most significant bit,
/// **1 = white**. `LEN` must be `W * H / 8` (checked at compile time; stable Rust cannot compute
/// it from `W` and `H` in the type).
///
/// Draw with [`BinaryColor::On`] for black ink.
#[derive(Clone, PartialEq, Eq)]
pub struct Bitmap<const W: u32, const H: u32, const LEN: usize>(pub [u8; LEN]);

/// The 200 x 200 image of the 1.54" panel (SSD1681).
pub type Framebuffer = Bitmap<WIDTH, HEIGHT, BUFFER_LEN>;

impl<const W: u32, const H: u32, const LEN: usize> Bitmap<W, H, LEN> {
    pub const WIDTH: u32 = W;
    pub const HEIGHT: u32 = H;

    /// An all-white image.
    pub const fn white() -> Self {
        const {
            assert!(W.is_multiple_of(8), "rows are whole bytes");
            assert!(LEN == (W as usize) * (H as usize) / 8, "LEN must be W * H / 8");
        }
        Self([0xff; LEN])
    }

    pub fn bytes(&self) -> &[u8; LEN] {
        &self.0
    }

    pub fn clear_white(&mut self) {
        self.0.fill(0xff);
    }

    /// True if the pixel is black. Out-of-range pixels are white.
    pub fn is_black(&self, x: u32, y: u32) -> bool {
        if x >= W || y >= H {
            return false;
        }
        let i = (y * W + x) as usize;
        self.0[i / 8] & (0x80 >> (i % 8)) == 0
    }

    /// Black pixels inside `area`.
    pub fn black_in(&self, area: Rectangle) -> u32 {
        area.points().filter(|p| p.x >= 0 && p.y >= 0 && self.is_black(p.x as u32, p.y as u32)).count() as u32
    }

    /// Set one pixel (`true`: black). Out-of-range pixels are ignored.
    pub fn set(&mut self, x: u32, y: u32, black: bool) {
        if x >= W || y >= H {
            return;
        }
        let i = (y * W + x) as usize;
        let mask = 0x80u8 >> (i % 8);
        if black {
            self.0[i / 8] &= !mask;
        } else {
            self.0[i / 8] |= mask;
        }
    }
}

impl<const W: u32, const H: u32, const LEN: usize> Default for Bitmap<W, H, LEN> {
    fn default() -> Self {
        Self::white()
    }
}

impl<const W: u32, const H: u32, const LEN: usize> OriginDimensions for Bitmap<W, H, LEN> {
    fn size(&self) -> Size {
        Size::new(W, H)
    }
}

impl<const W: u32, const H: u32, const LEN: usize> DrawTarget for Bitmap<W, H, LEN> {
    type Color = BinaryColor;
    type Error = core::convert::Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<BinaryColor>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
        for Pixel(p, color) in pixels {
            if p.x < 0 || p.y < 0 {
                continue;
            }
            self.set(p.x as u32, p.y as u32, color == BinaryColor::On);
        }
        Ok(())
    }
}

/// An e-paper panel driver as a firmware's display task uses it: show `new` with a full or a
/// partial refresh, then leave the panel asleep.
#[allow(async_fn_in_trait, reason = "single-threaded embedded executors; no Send bound needed")]
pub trait Panel {
    /// The panel's image (a [`Bitmap`] of its size).
    type Frame;
    type Error;

    /// Show `new`. For [`Refresh::Partial`], `previous` must be what the panel shows now (the
    /// controller's differential waveform compares the two).
    async fn update(&mut self, new: &Self::Frame, previous: &Self::Frame, refresh: Refresh) -> Result<(), Self::Error>;
}

/// The radio's part in what the screen shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Off,
    /// Advertising, waiting for the phone.
    Searching,
    Connected,
}

/// The pairing screen, which replaces the page screen while it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pairing {
    /// Pairing mode: advertising, waiting for a phone.
    Waiting,
    /// Show this 6-digit passkey; the reader types it on the phone.
    Passkey(u32),
    /// A phone is bonded.
    Paired,
    Failed,
    /// Sync was pressed but no phone is paired yet.
    NotPaired,
}

/// Everything the screen shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    pub screen: Screen,
    /// Last battery reading, 0 if unknown.
    pub battery_mv: u16,
    pub link: Link,
    /// Show the pairing screen instead of the page.
    pub pairing: Option<Pairing>,
    /// The current slot's book, as the companion last sent it (empty: not known). Only the
    /// X4 screen has room for it.
    pub title: Title,
    /// Where the ebook of the current slot is, as a paper page, from the companion's last
    /// [`syncmark_core::protocol::RemotePage`] (0: not known). See [`ebook`].
    pub ebook_page: u16,
}

/// The paper book against the ebook, for the current slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ebook {
    /// Nothing to say: the ebook's page is not known or behind (a slot not read in the last
    /// sync), the bookmark is syncing (what it knows is about to change), or the reader turned
    /// pages since (the "to sync" count says so).
    Quiet,
    /// The ebook is `by` pages past the paper page, at `page`: turn the paper book to `page`.
    Ahead { page: u16, by: u16 },
    /// Nothing waits to be synced and the ebook is on the paper page. (The companion sends the
    /// paper page itself when its mapping reads the ebook within a page of it.)
    InSync,
}

/// Between the Sync press and the phone's answer. Once the answer is in (Synced or Failed) the
/// result shows, even while the link is still being closed: the link going down afterwards then
/// changes nothing on screen.
pub fn sync_in_progress(view: &View) -> bool {
    match (view.link, view.screen.sync) {
        (_, SyncStatus::Syncing) | (Link::Searching, _) | (Link::Connected, SyncStatus::Idle) => true,
        (Link::Connected | Link::Off, _) => false,
    }
}

/// What the screen says about the ebook. Turning pages updates it at once: catching up with the
/// ebook clears "ahead".
pub fn ebook(view: &View) -> Ebook {
    let (paper, ebook) = (view.screen.page, view.ebook_page);
    match () {
        _ if ebook == 0 || sync_in_progress(view) => Ebook::Quiet,
        _ if ebook > paper => Ebook::Ahead { page: ebook, by: ebook - paper },
        _ if ebook == paper && view.screen.pending == 0 => Ebook::InSync,
        _ => Ebook::Quiet,
    }
}

/// Battery level in percent from a single-cell LiPo voltage (rough resting-voltage curve;
/// 0 if unknown).
pub fn battery_percent(mv: u16) -> u8 {
    // (mV, %) points of a typical LiPo discharge curve at low load.
    const CURVE: [(u16, u8); 7] = [(3300, 0), (3600, 10), (3700, 30), (3800, 55), (3900, 70), (4000, 82), (4200, 100)];
    if mv == 0 || mv <= CURVE[0].0 {
        return 0;
    }
    for pair in CURVE.windows(2) {
        let ((v0, p0), (v1, p1)) = (pair[0], pair[1]);
        if mv <= v1 {
            return p0 + ((u32::from(mv - v0) * u32::from(p1 - p0)) / u32::from(v1 - v0)) as u8;
        }
    }
    100
}

/// Below this the screen says "LOW BATTERY" (requirement F13: ~15 %).
pub const LOW_BATTERY_PERCENT: u8 = 15;

/// Where things are on the 200 x 200 panel.
pub mod layout {
    use embedded_graphics::prelude::*;
    use embedded_graphics::primitives::Rectangle;

    pub const TOP_BAR: Rectangle = Rectangle::new(Point::new(0, 0), Size::new(200, 30));
    pub const BATTERY: Rectangle = Rectangle::new(Point::new(160, 7), Size::new(32, 16));
    pub const DIGITS: Rectangle = Rectangle::new(Point::new(0, 44), Size::new(200, 100));
    pub const BOTTOM_BAR: Rectangle = Rectangle::new(Point::new(0, 162), Size::new(200, 38));
    pub const DIGIT_W: u32 = 40;
    pub const DIGIT_H: u32 = 100;
    pub const DIGIT_GAP: u32 = 8;
    pub const SEGMENT: u32 = 10;

    /// Pairing screen: the 6-digit passkey, smaller digits so all six fit.
    pub const PASSKEY: Rectangle = Rectangle::new(Point::new(0, 80), Size::new(200, 64));
    pub const PASSKEY_DIGIT_W: u32 = 26;
    pub const PASSKEY_DIGIT_H: u32 = 64;
    pub const PASSKEY_GAP: u32 = 6;
    pub const PASSKEY_SEGMENT: u32 = 6;
    /// Pairing screen: instruction lines above the passkey.
    pub const PAIR_TEXT: Rectangle = Rectangle::new(Point::new(0, 40), Size::new(200, 40));
}

/// Size of a seven-segment digit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DigitSize {
    pub width: u32,
    pub height: u32,
    pub stroke: u32,
}

impl DigitSize {
    /// The page number.
    pub const PAGE: Self = Self { width: layout::DIGIT_W, height: layout::DIGIT_H, stroke: layout::SEGMENT };
    /// The pairing passkey.
    pub const PASSKEY: Self = Self { width: layout::PASSKEY_DIGIT_W, height: layout::PASSKEY_DIGIT_H, stroke: layout::PASSKEY_SEGMENT };
}

/// Draw `view` on a white `fb`.
pub fn render(view: &View, fb: &mut Framebuffer) {
    fb.clear_white();
    if let Some(pairing) = view.pairing {
        render_pairing(view, pairing, fb);
        return;
    }
    let ink = BinaryColor::On;
    let text = MonoTextStyle::new(&FONT_10X20, ink);
    let left = TextStyleBuilder::new().baseline(Baseline::Top).alignment(Alignment::Left).build();
    let right = TextStyleBuilder::new().baseline(Baseline::Top).alignment(Alignment::Right).build();
    let fill = PrimitiveStyle::with_fill(ink);
    let mut line = heapless_str::Str::<24>::new();

    // Top bar: book slot, battery.
    line.clear();
    line.push_fmt(format_args!("BOOK {}", view.screen.slot + 1));
    Text::with_text_style(line.as_str(), Point::new(4, 5), text, left).draw(fb).ok();
    draw_battery(fb, view.battery_mv);
    Rectangle::new(Point::new(0, 34), Size::new(WIDTH, 2)).into_styled(fill).draw(fb).ok();

    // The page number, as big as it fits.
    draw_number(fb, view.screen.page);

    // Bottom bar: sync / radio state (or where the ebook is) on the left, pending events on the
    // right. An ebook that is ahead matters more than "SYNCED", not more than a failure.
    Rectangle::new(Point::new(0, 156), Size::new(WIDTH, 2)).into_styled(fill).draw(fb).ok();
    line.clear();
    match (ebook(view), view.screen.sync) {
        (_, SyncStatus::Failed) => line.push_fmt(format_args!("{}", status_text(view))),
        (Ebook::Ahead { page, .. }, _) => line.push_fmt(format_args!("EBOOK AT {}", page)),
        (Ebook::InSync, SyncStatus::Idle) if status_text(view).is_empty() => line.push_fmt(format_args!("IN SYNC")),
        _ => line.push_fmt(format_args!("{}", status_text(view))),
    }
    Text::with_text_style(line.as_str(), Point::new(4, 170), text, left).draw(fb).ok();
    if view.screen.pending > 0 {
        line.clear();
        let marker = if view.screen.dropped > 0 { "!" } else { "" };
        line.push_fmt(format_args!("{}{}", marker, view.screen.pending));
        Text::with_text_style(line.as_str(), Point::new(WIDTH as i32 - 4, 170), text, right).draw(fb).ok();
    }
}

/// The sync / radio state line of the page screen (empty when idle with nothing to say).
///
/// Searching for the phone, connected and sending are all "SYNCING": each step drawn on its own
/// cost a partial refresh (three in a row, under 2 s apart); the result is what the reader waits
/// for.
pub fn status_text(view: &View) -> &'static str {
    match (view.link, view.screen.sync) {
        _ if sync_in_progress(view) => "SYNCING",
        (_, SyncStatus::Synced) => "SYNCED",
        (_, SyncStatus::Failed) => "SYNC FAILED",
        // Idle, link off.
        _ if view.battery_mv != 0 && battery_percent(view.battery_mv) < LOW_BATTERY_PERCENT => "LOW BATTERY",
        _ => "",
    }
}

/// The pairing screen's two instruction lines and its status, per state.
pub fn pairing_texts(pairing: Pairing) -> (&'static str, &'static str, &'static str) {
    match pairing {
        Pairing::Waiting => ("Open the app,", "tap Pair", "PAIRING"),
        Pairing::Passkey(_) => ("Type this code", "on the phone", "PAIRING"),
        Pairing::Paired => ("Phone paired", "", "PAIRED"),
        Pairing::Failed => ("Pairing failed", "", "TRY AGAIN"),
        Pairing::NotPaired => ("No phone paired", "Hold + and -", "NOT PAIRED"),
    }
}

/// The pairing screen: title and battery on top, instructions, the passkey, status at the bottom.
fn render_pairing(view: &View, pairing: Pairing, fb: &mut Framebuffer) {
    let ink = BinaryColor::On;
    let text = MonoTextStyle::new(&FONT_10X20, ink);
    let left = TextStyleBuilder::new().baseline(Baseline::Top).alignment(Alignment::Left).build();
    let center = TextStyleBuilder::new().baseline(Baseline::Top).alignment(Alignment::Center).build();
    let fill = PrimitiveStyle::with_fill(ink);
    let mid = WIDTH as i32 / 2;

    Text::with_text_style("PAIR PHONE", Point::new(4, 5), text, left).draw(fb).ok();
    draw_battery(fb, view.battery_mv);
    Rectangle::new(Point::new(0, 34), Size::new(WIDTH, 2)).into_styled(fill).draw(fb).ok();

    let (line1, line2, status) = pairing_texts(pairing);
    let top = layout::PAIR_TEXT.top_left.y;
    Text::with_text_style(line1, Point::new(mid, top), text, center).draw(fb).ok();
    Text::with_text_style(line2, Point::new(mid, top + 20), text, center).draw(fb).ok();
    match pairing {
        Pairing::Passkey(key) => draw_passkey(fb, key),
        Pairing::NotPaired => {
            Text::with_text_style("for 5 s to pair", Point::new(mid, top + 40), text, center).draw(fb).ok();
        }
        _ => {}
    }

    Rectangle::new(Point::new(0, 156), Size::new(WIDTH, 2)).into_styled(fill).draw(fb).ok();
    Text::with_text_style(status, Point::new(4, 170), text, left).draw(fb).ok();
}

/// The six digits of a passkey (leading zeros kept), centred in [`layout::PASSKEY`].
fn draw_passkey(fb: &mut Framebuffer, key: u32) {
    use layout::*;
    let size = DigitSize::PASSKEY;
    let total = 6 * PASSKEY_DIGIT_W + 5 * PASSKEY_GAP;
    let mut x = (WIDTH.saturating_sub(total) / 2) as i32;
    let mut divisor = 100_000;
    for _ in 0..6 {
        let digit = ((key / divisor) % 10) as u8;
        for r in digit_rects(Point::new(x, PASSKEY.top_left.y), digit, size) {
            r.into_styled(PrimitiveStyle::with_fill(BinaryColor::On)).draw(fb).ok();
        }
        x += (PASSKEY_DIGIT_W + PASSKEY_GAP) as i32;
        divisor /= 10;
    }
}

fn draw_battery(fb: &mut Framebuffer, mv: u16) {
    let ink = BinaryColor::On;
    let body = layout::BATTERY;
    body.into_styled(PrimitiveStyle::with_stroke(ink, 2)).draw(fb).ok();
    // Terminal nub.
    Rectangle::new(Point::new(body.top_left.x + body.size.width as i32, body.top_left.y + 4), Size::new(3, 8))
        .into_styled(PrimitiveStyle::with_fill(ink))
        .draw(fb)
        .ok();
    if mv == 0 {
        return;
    }
    let inner_w = body.size.width - 6;
    let level = (u32::from(battery_percent(mv)) * inner_w).div_ceil(100);
    Rectangle::new(body.top_left + Point::new(3, 3), Size::new(level, body.size.height - 6))
        .into_styled(PrimitiveStyle::with_fill(ink))
        .draw(fb)
        .ok();
}

/// Segments a..g of each digit, bit 0 = a.
const DIGIT_SEGMENTS: [u8; 10] = [0x3f, 0x06, 0x5b, 0x4f, 0x66, 0x6d, 0x7d, 0x07, 0x7f, 0x6f];

fn draw_number(fb: &mut Framebuffer, n: u16) {
    let mut digits = [0u8; 5];
    let mut count = 0;
    let mut rest = n;
    loop {
        digits[count] = (rest % 10) as u8;
        count += 1;
        rest /= 10;
        if rest == 0 || count == digits.len() {
            break;
        }
    }
    use layout::*;
    let total = count as u32 * DIGIT_W + (count as u32 - 1) * DIGIT_GAP;
    let mut x = (WIDTH.saturating_sub(total) / 2) as i32;
    for i in (0..count).rev() {
        draw_digit(fb, Point::new(x, DIGITS.top_left.y), digits[i]);
        x += (DIGIT_W + DIGIT_GAP) as i32;
    }
}

/// A page-number seven-segment digit with its top-left corner at `at`.
pub fn segment_rects(at: Point, digit: u8) -> impl Iterator<Item = Rectangle> {
    digit_rects(at, digit, DigitSize::PAGE)
}

/// A seven-segment digit of `size` with its top-left corner at `at`.
pub fn digit_rects(at: Point, digit: u8, size: DigitSize) -> impl Iterator<Item = Rectangle> {
    #[allow(non_snake_case, reason = "W, H, T read like the drawing")]
    let DigitSize { width: W, height: H, stroke: T } = size;
    let half = H / 2;
    let rects = [
        Rectangle::new(at, Size::new(W, T)),                                                  // a
        Rectangle::new(at + Point::new((W - T) as i32, 0), Size::new(T, half)),               // b
        Rectangle::new(at + Point::new((W - T) as i32, half as i32), Size::new(T, H - half)), // c
        Rectangle::new(at + Point::new(0, (H - T) as i32), Size::new(W, T)),                  // d
        Rectangle::new(at + Point::new(0, half as i32), Size::new(T, H - half)),              // e
        Rectangle::new(at, Size::new(T, half)),                                               // f
        Rectangle::new(at + Point::new(0, (half - T / 2) as i32), Size::new(W, T)),           // g
    ];
    let mask = DIGIT_SEGMENTS[usize::from(digit % 10)];
    rects.into_iter().enumerate().filter(move |(i, _)| mask & (1 << i) != 0).map(|(_, r)| r)
}

fn draw_digit(fb: &mut Framebuffer, at: Point, digit: u8) {
    for r in segment_rects(at, digit) {
        r.into_styled(PrimitiveStyle::with_fill(BinaryColor::On)).draw(fb).ok();
    }
}

/// A tiny fixed-capacity string for formatting labels without an allocator.
pub(crate) mod heapless_str {
    use core::fmt::Write;

    pub struct Str<const N: usize> {
        buf: [u8; N],
        len: usize,
    }

    impl<const N: usize> Str<N> {
        pub const fn new() -> Self {
            Self { buf: [0; N], len: 0 }
        }

        pub fn clear(&mut self) {
            self.len = 0;
        }

        /// Append formatted text, truncated at capacity.
        pub fn push_fmt(&mut self, args: core::fmt::Arguments<'_>) {
            let _ = self.write_fmt(args);
        }

        pub fn as_str(&self) -> &str {
            // Only whole `&str`s are ever copied in, so this never fails.
            core::str::from_utf8(&self.buf[..self.len]).unwrap_or("")
        }
    }

    impl<const N: usize> Write for Str<N> {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            let room = N - self.len;
            if s.len() > room {
                return Err(core::fmt::Error);
            }
            self.buf[self.len..self.len + s.len()].copy_from_slice(s.as_bytes());
            self.len += s.len();
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::string::String;

    use super::*;

    fn view(page: u16) -> View {
        View {
            screen: Screen { slot: 0, page, sync: SyncStatus::Idle, pending: 0, dropped: 0 },
            battery_mv: 0,
            link: Link::Off,
            pairing: None,
            title: Title::empty(0),
            ebook_page: 0,
        }
    }

    fn rendered(v: &View) -> Framebuffer {
        let mut fb = Framebuffer::white();
        render(v, &mut fb);
        fb
    }

    /// ASCII art of the panel, one character per 4 x 4 block; handy when a test fails.
    fn ascii(fb: &Framebuffer) -> String {
        let mut s = String::new();
        for by in 0..HEIGHT / 4 {
            for bx in 0..WIDTH / 4 {
                let dark = fb.black_in(Rectangle::new(Point::new(bx as i32 * 4, by as i32 * 4), Size::new(4, 4)));
                s.push(if dark >= 8 {
                    '#'
                } else if dark > 0 {
                    '+'
                } else {
                    '.'
                });
            }
            s.push('\n');
        }
        s
    }

    fn center(r: Rectangle) -> (u32, u32) {
        let c = r.center();
        (c.x as u32, c.y as u32)
    }

    #[test]
    fn framebuffer_uses_ssd1681_bit_order() {
        let mut fb = Framebuffer::white();
        Pixel(Point::new(0, 0), BinaryColor::On).draw(&mut fb).unwrap();
        Pixel(Point::new(9, 1), BinaryColor::On).draw(&mut fb).unwrap();
        assert_eq!(fb.0[0], 0x7f, "leftmost pixel is the MSB, black is 0");
        assert_eq!(fb.0[25 + 1], 0xbf, "row 1 starts at byte 25");
        Pixel(Point::new(0, 0), BinaryColor::Off).draw(&mut fb).unwrap();
        assert_eq!(fb.0[0], 0xff);
        Pixel(Point::new(-1, 500), BinaryColor::On).draw(&mut fb).unwrap();
    }

    #[test]
    fn single_digit_page_is_centred_seven_segments() {
        let fb = rendered(&view(1));
        // "1" is segments b and c only.
        let x = (WIDTH as i32 - layout::DIGIT_W as i32) / 2;
        let at = Point::new(x, layout::DIGITS.top_left.y);
        let segs: std::vec::Vec<Rectangle> = segment_rects(at, 8).collect();
        let (a, b, c, g) = (segs[0], segs[1], segs[2], segs[6]);
        for lit in [b, c] {
            let (x, y) = center(lit);
            assert!(fb.is_black(x, y), "{}", ascii(&fb));
        }
        for dark in [a, g] {
            let (x, y) = center(dark);
            assert!(!fb.is_black(x, y), "{}", ascii(&fb));
        }
    }

    #[test]
    fn four_digit_page_fits_inside_the_digit_area() {
        let fb = rendered(&view(8888));
        let all = fb.black_in(layout::DIGITS);
        let outside_digits = fb.black_in(Rectangle::new(Point::new(0, 37), Size::new(WIDTH, 6)))
            + fb.black_in(Rectangle::new(Point::new(0, 145), Size::new(WIDTH, 10)));
        assert_eq!(outside_digits, 0);
        // Each 8 has all 7 segments: well over half of a 40 x 100 box per digit is ink.
        assert!(all > 4 * 2000, "{all}");
        assert!(!fb.is_black(1, 100) && !fb.is_black(198, 100), "margins stay white\n{}", ascii(&fb));
    }

    #[test]
    fn each_page_digit_differs() {
        let images: std::vec::Vec<Framebuffer> = (0..10).map(|d| rendered(&view(d))).collect();
        for i in 0..10 {
            for j in i + 1..10 {
                assert!(images[i] != images[j], "{i} and {j} render the same");
            }
        }
    }

    #[test]
    fn slot_and_status_texts_are_drawn() {
        let base = rendered(&view(5));
        assert_eq!(base.black_in(layout::BOTTOM_BAR), 0, "idle, nothing pending: empty bottom bar");

        let mut v = view(5);
        v.screen.slot = 3;
        assert!(rendered(&v).black_in(layout::TOP_BAR) != base.black_in(layout::TOP_BAR));

        let mut v = view(5);
        v.screen.sync = SyncStatus::Syncing;
        let left = Rectangle::new(Point::new(0, 162), Size::new(120, 38));
        assert!(rendered(&v).black_in(left) > 0);

        v.screen.sync = SyncStatus::Idle;
        v.screen.pending = 42;
        let right = Rectangle::new(Point::new(120, 162), Size::new(80, 38));
        let fb = rendered(&v);
        assert_eq!(fb.black_in(left), 0);
        assert!(fb.black_in(right) > 0);

        v.link = Link::Searching;
        assert!(rendered(&v).black_in(left) > 0);
    }

    #[test]
    fn battery_icon_fills_with_charge() {
        let mut v = view(1);
        let inside = Rectangle::new(layout::BATTERY.top_left + Point::new(3, 3), layout::BATTERY.size - Size::new(6, 6));
        let unknown = rendered(&v).black_in(inside);
        v.battery_mv = 3700;
        let some = rendered(&v).black_in(inside);
        v.battery_mv = 4200;
        let full = rendered(&v).black_in(inside);
        assert_eq!(unknown, 0);
        assert!(0 < some && some < full, "{unknown} {some} {full}");
        assert_eq!(full, inside.size.width * inside.size.height);
    }

    #[test]
    fn low_battery_is_shown_when_idle() {
        let mut v = view(1);
        v.battery_mv = 3400;
        assert!(battery_percent(3400) < LOW_BATTERY_PERCENT);
        assert!(rendered(&v).black_in(layout::BOTTOM_BAR) > 0);
    }

    fn pairing(p: Pairing) -> Framebuffer {
        let mut v = view(123);
        v.pairing = Some(p);
        rendered(&v)
    }

    /// Which of the six passkey digit cells show `digit` (by checking its lit / unlit segments).
    fn passkey_digit_at(fb: &Framebuffer, index: u32) -> Option<u8> {
        use layout::*;
        let total = 6 * PASSKEY_DIGIT_W + 5 * PASSKEY_GAP;
        let x = ((WIDTH - total) / 2 + index * (PASSKEY_DIGIT_W + PASSKEY_GAP)) as i32;
        let at = Point::new(x, PASSKEY.top_left.y);
        let all: std::vec::Vec<Rectangle> = digit_rects(at, 8, DigitSize::PASSKEY).collect();
        (0..10u8).find(|&d| {
            let lit: std::vec::Vec<Rectangle> = digit_rects(at, d, DigitSize::PASSKEY).collect();
            all.iter().all(|seg| {
                let (cx, cy) = center(*seg);
                fb.is_black(cx, cy) == lit.contains(seg)
            })
        })
    }

    #[test]
    fn passkey_shows_all_six_digits_with_leading_zeros() {
        let fb = pairing(Pairing::Passkey(42_917));
        let digits: std::vec::Vec<Option<u8>> = (0..6).map(|i| passkey_digit_at(&fb, i)).collect();
        assert_eq!(digits, [Some(0), Some(4), Some(2), Some(9), Some(1), Some(7)], "{}", ascii(&fb));
        assert!(!fb.is_black(1, 110) && !fb.is_black(198, 110), "margins stay white\n{}", ascii(&fb));
    }

    #[test]
    fn pairing_screen_replaces_the_page() {
        let page = rendered(&view(123));
        let waiting = pairing(Pairing::Waiting);
        assert!(waiting != page);
        assert_eq!(waiting.black_in(layout::PASSKEY), 0, "no digits until there is a passkey\n{}", ascii(&waiting));
        assert!(waiting.black_in(layout::PAIR_TEXT) > 0);
        assert!(waiting.black_in(layout::BOTTOM_BAR) > 0, "status line");
        assert!(pairing(Pairing::Passkey(999_999)).black_in(layout::PASSKEY) > 0);

        let states = [Pairing::Waiting, Pairing::Passkey(1), Pairing::Paired, Pairing::Failed, Pairing::NotPaired];
        for (i, a) in states.iter().enumerate() {
            for b in &states[i + 1..] {
                assert!(pairing(*a) != pairing(*b), "{a:?} and {b:?} render the same");
            }
        }
    }

    #[test]
    fn passkey_digits_fit_the_panel() {
        use layout::*;
        const { assert!(6 * PASSKEY_DIGIT_W + 5 * PASSKEY_GAP <= WIDTH - 8) };
        const { assert!(PASSKEY.top_left.y as u32 + PASSKEY_DIGIT_H < 156, "above the bottom bar") };
    }

    #[test]
    fn battery_percent_curve() {
        assert_eq!(battery_percent(0), 0);
        assert_eq!(battery_percent(3000), 0);
        assert_eq!(battery_percent(3650), 20);
        assert_eq!(battery_percent(4200), 100);
        assert_eq!(battery_percent(4400), 100);
        let mut last = 0;
        for mv in (3300..=4200).step_by(10) {
            let p = battery_percent(mv);
            assert!(p >= last);
            last = p;
        }
    }

    #[test]
    fn small_screen_names_the_ebook_page_when_ahead() {
        let bar = Rectangle::new(Point::new(0, 160), Size::new(150, 40));
        let mut v = view(80);
        let plain = rendered(&v);
        v.ebook_page = 143;
        let ahead = rendered(&v);
        assert!(ahead.black_in(bar) > plain.black_in(bar), "\"EBOOK AT 143\"");
        // A failure outranks it; while syncing it is not shown.
        v.screen.sync = SyncStatus::Failed;
        let mut failed = view(80);
        failed.screen.sync = SyncStatus::Failed;
        assert!(rendered(&v) == rendered(&failed));
        v.screen.sync = SyncStatus::Idle;
        v.link = Link::Searching;
        let mut searching = view(80);
        searching.link = Link::Searching;
        assert!(rendered(&v) == rendered(&searching));
        // In sync: a short note where the status goes.
        let mut v = view(143);
        v.ebook_page = 143;
        assert!(rendered(&v).black_in(bar) > 0);
    }

    #[test]
    fn every_sync_step_before_the_answer_reads_syncing() {
        let mut v = view(5);
        for (link, sync) in [(Link::Searching, SyncStatus::Idle), (Link::Searching, SyncStatus::Synced), (Link::Connected, SyncStatus::Idle), (Link::Connected, SyncStatus::Syncing)] {
            (v.link, v.screen.sync) = (link, sync);
            assert_eq!(status_text(&v), "SYNCING", "{link:?} {sync:?}");
        }
        (v.link, v.screen.sync) = (Link::Connected, SyncStatus::Synced);
        assert_eq!(status_text(&v), "SYNCED", "the answer shows before the link is down");
    }
}
