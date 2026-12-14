//! Pictures drawn among other content, as the agent's transcript shows them:
//! the terminal's graphics detected once, the cells a picture takes, and the
//! encoded pictures kept across frames.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::sync::OnceLock;

use base64::Engine;
use image::imageops::FilterType;
use image::{DynamicImage, ImageReader};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::Protocol;
use ratatui_image::{Image, Resize};

/// Encoded pictures kept at once; the one drawn longest ago goes first.
const KEPT: usize = 8;

/// The terminal's graphics: its protocol and the size of a cell in pixels.
#[derive(Clone)]
pub struct Graphics {
    picker: Picker,
    /// Whether the cell size follows the terminal: false for the made-up
    /// graphics of tests, whose cell size is fixed.
    live: bool,
}

impl Graphics {
    /// Ask the terminal, once per process. The query writes to the terminal
    /// and reads its answer, so call it between frames, never while one is
    /// drawn. `None` when the terminal cannot be asked at all; a terminal
    /// with no graphics protocol gets half-block pictures.
    ///
    /// Once is a must, not a saving: `ratatui-image` reads the answer on a
    /// thread of its own, and when the answer is late the call gives up but
    /// the thread reads stdin on, taking keys and halves of escape sequences
    /// from termide for the rest of its life. Every image path goes through
    /// here rather than querying itself.
    #[must_use]
    pub fn detect() -> Option<Self> {
        static DETECTED: OnceLock<Option<Picker>> = OnceLock::new();
        let mut graphics = DETECTED
            .get_or_init(|| Picker::from_query_stdio().ok())
            .clone()
            .map(|picker| Self { picker, live: true })?;
        graphics.refresh_cell_px();
        Some(graphics)
    }

    /// Take the cell size the terminal reports now, when it differs from
    /// the one asked at first: a font size change or a move to a screen of
    /// another density changes it, and a stale size draws the picture on
    /// more or fewer cells than it is given, cut or shrunk. Read from the
    /// window size, which reads no input, unlike the query. Returns whether
    /// it changed.
    pub fn refresh_cell_px(&mut self) -> bool {
        if !self.live {
            return false;
        }
        let Some(cell) = current_cell_px() else {
            return false;
        };
        if cell == self.picker.font_size() {
            return false;
        }
        let protocol = self.picker.protocol_type();
        // The only constructor that takes a cell size; it detects tmux from
        // the environment as the query does, and the protocol is set back.
        #[expect(
            deprecated,
            reason = "from_fontsize is the only constructor that takes a cell size"
        )]
        let mut picker = Picker::from_fontsize(cell);
        picker.set_protocol_type(protocol);
        self.picker = picker;
        true
    }

    /// The picker, for a widget that draws through `ratatui-image` itself.
    #[must_use]
    pub fn picker(&self) -> &Picker {
        &self.picker
    }

    /// Half-block pictures, without asking the terminal.
    #[must_use]
    pub fn halfblocks() -> Self {
        Self {
            picker: Picker::halfblocks(),
            live: false,
        }
    }

    /// The size of a cell in pixels.
    #[must_use]
    pub fn cell_px(&self) -> (u16, u16) {
        self.picker.font_size()
    }

    /// Whether a picture moves on screen as cheaply as text does. Kitty
    /// sends a picture once and places it with characters in its cells; half
    /// blocks are characters. Sixel and iTerm2 send the whole picture again
    /// wherever it moves.
    #[must_use]
    pub fn moves_cheaply(&self) -> bool {
        matches!(
            self.picker.protocol_type(),
            ProtocolType::Kitty | ProtocolType::Halfblocks
        )
    }

    /// Sixel graphics, without asking the terminal, for tests.
    #[must_use]
    pub fn sixel() -> Self {
        Self::made_up(ProtocolType::Sixel)
    }

    /// Kitty graphics, without asking the terminal, for tests.
    #[must_use]
    pub fn kitty() -> Self {
        Self::made_up(ProtocolType::Kitty)
    }

    fn made_up(protocol: ProtocolType) -> Self {
        let mut picker = Picker::halfblocks();
        picker.set_protocol_type(protocol);
        Self {
            picker,
            live: false,
        }
    }
}

/// The cell size in pixels from the terminal's window size; `None` where
/// the terminal reports no pixel size (tmux, some Windows consoles).
fn current_cell_px() -> Option<(u16, u16)> {
    let size = crossterm::terminal::window_size().ok()?;
    if size.columns == 0 || size.rows == 0 || size.width == 0 || size.height == 0 {
        return None;
    }
    Some((size.width / size.columns, size.height / size.rows)).filter(|(w, h)| *w > 0 && *h > 0)
}

/// The bytes of the picture in base64 `data`, as its file holds them.
#[must_use]
pub fn picture_bytes(data: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD.decode(data).ok()
}

/// The file extension for picture `bytes`, read from the format they are
/// in, when that is one the image panel opens: a raster image, never a
/// vector or document format, whatever media type came with the bytes.
#[must_use]
pub fn picture_extension(bytes: &[u8]) -> Option<&'static str> {
    use image::ImageFormat;
    Some(match image::guess_format(bytes).ok()? {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpg",
        ImageFormat::Gif => "gif",
        ImageFormat::WebP => "webp",
        ImageFormat::Bmp => "bmp",
        ImageFormat::Ico => "ico",
        ImageFormat::Tiff => "tiff",
        _ => return None,
    })
}

fn decode_bytes(data: &str) -> Option<Vec<u8>> {
    picture_bytes(data)
}

fn decode(data: &str) -> Option<DynamicImage> {
    let bytes = decode_bytes(data)?;
    ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()
}

/// The size in pixels of the picture in base64 `data`, read from its header.
#[must_use]
pub fn picture_size(data: &str) -> Option<(u32, u32)> {
    let bytes = decode_bytes(data)?;
    ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

/// A key for the picture in base64 `data`, the same for the same picture.
#[must_use]
pub fn picture_key(data: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut hasher);
    hasher.finish()
}

/// The `(columns, rows)` a picture of `px` pixels takes, drawn no larger
/// than itself and within `max` cells, its proportions kept, on cells of
/// `cell` pixels.
#[must_use]
pub fn fit_cells(px: (u32, u32), cell: (u16, u16), max: (u16, u16)) -> (u16, u16) {
    let (cw, ch) = (f64::from(cell.0.max(1)), f64::from(cell.1.max(1)));
    let (w, h) = (f64::from(px.0.max(1)), f64::from(px.1.max(1)));
    let (max_cols, max_rows) = (max.0.max(1), max.1.max(1));
    let scale = 1f64
        .min(f64::from(max_cols) * cw / w)
        .min(f64::from(max_rows) * ch / h);
    // Whole cells: the rounding never adds more than a cell, and the bound
    // holds.
    let cols = ((w * scale / cw).ceil() as u16).clamp(1, max_cols);
    let rows = ((h * scale / ch).ceil() as u16).clamp(1, max_rows);
    (cols, rows)
}

struct Entry {
    /// `None` when the data does not decode: nothing is drawn for it.
    fitted: Option<Fitted>,
    /// The `(columns, rows)` it is fitted to, decoded or not.
    size: (u16, u16),
    /// The frame it was last drawn in.
    drawn: u64,
}

/// A picture fitted to the cells it takes, and encoded for the terminal.
struct Fitted {
    /// The `(columns, rows)` it was fitted to.
    size: (u16, u16),
    /// Its pixels at that size, which a part is cut from.
    image: DynamicImage,
    /// The whole picture encoded.
    whole: Protocol,
    /// The part last drawn on its own, where a part is a picture of its
    /// own (Sixel, iTerm2): its first row and rows, and its encoding.
    part: Option<((u16, u16), Option<Protocol>)>,
}

impl Fitted {
    fn new(graphics: &Graphics, image: DynamicImage, size: (u16, u16)) -> Option<Self> {
        let (cw, ch) = graphics.cell_px();
        let (width, height) = (
            u32::from(size.0) * u32::from(cw.max(1)),
            u32::from(size.1) * u32::from(ch.max(1)),
        );
        // No larger than itself, as `Resize::Fit` draws it. Shrunk smoothly
        // (Triangle) when larger than its cells; magnified crisply (Nearest)
        // when smaller or an exact fit, so pixel art — the poker cards, say —
        // keeps its hard edges instead of the blur a smooth filter leaves on
        // an upscale. The image panel chooses a filter the same way.
        let (image, filter) = if image.width() > width || image.height() > height {
            (
                image.resize(width, height, FilterType::Triangle),
                FilterType::Triangle,
            )
        } else {
            (image, FilterType::Nearest)
        };
        let whole = graphics
            .picker
            .new_protocol(
                image.clone(),
                Rect::new(0, 0, size.0, size.1),
                Resize::Fit(Some(filter)),
            )
            .ok()?;
        Some(Self {
            size,
            image,
            whole,
            part: None,
        })
    }

    /// Draw rows `skip..skip + area.height` of the picture over `area`.
    fn draw(&mut self, graphics: &Graphics, skip: u16, area: Rect, buf: &mut Buffer) {
        let shown = self.whole.area().height;
        let rows = area.height.min(shown.saturating_sub(skip));
        if rows == 0 {
            return;
        }
        let area = Rect {
            height: rows,
            ..area
        };
        if skip == 0 && rows == shown {
            Image::new(&self.whole).render(area, buf);
            return;
        }
        match &self.whole {
            // Kitty places the picture with characters, a row of them per
            // row of cells: the rows in sight are drawn, the rest left out.
            Protocol::Kitty(kitty) => {
                kitty.skip_lines(skip);
                Image::new(&self.whole).render(area, buf);
                kitty.skip_lines(0);
            }
            // Half blocks are characters too: the whole picture is drawn
            // aside and the rows in sight copied.
            Protocol::Halfblocks(_) => {
                let whole = self.whole.area();
                let mut aside = Buffer::empty(Rect::new(0, 0, whole.width, whole.height));
                Image::new(&self.whole).render(aside.area, &mut aside);
                for y in 0..rows {
                    for x in 0..whole.width.min(area.width) {
                        buf[(area.x + x, area.y + y)] = aside[(x, skip + y)].clone();
                    }
                }
            }
            // Sixel and iTerm2 draw pixels from the cursor down, so a part is
            // a picture of its own: the rows in sight cut from the pixels.
            Protocol::Sixel(_) | Protocol::ITerm2(_) => {
                if self.part.as_ref().map(|(at, _)| *at) != Some((skip, rows)) {
                    self.part = Some(((skip, rows), self.cut(graphics, skip, rows)));
                }
                if let Some((_, Some(part))) = &self.part {
                    Image::new(part).render(area, buf);
                }
            }
        }
    }

    /// Rows `skip..skip + rows` of the picture, encoded on their own.
    fn cut(&self, graphics: &Graphics, skip: u16, rows: u16) -> Option<Protocol> {
        let ch = u32::from(graphics.cell_px().1.max(1));
        let top = u32::from(skip) * ch;
        let height = (u32::from(rows) * ch).min(self.image.height().saturating_sub(top));
        if height == 0 {
            return None;
        }
        let part = self.image.crop_imm(0, top, self.image.width(), height);
        graphics
            .picker
            .new_protocol(part, Rect::new(0, 0, self.size.0, rows), Resize::Fit(None))
            .ok()
    }
}

/// Pictures encoded for the terminal, by [`picture_key`], so a picture that
/// stays on screen is decoded and encoded once rather than every frame.
#[derive(Default)]
pub struct InlinePictures {
    entries: HashMap<u64, Entry>,
    frame: u64,
}

impl InlinePictures {
    /// Start a frame: what is drawn from now on counts as drawn in it.
    pub fn next_frame(&mut self) {
        self.frame += 1;
    }

    /// Forget every encoded picture, so each is encoded again when drawn.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Draw the picture in base64 `data`, keyed `key`, fitted into `area`.
    pub fn draw(
        &mut self,
        graphics: &Graphics,
        key: u64,
        data: &str,
        area: Rect,
        buf: &mut Buffer,
    ) {
        self.draw_part(graphics, key, data, (area.width, area.height), 0, area, buf);
    }

    /// Draw part of the picture in base64 `data`, keyed `key`, fitted into
    /// `size` cells: its rows from `skip` on, as many as `area` holds, over
    /// `area`. A picture cut by an edge shows what of it is in sight.
    #[expect(
        clippy::too_many_arguments,
        reason = "the picture, its fit and its part"
    )]
    pub fn draw_part(
        &mut self,
        graphics: &Graphics,
        key: u64,
        data: &str,
        size: (u16, u16),
        skip: u16,
        area: Rect,
        buf: &mut Buffer,
    ) {
        if !self.entries.contains_key(&key) && self.entries.len() >= KEPT {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.drawn)
                .map(|(key, _)| *key);
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
        let fit = |size| decode(data).and_then(|image| Fitted::new(graphics, image, size));
        let entry = self.entries.entry(key).or_insert_with(|| Entry {
            fitted: fit(size),
            size,
            drawn: 0,
        });
        // A panel resized fits the picture to other cells.
        if entry.size != size {
            entry.fitted = fit(size);
            entry.size = size;
        }
        entry.drawn = self.frame;
        if let Some(fitted) = entry.fitted.as_mut() {
            fitted.draw(graphics, skip, area, buf);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `w`×`h` PNG as base64.
    fn png(w: u32, h: u32) -> String {
        let image =
            DynamicImage::ImageRgb8(image::RgbImage::from_pixel(w, h, image::Rgb([200, 30, 30])));
        let mut bytes = Vec::new();
        image
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    #[test]
    fn the_size_comes_from_the_header() {
        assert_eq!(picture_size(&png(30, 20)), Some((30, 20)));
        assert_eq!(picture_size("not base64!"), None);
    }

    /// The extension follows the bytes, and only a raster format the image
    /// panel opens gets one.
    #[test]
    fn the_extension_comes_from_the_bytes() {
        let bytes = picture_bytes(&png(3, 2)).unwrap();
        assert_eq!(picture_extension(&bytes), Some("png"));
        assert_eq!(picture_extension(b"GIF89a\x01\x00\x01\x00"), Some("gif"));
        assert_eq!(picture_extension(b"\xff\xd8\xff\xe0"), Some("jpg"));
        assert_eq!(picture_extension(b"<svg xmlns=\"x\"></svg>"), None);
        assert_eq!(picture_extension(b"<!DOCTYPE html><html>"), None);
        // A format `image` knows but the image panel does not open.
        assert_eq!(picture_extension(b"qoif\x00\x00\x00\x01"), None);
        assert_eq!(picture_extension(b""), None);
    }

    #[test]
    fn a_picture_fits_its_bound_and_keeps_its_proportions() {
        // 10×20 px cells: 1000×1000 px into 40×10 cells is height-bound.
        assert_eq!(fit_cells((1000, 1000), (10, 20), (40, 10)), (20, 10));
        // Width-bound.
        assert_eq!(fit_cells((1000, 100), (10, 20), (40, 10)), (40, 2));
        // Never larger than itself.
        assert_eq!(fit_cells((50, 40), (10, 20), (40, 10)), (5, 2));
    }

    #[test]
    fn drawing_fills_the_area_and_keeps_few_pictures() {
        let graphics = Graphics::halfblocks();
        let mut pictures = InlinePictures::default();
        let area = Rect::new(0, 0, 4, 2);
        let mut buf = Buffer::empty(area);
        for n in 0..=KEPT as u32 {
            pictures.next_frame();
            let data = png(8 + n, 8);
            pictures.draw(&graphics, picture_key(&data), &data, area, &mut buf);
        }
        assert_eq!(pictures.entries.len(), KEPT);
        // Half blocks paint the cells in the picture's colour.
        assert!(buf
            .content
            .iter()
            .any(|cell| cell.fg != ratatui::style::Color::Reset
                || cell.bg != ratatui::style::Color::Reset));
    }
}
