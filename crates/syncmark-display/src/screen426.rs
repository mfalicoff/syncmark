//! The 4.26" 800 x 480 panel (GDEQ0426T82, SSD1677) of the Xteink X4, held in portrait.
//!
//! - [`Framebuffer`]: the native 800 x 480 image (100 bytes per row, MSB first, 1 = white), as
//!   [`crate::ssd1677`] sends it.
//! - [`Portrait`]: a 480 x 800 drawing surface over it. The X4 is held upright with the front
//!   buttons at the bottom edge and the side buttons on the right; CrossPoint Reader's default
//!   orientation maps that view to the panel as a 90-degree clockwise rotation,
//!   `native = (y, 479 - x)` (CrossPoint `GfxRenderer::rotateCoordinates`, `Portrait`). Correct
//!   only with the driver's RAM setup (data entry `0x01`, Y window 479..0, row 0 sent first),
//!   which is CrossPoint's. **Unverified on a device**: if the screen comes out upside down,
//!   swap to CrossPoint's `PortraitInverted` mapping `(799 - y, x)` in [`Portrait`].
//! - [`render`]: the page screen and the pairing screen, laid out for the bigger panel: the page
//!   number as 230 px tall seven-segment digits, slot and a small battery, the sync status and
//!   what to do next in plain words, and each button's job drawn next to it ([`Labels`]).
//! - [`render_sleep`]: what stays on the glass while the bookmark is off.
//!
//! Text uses the 10 x 20 font of the small screen, drawn 2x or 3x ([`Scaled`]): the X4 is about
//! 220 dpi, where 20 px is only 2.3 mm.

use embedded_graphics::mono_font::MonoTextStyle;
use embedded_graphics::mono_font::ascii::FONT_10X20;
use embedded_graphics::pixelcolor::BinaryColor;
use embedded_graphics::prelude::*;
use embedded_graphics::primitives::{Circle, Line, PrimitiveStyle, Rectangle};
use embedded_graphics::text::{Baseline, Text};

use crate::heapless_str::Str;
use syncmark_core::SyncStatus;

use crate::{Bitmap, DigitSize, Ebook, Pairing, View, battery_percent, digit_rects, ebook, pairing_texts, status_text, sync_in_progress};

/// The panel as the controller sees it (landscape).
pub const NATIVE_WIDTH: u32 = 800;
pub const NATIVE_HEIGHT: u32 = 480;
pub const BUFFER_LEN: usize = (NATIVE_WIDTH * NATIVE_HEIGHT / 8) as usize;
/// The panel as the reader sees it (portrait).
pub const WIDTH: u32 = NATIVE_HEIGHT;
pub const HEIGHT: u32 = NATIVE_WIDTH;

/// The native 800 x 480 image (48 000 bytes).
pub type Framebuffer = Bitmap<NATIVE_WIDTH, NATIVE_HEIGHT, BUFFER_LEN>;

/// Portrait pixel to native pixel (90 degrees clockwise).
pub const fn to_native(x: u32, y: u32) -> (u32, u32) {
    (y, NATIVE_HEIGHT - 1 - x)
}

/// True if the portrait pixel is black.
pub fn is_black(fb: &Framebuffer, x: u32, y: u32) -> bool {
    if x >= WIDTH || y >= HEIGHT {
        return false;
    }
    let (nx, ny) = to_native(x, y);
    fb.is_black(nx, ny)
}

/// Black portrait pixels inside `area`.
pub fn black_in(fb: &Framebuffer, area: Rectangle) -> u32 {
    area.points().filter(|p| p.x >= 0 && p.y >= 0 && is_black(fb, p.x as u32, p.y as u32)).count() as u32
}

/// A 480 x 800 portrait surface drawing into the native framebuffer.
pub struct Portrait<'a>(pub &'a mut Framebuffer);

impl OriginDimensions for Portrait<'_> {
    fn size(&self) -> Size {
        Size::new(WIDTH, HEIGHT)
    }
}

impl DrawTarget for Portrait<'_> {
    type Color = BinaryColor;
    type Error = core::convert::Infallible;

    fn draw_iter<I: IntoIterator<Item = Pixel<BinaryColor>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
        for Pixel(p, color) in pixels {
            if p.x < 0 || p.y < 0 || p.x >= WIDTH as i32 || p.y >= HEIGHT as i32 {
                continue;
            }
            let (nx, ny) = to_native(p.x as u32, p.y as u32);
            self.0.set(nx, ny, color == BinaryColor::On);
        }
        Ok(())
    }
}

/// Draws into `target` with every pixel scaled to a `factor` x `factor` block, offset by
/// `origin`: the 10 x 20 font at 20 x 40 or 30 x 60.
pub struct Scaled<'a, T> {
    pub target: &'a mut T,
    pub origin: Point,
    pub factor: u32,
}

impl<T: DrawTarget<Color = BinaryColor>> OriginDimensions for Scaled<'_, T> {
    fn size(&self) -> Size {
        self.target.bounding_box().size / self.factor
    }
}

impl<T: DrawTarget<Color = BinaryColor>> DrawTarget for Scaled<'_, T> {
    type Color = BinaryColor;
    type Error = T::Error;

    fn draw_iter<I: IntoIterator<Item = Pixel<BinaryColor>>>(&mut self, pixels: I) -> Result<(), Self::Error> {
        let f = self.factor as i32;
        for Pixel(p, color) in pixels {
            let at = self.origin + Point::new(p.x * f, p.y * f);
            self.target.fill_solid(&Rectangle::new(at, Size::new(self.factor, self.factor)), color)?;
        }
        Ok(())
    }
}

/// Board-specific words on the screen: what each physical button does, drawn next to it.
#[derive(Clone, Copy, Debug)]
pub struct Labels {
    /// "No phone paired": how to start pairing (each at most 22 characters).
    pub pair_hint: [&'static str; 2],
    /// The front buttons, left to right (each at most 5 characters); "" for an unused button.
    pub front: [&'static str; 4],
    /// A second, small line under a front label (each at most 10 characters), e.g. the hold
    /// action.
    pub front_hold: [&'static str; 4],
    /// The side buttons on the right edge, top to bottom (each at most 4 characters).
    pub side: [&'static str; 2],
    /// The front button that jumps to the ebook's page ([`syncmark_core::Input::Jump`]), with
    /// its label and second line; shown only while the ebook is ahead.
    pub jump: Option<(usize, &'static str, &'static str)>,
}

/// The Xteink X4 (firmware-esp's mapping, see its README). Front, left to right: Back (unused),
/// Confirm (sync; hold: next book), Left (previous page), Right (next page). Side: Side Up
/// (previous), Side Down (next). The pairing chord is one "next" and one "back" button on
/// different resistor ladders: Right + Side Up. Back, held 1 s, jumps to the ebook's page; it
/// is labelled only while the ebook is ahead.
pub const X4_LABELS: Labels = Labels {
    pair_hint: ["Hold NEXT and the", "upper side key 5 s"],
    front: ["", "SYNC", "PREV", "NEXT"],
    front_hold: ["", "hold: book", "", ""],
    side: ["PREV", "NEXT"],
    jump: Some((0, "JUMP", "hold 1 s")),
};

/// Where things are, in portrait coordinates (480 x 800).
pub mod layout {
    use embedded_graphics::prelude::*;
    use embedded_graphics::primitives::Rectangle;

    pub const MARGIN: i32 = 16;
    /// Slot and battery (small), then the book.
    pub const TOP_BAR: Rectangle = Rectangle::new(Point::new(0, 0), Size::new(480, 96));
    pub const TOP_TEXT_Y: i32 = 12;
    /// The book, 2x.
    pub const TITLE_Y: i32 = 44;
    pub const RULE_TOP: i32 = 96;
    /// A small battery icon at the top right, its percent left of it.
    pub const BATTERY: Rectangle = Rectangle::new(Point::new(424, 13), Size::new(34, 18));
    /// "PAGE" above the digits.
    pub const PAGE_LABEL_Y: i32 = 120;
    /// The page number: up to four 84 x 230 digits, clear of the side-button labels.
    pub const DIGITS: Rectangle = Rectangle::new(Point::new(0, 170), Size::new(480, 230));
    pub const DIGIT_W: u32 = 84;
    pub const DIGIT_H: u32 = 230;
    pub const DIGIT_GAP: u32 = 12;
    pub const SEGMENT: u32 = 21;
    /// Pairing screen: instructions, then six 60 x 130 passkey digits.
    pub const PAIR_TEXT: Rectangle = Rectangle::new(Point::new(0, 140), Size::new(480, 140));
    pub const PASSKEY: Rectangle = Rectangle::new(Point::new(0, 290), Size::new(480, 130));
    pub const PASSKEY_DIGIT_W: u32 = 60;
    pub const PASSKEY_DIGIT_H: u32 = 130;
    pub const PASSKEY_GAP: u32 = 16;
    pub const PASSKEY_SEGMENT: u32 = 14;
    /// Status (3x), what to do next (two 2x lines), events waiting (2x).
    pub const RULE_BOTTOM: i32 = 440;
    /// The status stays left of the side-button labels.
    pub const STATUS: Rectangle = Rectangle::new(Point::new(0, 460), Size::new(420, 60));
    pub const NEXT_STEP: Rectangle = Rectangle::new(Point::new(0, 540), Size::new(480, 84));
    pub const PENDING: Rectangle = Rectangle::new(Point::new(0, 644), Size::new(480, 40));
    /// While the ebook is ahead, a framed box takes the place of the next step: "EBOOK AHEAD BY
    /// n" (2x), then "GO TO PAGE" (2x) and the ebook's page as 60 px digits. The events waiting
    /// move below it.
    pub const EBOOK_BOX: Rectangle = Rectangle::new(Point::new(16, 532), Size::new(448, 128));
    pub const EBOOK_DIGIT_W: u32 = 34;
    pub const EBOOK_DIGIT_H: u32 = 60;
    pub const EBOOK_DIGIT_GAP: u32 = 8;
    pub const EBOOK_SEGMENT: u32 = 9;
    pub const PENDING_AHEAD_Y: i32 = 670;
    /// Labels for the front buttons, each centred above its button.
    pub const RULE_HINTS: i32 = 716;

    /// The sleep screen ([`super::render_sleep`]): moon, "ASLEEP" (4x), the page (3x), then
    /// how to wake it and what is left to sync (2x) below a rule at 560.
    pub mod sleep {
        pub const MOON_Y: i32 = 230;
        pub const ASLEEP_Y: i32 = 340;
        pub const PAGE_Y: i32 = 450;
        pub const WAKE_Y: i32 = 590;
    }
    pub const HINTS: Rectangle = Rectangle::new(Point::new(0, 720), Size::new(480, 80));
    /// Centres of the four front buttons, left to right (CrossPoint's button-hint positions,
    /// x 25 / 130 / 245 / 350, 106 wide). **Unverified on a device.**
    pub const FRONT_X: [i32; 4] = [78, 183, 298, 403];
    pub const FRONT_W: u32 = 100;
    /// Centres of the side buttons, top to bottom, on the right edge. Started from CrossPoint's
    /// side hints (y 384 / 462), moved up 12 px to match the keys on a device (24 was too far).
    pub const SIDE_Y: [i32; 2] = [372, 450];
    pub const SIDE_TAB: Size = Size::new(6, 70);
}

const PAGE_DIGIT: DigitSize = DigitSize { width: layout::DIGIT_W, height: layout::DIGIT_H, stroke: layout::SEGMENT };
const EBOOK_DIGIT: DigitSize = DigitSize { width: layout::EBOOK_DIGIT_W, height: layout::EBOOK_DIGIT_H, stroke: layout::EBOOK_SEGMENT };
const PASSKEY_DIGIT: DigitSize =
    DigitSize { width: layout::PASSKEY_DIGIT_W, height: layout::PASSKEY_DIGIT_H, stroke: layout::PASSKEY_SEGMENT };

#[derive(Clone, Copy)]
enum Align {
    Left,
    Center,
    Right,
}

/// `s` in the 10 x 20 font scaled by `factor`, top edge at `y`; `x` is the left edge, the
/// centre or the right edge per `align`.
fn text<D: DrawTarget<Color = BinaryColor>>(d: &mut D, s: &str, x: i32, y: i32, factor: u32, align: Align) {
    let width = (s.len() as u32 * 10 * factor) as i32;
    let left = match align {
        Align::Left => x,
        Align::Center => x - width / 2,
        Align::Right => x - width,
    };
    let mut scaled = Scaled { target: d, origin: Point::new(left, y), factor };
    Text::with_baseline(s, Point::zero(), MonoTextStyle::new(&FONT_10X20, BinaryColor::On), Baseline::Top).draw(&mut scaled).ok();
}

fn rule<D: DrawTarget<Color = BinaryColor>>(d: &mut D, y: i32) {
    Rectangle::new(Point::new(0, y), Size::new(WIDTH, 4)).into_styled(PrimitiveStyle::with_fill(BinaryColor::On)).draw(d).ok();
}

/// What the reader should do next, two lines of at most 22 characters (2x text).
pub fn next_step(view: &View) -> [&'static str; 2] {
    // Every sync step shows the same words, so the steps cost no refresh (see `status_text`).
    match view.screen.sync {
        _ if sync_in_progress(view) => ["Open the SyncMark", "app on your phone"],
        SyncStatus::Failed => ["Press SYNC to", "try again"],
        SyncStatus::Synced => ["Timing from here.", "Done? NEXT, then SYNC"],
        _ if view.screen.pending > 0 => ["On your page?", "Press SYNC to save"],
        _ => ["Start reading:", "press SYNC"],
    }
}

/// Draw `view` on a white `fb`, in portrait.
pub fn render(view: &View, fb: &mut Framebuffer, labels: &Labels) {
    fb.clear_white();
    let mut d = Portrait(fb);
    let mut line = Str::<24>::new();
    let mid = WIDTH as i32 / 2;

    if let Some(pairing) = view.pairing {
        render_pairing(&mut d, view, pairing, labels);
        return;
    }

    // Top bar: slot and battery small, then the book's title (or the slot, if no title).
    line.push_fmt(format_args!("BOOK {} OF {}", view.screen.slot + 1, syncmark_core::SLOTS));
    text(&mut d, line.as_str(), layout::MARGIN, layout::TOP_TEXT_Y, 1, Align::Left);
    draw_battery(&mut d, view.battery_mv);
    if view.title.is_empty() {
        line.clear();
        line.push_fmt(format_args!("BOOK {}", view.screen.slot + 1));
        text(&mut d, line.as_str(), layout::MARGIN, layout::TITLE_Y, 2, Align::Left);
    } else {
        draw_title(&mut d, view.title.as_str());
    }
    rule(&mut d, layout::RULE_TOP);

    // The page number.
    text(&mut d, "PAGE", mid, layout::PAGE_LABEL_Y, 2, Align::Center);
    draw_number(&mut d, view.screen.page);

    // Status, what to do next, events waiting.
    rule(&mut d, layout::RULE_BOTTOM);
    text(&mut d, status_text(view), layout::MARGIN, layout::STATUS.top_left.y, 3, Align::Left);
    let state = ebook(view);
    let pending_y = match state {
        // Where to turn the paper book is the next step.
        Ebook::Ahead { page, by } => {
            draw_ebook_ahead(&mut d, page, by);
            layout::PENDING_AHEAD_Y
        }
        _ => {
            let [step1, step2] = next_step(view);
            text(&mut d, step1, layout::MARGIN, layout::NEXT_STEP.top_left.y, 2, Align::Left);
            text(&mut d, step2, layout::MARGIN, layout::NEXT_STEP.top_left.y + 44, 2, Align::Left);
            layout::PENDING.top_left.y
        }
    };
    if view.screen.pending > 0 {
        line.clear();
        let marker = if view.screen.dropped > 0 { "!" } else { "" };
        line.push_fmt(format_args!("{}{} TO SYNC", marker, view.screen.pending));
        text(&mut d, line.as_str(), layout::MARGIN, pending_y, 2, Align::Left);
    } else if state == Ebook::InSync {
        draw_check(&mut d, Point::new(layout::MARGIN, pending_y + 4));
        text(&mut d, "IN SYNC WITH EBOOK", layout::MARGIN + 44, pending_y, 2, Align::Left);
    }
    draw_hints(&mut d, labels, matches!(state, Ebook::Ahead { .. }));
}

/// The ebook is ahead: a framed box with how far, and the page to turn the paper book to.
fn draw_ebook_ahead(d: &mut Portrait<'_>, page: u16, by: u16) {
    let r = layout::EBOOK_BOX;
    let (x, y) = (r.top_left.x, r.top_left.y);
    r.into_styled(PrimitiveStyle::with_stroke(BinaryColor::On, 3)).draw(d).ok();
    let mut line = Str::<24>::new();
    // At most 20 characters (400 px) inside the frame.
    match by {
        1 => line.push_fmt(format_args!("EBOOK 1 PAGE AHEAD")),
        2..100 => line.push_fmt(format_args!("EBOOK {} PAGES AHEAD", by)),
        _ => line.push_fmt(format_args!("EBOOK AHEAD BY {}", by)),
    }
    text(d, line.as_str(), x + 16, y + 14, 2, Align::Left);
    // "GO TO PAGE" centred on the digits beside it.
    let digits_y = y + 60;
    text(d, "GO TO PAGE", x + 16, digits_y + (layout::EBOOK_DIGIT_H as i32 - 40) / 2, 2, Align::Left);
    let mut digits = [0u8; 4];
    let count = number_digits(page, &mut digits);
    let mut dx = x + 16 + 200 + 20;
    for &digit in &digits[..count] {
        for seg in digit_rects(Point::new(dx, digits_y), digit, EBOOK_DIGIT) {
            seg.into_styled(PrimitiveStyle::with_fill(BinaryColor::On)).draw(d).ok();
        }
        dx += (layout::EBOOK_DIGIT_W + layout::EBOOK_DIGIT_GAP) as i32;
    }
}

/// A check mark in a 32 x 32 box at `at`.
fn draw_check(d: &mut Portrait<'_>, at: Point) {
    let stroke = PrimitiveStyle::with_stroke(BinaryColor::On, 6);
    Line::new(at + Point::new(3, 17), at + Point::new(12, 27)).into_styled(stroke).draw(d).ok();
    Line::new(at + Point::new(12, 27), at + Point::new(30, 4)).into_styled(stroke).draw(d).ok();
}

/// The decimal digits of `n` (at most four: `MAX_PAGE`), most significant first; their count.
fn number_digits(n: u16, out: &mut [u8; 4]) -> usize {
    let mut count = 0;
    let mut rest = n.min(syncmark_core::MAX_PAGE);
    loop {
        out[count] = (rest % 10) as u8;
        count += 1;
        rest /= 10;
        if rest == 0 || count == out.len() {
            break;
        }
    }
    out[..count].reverse();
    count
}

/// The screen left on the glass when the bookmark switches off: the book, a moon, the page
/// it was left on, page turns still to sync, and how to wake it. No button labels: none work.
pub fn render_sleep(view: &View, fb: &mut Framebuffer) {
    fb.clear_white();
    let mut d = Portrait(fb);
    let mut line = Str::<24>::new();
    let mid = WIDTH as i32 / 2;

    if view.title.is_empty() {
        line.push_fmt(format_args!("BOOK {}", view.screen.slot + 1));
        text(&mut d, line.as_str(), layout::MARGIN, layout::TITLE_Y, 2, Align::Left);
    } else {
        draw_title(&mut d, view.title.as_str());
    }
    rule(&mut d, layout::RULE_TOP);

    // A crescent: a black disc with a white one taken out of its upper right.
    let (cx, cy) = (mid, layout::sleep::MOON_Y);
    Circle::with_center(Point::new(cx, cy), 160).into_styled(PrimitiveStyle::with_fill(BinaryColor::On)).draw(&mut d).ok();
    Circle::with_center(Point::new(cx + 48, cy - 30), 150).into_styled(PrimitiveStyle::with_fill(BinaryColor::Off)).draw(&mut d).ok();

    text(&mut d, "ASLEEP", mid, layout::sleep::ASLEEP_Y, 4, Align::Center);
    line.clear();
    line.push_fmt(format_args!("ON PAGE {}", view.screen.page));
    text(&mut d, line.as_str(), mid, layout::sleep::PAGE_Y, 3, Align::Center);

    rule(&mut d, layout::RULE_BOTTOM + 120);
    let y = layout::sleep::WAKE_Y;
    text(&mut d, "Press the power", mid, y, 2, Align::Center);
    text(&mut d, "button to wake", mid, y + 44, 2, Align::Center);
    if view.screen.pending > 0 {
        line.clear();
        line.push_fmt(format_args!("{} TO SYNC", view.screen.pending));
        text(&mut d, line.as_str(), mid, y + 120, 2, Align::Center);
    }
}

fn render_pairing(d: &mut Portrait<'_>, view: &View, pairing: Pairing, labels: &Labels) {
    let mid = WIDTH as i32 / 2;
    text(d, "PAIR PHONE", layout::MARGIN, layout::TITLE_Y, 2, Align::Left);
    draw_battery(d, view.battery_mv);
    rule(d, layout::RULE_TOP);

    let (line1, line2, status) = pairing_texts(pairing);
    let top = layout::PAIR_TEXT.top_left.y;
    text(d, line1, mid, top, 2, Align::Center);
    match pairing {
        // The small screen's "Hold + and -" does not name the X4's buttons.
        Pairing::NotPaired => {
            text(d, labels.pair_hint[0], mid, top + 48, 2, Align::Center);
            text(d, labels.pair_hint[1], mid, top + 96, 2, Align::Center);
        }
        _ => text(d, line2, mid, top + 48, 2, Align::Center),
    }
    if let Pairing::Passkey(key) = pairing {
        draw_passkey(d, key);
    }

    rule(d, layout::RULE_BOTTOM);
    text(d, status, layout::MARGIN, layout::STATUS.top_left.y, 3, Align::Left);
    // The gesture names buttons by what they do: show which is which.
    if pairing == Pairing::NotPaired {
        draw_hints(d, labels, false);
    }
}

/// Characters of 2x text across the screen inside the margins.
const TITLE_CHARS: usize = ((WIDTH - 2 * layout::MARGIN as u32) / 20) as usize;

/// The title at 2x, cut with "..." at a word boundary when it does not fit on one line.
fn draw_title(d: &mut Portrait<'_>, title: &str) {
    let shown = if title.len() <= TITLE_CHARS {
        title
    } else {
        let room = &title[..TITLE_CHARS - 3];
        let cut = room.rfind(' ').filter(|&i| i >= room.len() / 2).unwrap_or(room.len());
        &room[..cut]
    };
    text(d, shown, layout::MARGIN, layout::TITLE_Y, 2, Align::Left);
    if shown.len() < title.len() {
        text(d, "...", layout::MARGIN + shown.len() as i32 * 20, layout::TITLE_Y, 2, Align::Left);
    }
}

/// Each button's job next to it: front labels above the front buttons, side labels at the
/// right edge beside the side buttons, each marked with a short tab.
fn draw_hints(d: &mut Portrait<'_>, labels: &Labels, ebook_ahead: bool) {
    let ink = PrimitiveStyle::with_fill(BinaryColor::On);
    rule(d, layout::RULE_HINTS);
    let y = layout::HINTS.top_left.y;
    let (mut front, mut front_hold) = (labels.front, labels.front_hold);
    if ebook_ahead && let Some((i, label, hold)) = labels.jump {
        (front[i], front_hold[i]) = (label, hold);
    }
    for ((&x, label), hold) in layout::FRONT_X.iter().zip(front).zip(front_hold) {
        if label.is_empty() {
            continue;
        }
        text(d, label, x, y + 8, 2, Align::Center);
        text(d, hold, x, y + 50, 1, Align::Center);
        // A tab pointing down at the button.
        Rectangle::new(Point::new(x - layout::FRONT_W as i32 / 2, HEIGHT as i32 - 6), Size::new(layout::FRONT_W, 6))
            .into_styled(ink)
            .draw(d)
            .ok();
    }
    let right = WIDTH as i32;
    for (&y, label) in layout::SIDE_Y.iter().zip(labels.side) {
        if label.is_empty() {
            continue;
        }
        let tab = layout::SIDE_TAB;
        Rectangle::new(Point::new(right - tab.width as i32, y - tab.height as i32 / 2), tab).into_styled(ink).draw(d).ok();
        text(d, label, right - tab.width as i32 - 4, y - 10, 1, Align::Right);
    }
}

/// Battery: a small outlined icon filled with the charge, the percent (1x) left of it.
fn draw_battery(d: &mut Portrait<'_>, mv: u16) {
    let ink = BinaryColor::On;
    let body = layout::BATTERY;
    body.into_styled(PrimitiveStyle::with_stroke(ink, 2)).draw(d).ok();
    Rectangle::new(Point::new(body.top_left.x + body.size.width as i32, body.top_left.y + 5), Size::new(3, 8))
        .into_styled(PrimitiveStyle::with_fill(ink))
        .draw(d)
        .ok();
    if mv == 0 {
        return;
    }
    let percent = battery_percent(mv);
    let inner_w = body.size.width - 8;
    let level = (u32::from(percent) * inner_w).div_ceil(100);
    Rectangle::new(body.top_left + Point::new(4, 4), Size::new(level, body.size.height - 8))
        .into_styled(PrimitiveStyle::with_fill(ink))
        .draw(d)
        .ok();
    let mut line = Str::<8>::new();
    line.push_fmt(format_args!("{}%", percent));
    text(d, line.as_str(), body.top_left.x - 8, layout::TOP_TEXT_Y, 1, Align::Right);
}

fn draw_digits(d: &mut Portrait<'_>, digits: &[u8], y: i32, size: DigitSize, gap: u32) {
    let count = digits.len() as u32;
    let total = count * size.width + count.saturating_sub(1) * gap;
    let mut x = (WIDTH.saturating_sub(total) / 2) as i32;
    for &digit in digits {
        for r in digit_rects(Point::new(x, y), digit, size) {
            r.into_styled(PrimitiveStyle::with_fill(BinaryColor::On)).draw(d).ok();
        }
        x += (size.width + gap) as i32;
    }
}

/// The page number, most significant digit first, centred (at most four digits: `MAX_PAGE`).
fn draw_number(d: &mut Portrait<'_>, n: u16) {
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
    digits[..count].reverse();
    draw_digits(d, &digits[..count], layout::DIGITS.top_left.y, PAGE_DIGIT, layout::DIGIT_GAP);
}

/// The six digits of a passkey, leading zeros kept.
fn draw_passkey(d: &mut Portrait<'_>, key: u32) {
    let mut digits = [0u8; 6];
    let mut divisor = 100_000;
    for digit in &mut digits {
        *digit = ((key / divisor) % 10) as u8;
        divisor /= 10;
    }
    draw_digits(d, &digits, layout::PASSKEY.top_left.y, PASSKEY_DIGIT, layout::PASSKEY_GAP);
}

#[cfg(test)]
mod tests {
    extern crate std;
    use std::boxed::Box;
    use std::string::String;
    use std::vec::Vec;

    use syncmark_core::protocol::Title;
    use syncmark_core::{MAX_PAGE, Screen, SyncStatus};

    use super::*;
    use crate::Link;

    const LABELS: Labels = Labels {
        pair_hint: ["Hold NEXT and the", "upper side key 5 s"],
        front: ["", "SYNC", "PREV", "NEXT"],
        front_hold: ["", "hold: book", "", ""],
        side: ["PREV", "NEXT"],
        jump: Some((0, "JUMP", "hold 1 s")),
    };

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

    fn rendered(v: &View) -> Box<Framebuffer> {
        let mut fb = Box::new(Framebuffer::white());
        render(v, &mut fb, &LABELS);
        fb
    }

    /// ASCII art of the portrait screen, one character per 8 x 8 block.
    fn ascii(fb: &Framebuffer) -> String {
        let mut s = String::new();
        for by in 0..HEIGHT / 8 {
            for bx in 0..WIDTH / 8 {
                let dark = black_in(fb, Rectangle::new(Point::new(bx as i32 * 8, by as i32 * 8), Size::new(8, 8)));
                s.push(if dark >= 32 {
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
    fn framebuffer_is_800_by_480_bytes() {
        assert_eq!(core::mem::size_of::<Framebuffer>(), 48_000);
        assert_eq!(BUFFER_LEN, 100 * 480);
    }

    #[test]
    fn portrait_maps_90_degrees_clockwise_onto_the_native_layout() {
        let mut fb = Box::new(Framebuffer::white());
        // Portrait top-left is native column 0, bottom row (row 479): byte 479 * 100, MSB.
        Pixel(Point::new(0, 0), BinaryColor::On).draw(&mut Portrait(&mut fb)).unwrap();
        assert_eq!(fb.0[479 * 100], 0x7f);
        // Portrait bottom-right is native (799, 0): byte 99, LSB.
        Pixel(Point::new(479, 799), BinaryColor::On).draw(&mut Portrait(&mut fb)).unwrap();
        assert_eq!(fb.0[99], 0xfe);
        // Portrait (10, 0) -> native (0, 469).
        Pixel(Point::new(10, 0), BinaryColor::On).draw(&mut Portrait(&mut fb)).unwrap();
        assert_eq!(fb.0[469 * 100], 0x7f);
        assert!(is_black(&fb, 10, 0) && is_black(&fb, 0, 0) && is_black(&fb, 479, 799));
        assert_eq!(fb.0.iter().filter(|&&b| b != 0xff).count(), 3);
        // Out of range is ignored.
        Pixel(Point::new(480, 0), BinaryColor::On).draw(&mut Portrait(&mut fb)).unwrap();
        Pixel(Point::new(-1, 800), BinaryColor::On).draw(&mut Portrait(&mut fb)).unwrap();
        assert_eq!(fb.0.iter().filter(|&&b| b != 0xff).count(), 3);
    }

    #[test]
    fn scaled_text_is_bigger() {
        let mut small = Box::new(Framebuffer::white());
        let mut big = Box::new(Framebuffer::white());
        text(&mut Portrait(&mut small), "8", 0, 0, 1, Align::Left);
        text(&mut Portrait(&mut big), "8", 0, 0, 3, Align::Left);
        let s = black_in(&small, Rectangle::new(Point::zero(), Size::new(10, 20)));
        let b = black_in(&big, Rectangle::new(Point::zero(), Size::new(30, 60)));
        assert!(s > 0);
        assert_eq!(b, 9 * s);
    }

    #[test]
    fn four_digit_page_fills_the_digit_area_and_nothing_else_around_it() {
        let fb = rendered(&view(8888));
        let ink = black_in(&fb, layout::DIGITS);
        // An 8 lights all seven segments: well over a third of each 84 x 230 box.
        assert!(ink > 4 * 7_000, "{ink}\n{}", ascii(&fb));
        // Between "PAGE" and the digits, and between the digits and the status rule (the side
        // labels' tabs at the right edge excluded).
        let above = black_in(&fb, Rectangle::new(Point::new(0, 162), Size::new(WIDTH, 6)));
        let below = black_in(&fb, Rectangle::new(Point::new(0, 402), Size::new(WIDTH - 60, 36)));
        assert_eq!(above + below, 0, "{}", ascii(&fb));
        assert!(!is_black(&fb, 8, 300) && !is_black(&fb, 472, 300), "margins stay white");
        const { assert!(4 * layout::DIGIT_W + 3 * layout::DIGIT_GAP <= WIDTH - 2 * layout::MARGIN as u32) };
        const { assert!(MAX_PAGE < 10_000, "four digits") };
    }

    #[test]
    fn page_digits_read_back_in_order() {
        // 1207: check each digit's segments by their centres.
        let fb = rendered(&view(1207));
        let total = 4 * layout::DIGIT_W + 3 * layout::DIGIT_GAP;
        let x0 = ((WIDTH - total) / 2) as i32;
        let read: Vec<Option<u8>> = (0..4)
            .map(|i| {
                let at = Point::new(x0 + i * (layout::DIGIT_W + layout::DIGIT_GAP) as i32, layout::DIGITS.top_left.y);
                let all: Vec<Rectangle> = digit_rects(at, 8, PAGE_DIGIT).collect();
                (0..10u8).find(|&d| {
                    let lit: Vec<Rectangle> = digit_rects(at, d, PAGE_DIGIT).collect();
                    all.iter().all(|seg| {
                        let (cx, cy) = center(*seg);
                        is_black(&fb, cx, cy) == lit.contains(seg)
                    })
                })
            })
            .collect();
        assert_eq!(read, [Some(1), Some(2), Some(0), Some(7)], "{}", ascii(&fb));
    }

    #[test]
    fn each_page_renders_differently() {
        let images: Vec<Box<Framebuffer>> = [0, 1, 9, 10, 99, 100, 9999].iter().map(|&p| rendered(&view(p))).collect();
        for i in 0..images.len() {
            for j in i + 1..images.len() {
                assert!(images[i] != images[j], "{i} and {j} render the same");
            }
        }
    }

    #[test]
    fn slot_status_next_step_pending_and_hints_are_drawn_where_expected() {
        let base = rendered(&view(5));
        assert_eq!(black_in(&base, layout::STATUS), 0, "idle: no status");
        assert!(black_in(&base, layout::NEXT_STEP) > 0, "idle: how to start");
        assert_eq!(black_in(&base, layout::PENDING), 0, "nothing pending");
        assert!(black_in(&base, layout::HINTS) > 0, "button labels");

        let mut v = view(5);
        v.screen.slot = 3;
        assert!(black_in(&rendered(&v), layout::TOP_BAR) != black_in(&base, layout::TOP_BAR));

        let mut v = view(5);
        v.screen.sync = SyncStatus::Failed;
        assert!(black_in(&rendered(&v), layout::STATUS) > 0);
        v.screen.sync = SyncStatus::Idle;
        v.screen.pending = 42;
        let fb = rendered(&v);
        assert_eq!(black_in(&fb, layout::STATUS), 0);
        assert!(black_in(&fb, layout::PENDING) > 0);
        v.screen.dropped = 1;
        assert!(black_in(&rendered(&v), layout::PENDING) > black_in(&fb, layout::PENDING), "! marker");
        v.link = Link::Searching;
        assert!(black_in(&rendered(&v), layout::STATUS) > 0);
    }

    #[test]
    fn title_replaces_the_slot_name_and_long_ones_are_cut() {
        let title_line = Rectangle::new(Point::new(0, layout::TITLE_Y), Size::new(WIDTH, 40));
        let slot_only = rendered(&view(5));
        let mut v = view(5);
        v.title = Title::new(0, "The Will of the Many");
        let with_title = rendered(&v);
        assert!(black_in(&with_title, title_line) > black_in(&slot_only, title_line));
        // Nothing drawn past the right margin, however long.
        v.title = Title::new(0, "The Absolutely Unreasonably Long Title of a Book");
        let long = rendered(&v);
        let past = Rectangle::new(Point::new(WIDTH as i32 - layout::MARGIN, layout::TITLE_Y), Size::new(layout::MARGIN as u32, 40));
        assert_eq!(black_in(&long, past), 0);
    }

    #[test]
    fn sleep_screen_shows_the_page_and_what_is_left_to_sync() {
        let sleeping = |v: &View| {
            let mut fb = Box::new(Framebuffer::white());
            render_sleep(v, &mut fb);
            fb
        };
        let band = |y: i32, h: u32| Rectangle::new(Point::new(0, y), Size::new(WIDTH, h));
        let mut v = view(57);
        let fb = sleeping(&v);
        assert!(black_in(&fb, band(layout::sleep::MOON_Y - 80, 160)) > 2000, "the moon");
        assert!(black_in(&fb, band(layout::sleep::ASLEEP_Y, 80)) > 0);
        assert!(black_in(&fb, band(layout::sleep::PAGE_Y, 60)) > 0);
        let pending = band(layout::sleep::WAKE_Y + 120, 40);
        assert_eq!(black_in(&fb, pending), 0, "nothing to sync");
        // No button labels: the bookmark is off.
        assert_eq!(black_in(&fb, band(layout::RULE_HINTS, HEIGHT - layout::RULE_HINTS as u32)), 0);
        v.screen.pending = 3;
        assert!(black_in(&sleeping(&v), pending) > 0);
    }

    #[test]
    fn next_step_follows_the_reading_flow() {
        let mut v = view(5);
        assert_eq!(next_step(&v), ["Start reading:", "press SYNC"]);
        v.screen.sync = SyncStatus::Synced;
        assert_eq!(next_step(&v)[1], "Done? NEXT, then SYNC");
        v.screen.sync = SyncStatus::Idle;
        v.screen.pending = 3;
        assert_eq!(next_step(&v), ["On your page?", "Press SYNC to save"]);
    }

    #[test]
    fn each_label_sits_by_its_button() {
        let fb = rendered(&view(5));
        let hint_y = layout::HINTS.top_left.y;
        for (i, &x) in layout::FRONT_X.iter().enumerate() {
            let column = Rectangle::new(Point::new(x - 40, hint_y), Size::new(80, 70));
            assert_eq!(black_in(&fb, column) > 0, !LABELS.front[i].is_empty(), "front button {i}");
        }
        for &y in &layout::SIDE_Y {
            let beside = Rectangle::new(Point::new(WIDTH as i32 - 50, y - 12), Size::new(50, 24));
            assert!(black_in(&fb, beside) > 0, "side button at {y}");
        }
        // Four digits stay clear of the side labels.
        let fb = rendered(&view(MAX_PAGE));
        let side_strip = Rectangle::new(Point::new(WIDTH as i32 - 52, layout::DIGITS.top_left.y), Size::new(52, layout::DIGIT_H));
        let labels_only = rendered(&view(1));
        assert_eq!(black_in(&fb, side_strip), black_in(&labels_only, side_strip));
    }

    #[test]
    fn battery_icon_and_percent() {
        let inside = Rectangle::new(layout::BATTERY.top_left + Point::new(4, 4), layout::BATTERY.size - Size::new(8, 8));
        let percent_area = Rectangle::new(Point::new(340, layout::TOP_TEXT_Y), Size::new(76, 20));
        let mut v = view(1);
        let unknown = rendered(&v);
        v.battery_mv = 3700;
        let some = rendered(&v);
        v.battery_mv = 4200;
        let full = rendered(&v);
        assert_eq!(black_in(&unknown, inside), 0);
        assert_eq!(black_in(&unknown, percent_area), 0, "no percent when unknown");
        assert!(black_in(&some, percent_area) > 0);
        let (a, b) = (black_in(&some, inside), black_in(&full, inside));
        assert!(0 < a && a < b);
        assert_eq!(b, inside.size.width * inside.size.height);
    }

    #[test]
    fn low_battery_shows_when_idle() {
        let mut v = view(1);
        v.battery_mv = 3400;
        assert!(black_in(&rendered(&v), layout::STATUS) > 0);
    }

    fn pairing(p: Pairing) -> Box<Framebuffer> {
        let mut v = view(123);
        v.pairing = Some(p);
        rendered(&v)
    }

    #[test]
    fn passkey_shows_six_digits_with_leading_zeros() {
        let fb = pairing(Pairing::Passkey(42_917));
        let total = 6 * layout::PASSKEY_DIGIT_W + 5 * layout::PASSKEY_GAP;
        let x0 = ((WIDTH - total) / 2) as i32;
        let read: Vec<Option<u8>> = (0..6)
            .map(|i| {
                let at = Point::new(x0 + i * (layout::PASSKEY_DIGIT_W + layout::PASSKEY_GAP) as i32, layout::PASSKEY.top_left.y);
                let all: Vec<Rectangle> = digit_rects(at, 8, PASSKEY_DIGIT).collect();
                (0..10u8).find(|&d| {
                    let lit: Vec<Rectangle> = digit_rects(at, d, PASSKEY_DIGIT).collect();
                    all.iter().all(|seg| {
                        let (cx, cy) = center(*seg);
                        is_black(&fb, cx, cy) == lit.contains(seg)
                    })
                })
            })
            .collect();
        assert_eq!(read, [Some(0), Some(4), Some(2), Some(9), Some(1), Some(7)], "{}", ascii(&fb));
        const { assert!(6 * layout::PASSKEY_DIGIT_W + 5 * layout::PASSKEY_GAP <= WIDTH - 2 * layout::MARGIN as u32) };
    }

    #[test]
    fn pairing_screens_replace_the_page_and_differ() {
        let page = rendered(&view(123));
        let waiting = pairing(Pairing::Waiting);
        assert!(waiting != page);
        assert_eq!(black_in(&waiting, layout::PASSKEY), 0, "no passkey yet");
        assert!(black_in(&waiting, layout::PAIR_TEXT) > 0);
        assert!(black_in(&waiting, layout::STATUS) > 0);
        let states = [Pairing::Waiting, Pairing::Passkey(1), Pairing::Paired, Pairing::Failed, Pairing::NotPaired];
        for (i, a) in states.iter().enumerate() {
            for b in &states[i + 1..] {
                assert!(pairing(*a) != pairing(*b), "{a:?} and {b:?} render the same");
            }
        }
    }

    #[test]
    fn not_paired_names_the_gesture_from_the_labels() {
        let fb = pairing(Pairing::NotPaired);
        let hint = Rectangle::new(Point::new(0, layout::PAIR_TEXT.top_left.y + 48), Size::new(WIDTH, 88));
        assert!(black_in(&fb, hint) > 0);
        let mut other = LABELS;
        other.pair_hint = ["x", "y"];
        let mut v = view(1);
        v.pairing = Some(Pairing::NotPaired);
        let mut fb2 = Box::new(Framebuffer::white());
        render(&v, &mut fb2, &other);
        assert!(black_in(&fb2, hint) < black_in(&fb, hint));
    }

    /// `cargo test -p syncmark-display screen426_preview -- --ignored --nocapture` prints the
    /// X4 screens as ASCII art.
    #[test]
    #[ignore = "prints previews"]
    fn screen426_preview() {
        let mut v = view(1207);
        v.battery_mv = 3850;
        v.screen.pending = 12;
        v.screen.sync = SyncStatus::Synced;
        v.screen.slot = 1;
        let mut fb = Box::new(Framebuffer::white());
        render(&v, &mut fb, &X4_LABELS);
        std::println!("{}", ascii(&fb));
        v.pairing = Some(Pairing::Passkey(42_917));
        render(&v, &mut fb, &X4_LABELS);
        std::println!("{}", ascii(&fb));
    }

    /// Feeds views to the display task's decision (render, compare with the glass,
    /// `RefreshPolicy::plan`) and returns the refreshes it would draw.
    fn refreshes(views: &[View]) -> Vec<syncmark_core::refresh::Refresh> {
        use syncmark_core::refresh::{PARTIALS_BEFORE_FULL_426, RefreshPolicy};
        let mut policy = RefreshPolicy::with_partials_before_full(PARTIALS_BEFORE_FULL_426);
        let mut shown = Box::new(Framebuffer::white());
        let mut out = Vec::new();
        for (t, v) in views.iter().enumerate() {
            let next = rendered(v);
            if let Some(kind) = policy.plan(*next == *shown, t as u32) {
                out.push(kind);
                shown = next;
            }
        }
        out
    }

    /// The views the app shows during a sync (firmware/src/app.rs): the search, the answer
    /// (with the ebook's page already stored), the link going down. Connecting and the start of
    /// the sync are not shown.
    fn sync_views(before: View, ebook_page: u16) -> Vec<View> {
        let mut v = before;
        let mut out = std::vec![v];
        v.link = Link::Searching;
        out.push(v);
        v.link = Link::Connected;
        v.screen.sync = SyncStatus::Syncing;
        v.ebook_page = ebook_page;
        // Shown only if a page is turned meanwhile; it must look like the search anyway.
        out.push(v);
        v.screen.sync = SyncStatus::Synced;
        v.screen.pending = 0;
        out.push(v);
        v.link = Link::Off;
        out.push(v);
        out
    }

    #[test]
    fn a_sync_draws_two_partials_whatever_it_finds() {
        use syncmark_core::refresh::Refresh::*;
        let mut idle = view(77);
        idle.screen.pending = 5;
        for ebook_page in [0, 77, 143] {
            // The first frame is the boot's full refresh; then "SYNCING" and the result.
            assert_eq!(refreshes(&sync_views(idle, ebook_page)), [Full, Partial, Partial], "ebook at {ebook_page}");
        }
        // Right after another sync, "SYNCED" is still on screen: still two.
        let mut synced = idle;
        (synced.screen.sync, synced.screen.pending, synced.ebook_page) = (SyncStatus::Synced, 0, 77);
        assert_eq!(refreshes(&sync_views(synced, 77)), [Full, Partial, Partial]);
    }

    #[test]
    fn page_turns_are_partials_and_the_same_view_is_not_redrawn() {
        use syncmark_core::refresh::Refresh::*;
        // Boot on page 1, fifteen turns, the same view again, a battery reading (the percent
        // appears), another reading with the same percent.
        let mut views: Vec<View> = (1..=16).map(view).collect();
        views.push(view(16));
        let mut battery = view(16);
        battery.battery_mv = 4100;
        views.push(battery);
        battery.battery_mv = 4105;
        assert_eq!(battery_percent(4100), battery_percent(4105));
        views.push(battery);
        let mut expected = std::vec![Full];
        expected.extend([Partial; 15]);
        // The sixteenth partial would be owed a full refresh: the battery percent pays it.
        expected.push(Full);
        assert_eq!(refreshes(&views), expected);
    }

    #[test]
    fn ebook_ahead_shows_the_page_to_turn_to_until_caught_up() {
        let mut v = view(80);
        v.ebook_page = 143;
        let ahead = rendered(&v);
        assert!(black_in(&ahead, layout::EBOOK_BOX) > 3000, "{}", ascii(&ahead));
        assert_eq!(crate::ebook(&v), Ebook::Ahead { page: 143, by: 63 });
        // The JUMP label over the Back key, only while ahead.
        let back = Rectangle::new(Point::new(layout::FRONT_X[0] - 40, layout::HINTS.top_left.y), Size::new(80, 70));
        assert!(black_in(&ahead, back) > 0);
        // The three digits of 143 in the box.
        let digits_x = layout::EBOOK_BOX.top_left.x + 16 + 200 + 20;
        let digits_y = layout::EBOOK_BOX.top_left.y + 60;
        let read: Vec<Option<u8>> = (0..3)
            .map(|i| {
                let at = Point::new(digits_x + i * (layout::EBOOK_DIGIT_W + layout::EBOOK_DIGIT_GAP) as i32, digits_y);
                let all: Vec<Rectangle> = digit_rects(at, 8, EBOOK_DIGIT).collect();
                (0..10u8).find(|&d| {
                    let lit: Vec<Rectangle> = digit_rects(at, d, EBOOK_DIGIT).collect();
                    all.iter().all(|seg| {
                        let (cx, cy) = center(*seg);
                        is_black(&ahead, cx, cy) == lit.contains(seg)
                    })
                })
            })
            .collect();
        assert_eq!(read, [Some(1), Some(4), Some(3)], "{}", ascii(&ahead));

        // Caught up (turned or jumped to 143): no box, no JUMP.
        v.screen.page = 143;
        v.screen.pending = 2;
        let caught_up = rendered(&v);
        let mut unknown = v;
        unknown.ebook_page = 0;
        assert!(caught_up == rendered(&unknown), "the same screen as without an ebook");
        assert_eq!(black_in(&caught_up, back), 0);
        assert_eq!(crate::ebook(&v), Ebook::Quiet, "pages turned since: the TO SYNC count speaks");

        // During a sync nothing is said about the ebook (it is about to be updated).
        v.screen.page = 80;
        v.link = Link::Searching;
        assert_eq!(crate::ebook(&v), Ebook::Quiet);
        assert_eq!(black_in(&rendered(&v), back), 0);
    }

    #[test]
    fn in_sync_is_said_when_nothing_waits_and_the_ebook_is_not_ahead() {
        let pending_row = layout::PENDING;
        let mut v = view(143);
        v.ebook_page = 143;
        assert_eq!(crate::ebook(&v), Ebook::InSync);
        let in_sync = rendered(&v);
        assert!(black_in(&in_sync, pending_row) > 0);
        assert_eq!(black_in(&rendered(&view(143)), pending_row), 0, "unknown ebook: nothing");
        // The ebook behind (a slot not read in the last sync): no claim either way.
        v.ebook_page = 142;
        assert_eq!(crate::ebook(&v), Ebook::Quiet);
        // One page ahead is ahead.
        v.ebook_page = 144;
        assert_eq!(crate::ebook(&v), Ebook::Ahead { page: 144, by: 1 });
    }

    #[test]
    fn label_lengths_fit() {
        for s in X4_LABELS.pair_hint {
            assert!(s.len() * 20 <= (WIDTH - 2 * layout::MARGIN as u32) as usize, "{s}");
        }
        for s in X4_LABELS.front {
            assert!(s.len() * 20 <= layout::FRONT_W as usize, "{s}");
        }
        for s in X4_LABELS.front_hold {
            assert!(s.len() * 10 <= layout::FRONT_W as usize + 8, "{s}");
        }
        for s in X4_LABELS.side {
            assert!(s.len() <= 4, "{s}");
        }
        let states = [SyncStatus::Idle, SyncStatus::Syncing, SyncStatus::Synced, SyncStatus::Failed];
        for link in [Link::Off, Link::Searching, Link::Connected] {
            for sync in states {
                for pending in [0, 1] {
                    let mut v = view(1);
                    (v.link, v.screen.sync, v.screen.pending) = (link, sync, pending);
                    for s in next_step(&v) {
                        assert!(s.len() * 20 <= (WIDTH - 2 * layout::MARGIN as u32) as usize, "{s}");
                    }
                }
            }
        }
    }

    /// `SCREEN426_BMP=dir cargo test -p syncmark-display screen426_bmp -- --ignored` writes the
    /// X4 screens as 1-bit BMP images (portrait) into `dir`.
    #[test]
    #[ignore = "writes preview images"]
    fn screen426_bmp() {
        let dir = std::env::var("SCREEN426_BMP").expect("SCREEN426_BMP=<dir>");
        let mut shots: Vec<(&str, View)> = Vec::new();
        let mut v = view(57);
        v.battery_mv = 3850;
        v.screen.slot = 1;
        v.title = Title::new(1, "The Will of the Many");
        shots.push(("idle", v));
        v.screen.sync = SyncStatus::Synced;
        shots.push(("synced", v));
        v.screen.sync = SyncStatus::Idle;
        v.screen.page = 77;
        v.screen.pending = 21;
        shots.push(("clicked", v));
        // A sync: one screen for searching, connected and sending, then the result.
        v.link = Link::Searching;
        shots.push(("syncing", v));
        v.link = Link::Off;
        v.screen.sync = SyncStatus::Synced;
        v.screen.pending = 0;
        v.ebook_page = 77;
        shots.push(("synced-in-sync", v));
        v.ebook_page = 143;
        shots.push(("synced-ebook-ahead", v));
        v.screen.sync = SyncStatus::Idle;
        v.screen.page = 80;
        v.screen.pending = 3;
        shots.push(("ebook-ahead-catching-up", v));
        v.screen.page = 143;
        v.screen.pending = 4;
        shots.push(("caught-up", v));
        v.ebook_page = 0;
        v.screen.page = 77;
        v.screen.pending = 21;
        v.pairing = Some(Pairing::NotPaired);
        shots.push(("not-paired", v));
        for (name, v) in shots {
            let mut fb = Box::new(Framebuffer::white());
            render(&v, &mut fb, &X4_LABELS);
            std::fs::write(std::format!("{dir}/{name}.bmp"), bmp(&fb)).unwrap();
        }
        let mut fb = Box::new(Framebuffer::white());
        v.pairing = None;
        render_sleep(&v, &mut fb);
        std::fs::write(std::format!("{dir}/asleep.bmp"), bmp(&fb)).unwrap();
    }

    /// A 1-bit portrait BMP.
    fn bmp(fb: &Framebuffer) -> Vec<u8> {
        let row = (WIDTH as usize).div_ceil(32) * 4;
        let data = row * HEIGHT as usize;
        let mut out = Vec::new();
        let le32 = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
        out.extend_from_slice(b"BM");
        le32(&mut out, (62 + data) as u32);
        le32(&mut out, 0);
        le32(&mut out, 62);
        le32(&mut out, 40);
        le32(&mut out, WIDTH);
        le32(&mut out, HEIGHT);
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        for v in [0, data as u32, 2835, 2835, 2, 2] {
            le32(&mut out, v);
        }
        out.extend_from_slice(&[0, 0, 0, 0, 255, 255, 255, 0]);
        for y in (0..HEIGHT).rev() {
            let mut bytes = std::vec![0u8; row];
            for x in 0..WIDTH {
                if !is_black(fb, x, y) {
                    bytes[(x / 8) as usize] |= 0x80 >> (x % 8);
                }
            }
            out.extend_from_slice(&bytes);
        }
        out
    }
}
