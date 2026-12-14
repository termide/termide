//! Image panel for native graphics rendering.
//!
//! Uses ratatui-image to render images directly to the parent terminal
//! via its graphics protocol (Kitty, Sixel, iTerm2, or halfblocks fallback).
//!
//! The image opens fitted to the panel, aspect ratio preserved and centred.
//! `+`/`-` (or the mouse wheel) zoom around the centre of the visible part,
//! the arrow keys pan a zoomed image and `0` returns to the fitted view.

pub mod inline;
mod view;

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};

use anyhow::Result;
use crossterm::event::{KeyCode, KeyModifiers};
use image::{imageops::FilterType, DynamicImage};
use ratatui::{
    buffer::Buffer,
    layout::{Alignment, Rect},
    prelude::Widget,
    style::{Color, Style},
    widgets::Paragraph,
};
use ratatui_image::{protocol::StatefulProtocol, Resize, StatefulImage};

use termide_core::{
    CommandResult, Config, Panel, PanelCommand, PanelEvent, PanelState, RenderContext, SegmentKind,
    StatusSegment, Theme, WidthPreference,
};

use view::Viewport;

/// Past this many pixels on its longer side an image also gets a copy
/// scaled down to it, which the whole-image view is drawn from: no panel is
/// that many pixels wide, and resampling the full image for every redraw of
/// the fitted view is what made a large photo slow.
const PREVIEW_SIDE: u32 = 4096;

/// What the decoding thread hands back.
struct Decoded {
    source: DynamicImage,
    preview: Option<DynamicImage>,
}

/// Decode `path` on a thread; the receiver gets the image or the error.
fn decode_async(path: PathBuf) -> Receiver<Result<Decoded, String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let decoded = image::open(&path)
            .map(|source| {
                let preview = (source.width().max(source.height()) > PREVIEW_SIDE)
                    .then(|| source.thumbnail(PREVIEW_SIDE, PREVIEW_SIDE));
                Decoded { source, preview }
            })
            .map_err(|e| e.to_string());
        let _ = tx.send(decoded);
    });
    rx
}

/// Image panel for displaying images using terminal graphics protocols.
pub struct ImagePanel {
    /// Path to the image file
    file_path: PathBuf,
    /// Display title (filename)
    title: String,
    /// The terminal's graphics protocol and cell size.
    graphics: Option<inline::Graphics>,
    /// Decoded image; crops of it are handed to the protocol as the view moves.
    source: Option<DynamicImage>,
    /// The image scaled down to [`PREVIEW_SIDE`], for a large one: what
    /// the view of the whole image is drawn from.
    preview: Option<DynamicImage>,
    /// The decoding running on a thread; the panel shows a spinner until it
    /// lands. Replacing it drops the result of the one before.
    decoding: Option<Receiver<Result<Decoded, String>>>,
    /// Encoded protocol for the source window it was built from `(x, y, w, h)`.
    /// Rebuilt only when zoom or panning change that window; the protocol
    /// itself re-encodes when the panel area changes.
    encoded: Option<((u32, u32, u32, u32), StatefulProtocol)>,
    /// Zoom and pan state.
    view: Viewport,
    /// Area of the last render, the frame zoom and pan are anchored to.
    last_area: Rect,
    /// Error message if image loading failed
    error: Option<String>,
}

impl ImagePanel {
    /// Create a new image panel for the given file path.
    pub fn new(path: PathBuf) -> Result<Self> {
        let t = termide_i18n::t();
        let title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(t.panel_image())
            .to_string();

        let mut panel = Self {
            file_path: path.clone(),
            title,
            graphics: None,
            source: None,
            preview: None,
            decoding: None,
            encoded: None,
            view: Viewport::default(),
            last_area: Rect::default(),
            error: None,
        };

        // Initialize picker and load image
        panel.load_image(&path);

        Ok(panel)
    }

    /// Check if graphics protocol is available in the current terminal.
    ///
    /// The parent terminal is asked once per process, through
    /// [`inline::Graphics::detect`]: each query leaves a thread reading
    /// stdin when the answer is late, which then takes termide's keys.
    pub fn graphics_available() -> bool {
        inline::Graphics::detect().is_some()
    }

    /// Update the displayed image to a new path.
    pub fn set_image(&mut self, path: PathBuf) {
        self.file_path = path.clone();
        let t = termide_i18n::t();
        self.title = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(t.panel_image())
            .to_string();
        self.view.reset();
        // Another file: the one shown so far does not stand in for it
        // while it decodes.
        self.source = None;
        self.preview = None;
        self.encoded = None;
        self.load_image(&path);
    }

    /// Load image from file path.
    fn load_image(&mut self, path: &Path) {
        // Initialize picker if not already done
        if self.graphics.is_none() {
            match inline::Graphics::detect() {
                Some(graphics) => self.graphics = Some(graphics),
                None => {
                    let t = termide_i18n::t();
                    self.error = Some(t.image_error_fmt(t.image_no_graphics_reply()));
                    return;
                }
            }
        }

        // Decoding a large photo takes long: it runs on a thread, and the
        // image shown so far, on a reload, stays until it lands.
        self.decoding = Some(decode_async(path.to_path_buf()));
    }

    /// Take in the decoded image once the thread has it; true when it
    /// landed or failed.
    fn poll_decoding(&mut self) -> bool {
        let Some(rx) = &self.decoding else {
            return false;
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => Err("the decoder stopped".to_string()),
        };
        self.decoding = None;
        match result {
            Ok(decoded) => {
                self.source = Some(decoded.source);
                self.preview = decoded.preview;
                self.encoded = None;
                self.error = None;
            }
            Err(e) => {
                self.error = Some(termide_i18n::t().image_error_fmt(&e));
            }
        }
        true
    }

    /// Source image size in pixels.
    fn dims(&self) -> Option<(u32, u32)> {
        self.source.as_ref().map(|img| (img.width(), img.height()))
    }

    /// Cell size in pixels reported by the terminal.
    fn font(&self) -> (u16, u16) {
        self.graphics
            .as_ref()
            .map(inline::Graphics::cell_px)
            .unwrap_or((1, 1))
    }

    /// Zoom by `steps` around the centre of the visible window.
    fn zoom(&mut self, steps: i32) -> Vec<PanelEvent> {
        let Some(dims) = self.dims() else {
            return vec![];
        };
        let before = self.view;
        self.view.zoom_by(steps, dims, self.last_area, self.font());
        if self.view == before {
            return vec![];
        }
        vec![PanelEvent::NeedsRedraw]
    }

    /// Pan the visible window; no-op while the whole image is on screen.
    fn pan(&mut self, dx: i32, dy: i32) -> Vec<PanelEvent> {
        let Some(dims) = self.dims() else {
            return vec![];
        };
        let before = self.view;
        self.view.pan(dx, dy, dims, self.last_area, self.font());
        if self.view == before {
            return vec![];
        }
        vec![PanelEvent::NeedsRedraw]
    }

    /// Back to the fitted view.
    fn fit(&mut self) -> Vec<PanelEvent> {
        if self.view.is_fit() {
            return vec![];
        }
        self.view.reset();
        vec![PanelEvent::NeedsRedraw]
    }
}

impl Panel for ImagePanel {
    fn name(&self) -> &'static str {
        "image"
    }

    fn width_preference(&self) -> WidthPreference {
        WidthPreference::PreferWide
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn prepare_render(&mut self, _theme: &Theme, _config: &std::sync::Arc<Config>) {
        // No preparation needed
    }

    fn render(&mut self, area: Rect, buf: &mut Buffer, _ctx: &RenderContext) {
        // Accordion already draws border with title, render directly to area
        self.last_area = area;

        // If there's an error, display it
        if let Some(ref error) = self.error {
            let error_text = Paragraph::new(error.as_str()).style(Style::default().fg(Color::Red));
            error_text.render(area, buf);
            return;
        }

        // The cell size changes with the font or the screen; the picture
        // encoded for the old one would take the wrong number of cells.
        if let Some(graphics) = self.graphics.as_mut() {
            if graphics.refresh_cell_px() {
                self.encoded = None;
            }
        }
        let (Some(graphics), Some(source)) = (self.graphics.as_ref(), self.source.as_ref()) else {
            if self.decoding.is_some() {
                let text = format!(
                    "{} {}",
                    termide_config::constants::spinner_frame(),
                    termide_i18n::t().image_loading()
                );
                let middle = Rect {
                    y: area.y + area.height / 2,
                    height: area.height.min(1),
                    ..area
                };
                Paragraph::new(text)
                    .alignment(Alignment::Center)
                    .render(middle, buf);
            }
            return;
        };
        let picker = graphics.picker();
        let dims = (source.width(), source.height());
        let Some(layout) = self.view.layout(dims, area, picker.font_size()) else {
            return;
        };

        // Hand the protocol only the visible window; it scales that to the
        // centred rect, so the rest of the area stays free of graphics.
        if self.encoded.as_ref().map(|(crop, _)| *crop) != Some(layout.crop) {
            let (x, y, w, h) = layout.crop;
            let window = if (x, y, w, h) == (0, 0, dims.0, dims.1) {
                self.preview.as_ref().unwrap_or(source).clone()
            } else {
                source.crop_imm(x, y, w, h)
            };
            self.encoded = Some((layout.crop, picker.new_resize_protocol(window)));
        }

        // Crisp pixels once the image is magnified, smooth resampling otherwise.
        let filter = if layout.percent >= 200 {
            FilterType::Nearest
        } else {
            FilterType::Triangle
        };
        if let Some((_, state)) = self.encoded.as_mut() {
            let widget = StatefulImage::default().resize(Resize::Scale(Some(filter)));
            ratatui::prelude::StatefulWidget::render(widget, layout.rect, buf, state);
        }
    }

    fn tick(&mut self) -> Vec<PanelEvent> {
        // A redraw when the image lands, and one per tick while it
        // decodes, for the spinner.
        if self.poll_decoding() || self.decoding.is_some() {
            vec![PanelEvent::NeedsRedraw]
        } else {
            vec![]
        }
    }

    fn handle_key(&mut self, chord: termide_core::KeyChord) -> Vec<PanelEvent> {
        // No text input here: every key is a shortcut, matched on the
        // layout-normalized form so it works on a Cyrillic layout too.
        let key = chord.canonical;
        if key.code == KeyCode::Char('q') {
            return vec![PanelEvent::ClosePanel];
        }
        if key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return vec![];
        }
        match key.code {
            // `=` is the unshifted `+` on a US layout.
            KeyCode::Char('+') | KeyCode::Char('=') => self.zoom(1),
            KeyCode::Char('-') => self.zoom(-1),
            KeyCode::Char('0') => self.fit(),
            KeyCode::Left => self.pan(-1, 0),
            KeyCode::Right => self.pan(1, 0),
            KeyCode::Up => self.pan(0, -1),
            KeyCode::Down => self.pan(0, 1),
            _ => vec![],
        }
    }

    fn handle_scroll(&mut self, delta: i32, _panel_area: Rect) -> Vec<PanelEvent> {
        // Wheel up zooms in, wheel down zooms out; one step per batch.
        match delta.signum() {
            -1 => self.zoom(1),
            1 => self.zoom(-1),
            _ => vec![],
        }
    }

    fn status_segments(&self) -> Vec<StatusSegment> {
        let t = termide_i18n::t();
        let Some(dims) = self.dims().filter(|_| self.graphics.is_some()) else {
            return vec![];
        };
        let Some(layout) = self.view.layout(dims, self.last_area, self.font()) else {
            return vec![];
        };
        let fit_kind = if self.view.is_fit() {
            SegmentKind::Inactive
        } else {
            SegmentKind::Active
        };
        vec![
            StatusSegment::new(" ", SegmentKind::Label),
            StatusSegment::new(format!("{}×{}", dims.0, dims.1), SegmentKind::Value),
            StatusSegment::new(" │ ", SegmentKind::Label),
            StatusSegment::new(format!("{} ", t.status_zoom()), SegmentKind::Label),
            StatusSegment::new(format!("{}%", layout.percent), SegmentKind::Value),
            StatusSegment::new(" ", SegmentKind::Label),
            StatusSegment::clickable("[−]", SegmentKind::Active, "zoom_out"),
            StatusSegment::new(" ", SegmentKind::Label),
            StatusSegment::clickable("[+]", SegmentKind::Active, "zoom_in"),
            StatusSegment::new(" ", SegmentKind::Label),
            StatusSegment::clickable(t.status_zoom_fit(), fit_kind, "zoom_fit"),
        ]
    }

    fn handle_status_action(&mut self, action: &str) -> Vec<PanelEvent> {
        match action {
            "zoom_in" => self.zoom(1),
            "zoom_out" => self.zoom(-1),
            "zoom_fit" => self.fit(),
            _ => vec![],
        }
    }

    fn handle_command(&mut self, cmd: PanelCommand<'_>) -> CommandResult {
        match cmd {
            PanelCommand::Reload => {
                self.load_image(&self.file_path.clone());
                CommandResult::NeedsRedraw(true)
            }
            _ => CommandResult::None,
        }
    }

    fn to_state(&self, _project_dir: &Path) -> Option<PanelState> {
        Some(PanelState::Image {
            path: self.file_path.clone(),
        })
    }

    fn get_working_directory(&self) -> Option<PathBuf> {
        self.file_path.parent().map(|p| p.to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(path: &Path) -> ImagePanel {
        ImagePanel {
            file_path: path.to_path_buf(),
            title: String::new(),
            graphics: None,
            source: None,
            preview: None,
            decoding: None,
            encoded: None,
            view: Viewport::default(),
            last_area: Rect::default(),
            error: None,
        }
    }

    /// Wait for the decoding thread through the panel's tick.
    fn decoded(panel: &mut ImagePanel) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while panel.decoding.is_some() {
            assert!(std::time::Instant::now() < deadline, "no decoded image");
            assert_eq!(panel.tick().len(), 1, "a redraw each tick until it lands");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(panel.tick().is_empty(), "no redraws once it landed");
    }

    /// The image decodes on a thread, the spinner shows meanwhile, and a
    /// large one gets a preview no wider than `PREVIEW_SIDE`.
    #[test]
    fn an_image_decodes_off_the_ui_thread() {
        let dir = tempfile::tempdir().unwrap();
        let small = dir.path().join("small.png");
        image::RgbaImage::from_pixel(4, 3, image::Rgba([1, 2, 3, 255]))
            .save(&small)
            .unwrap();
        let large = dir.path().join("large.png");
        image::GrayImage::new(PREVIEW_SIDE * 2, 10)
            .save(&large)
            .unwrap();

        let mut p = panel(&small);
        p.decoding = Some(decode_async(small.clone()));
        let area = Rect::new(0, 0, 20, 5);
        let mut buf = Buffer::empty(area);
        let colors = termide_core::ThemeColors::default();
        let ctx = RenderContext {
            theme: &colors,
            config: &termide_core::PanelConfig {
                tab_size: 4,
                word_wrap: false,
                show_line_numbers: false,
                show_hidden_files: false,
            },
            is_focused: true,
            panel_index: 0,
            terminal_width: area.width,
            terminal_height: area.height,
            border_right_x: None,
            border_left_x: None,
            border_bottom_y: None,
        };
        p.render(area, &mut buf, &ctx);
        let middle: String = (0..20).map(|x| buf[(x, 2)].symbol().to_string()).collect();
        assert!(
            middle.contains(termide_i18n::t().image_loading()),
            "{middle:?}"
        );
        decoded(&mut p);
        assert_eq!(p.dims(), Some((4, 3)));
        assert!(p.preview.is_none());

        p.decoding = Some(decode_async(large));
        decoded(&mut p);
        assert_eq!(p.dims(), Some((PREVIEW_SIDE * 2, 10)));
        let preview = p.preview.as_ref().unwrap();
        assert_eq!(preview.width(), PREVIEW_SIDE);

        p.decoding = Some(decode_async(dir.path().join("missing.png")));
        decoded(&mut p);
        assert!(p.error.is_some());
    }

    /// Kitty: the first frame carries the image data in its top anchor, and
    /// every row of the picture reaches the terminal in that frame, not the
    /// top one alone; zoomed, every row of the new size does too.
    #[test]
    fn every_row_of_a_kitty_picture_is_sent() {
        let mut p = panel(Path::new("x.png"));
        p.graphics = Some(inline::Graphics::kitty());
        p.source = Some(DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            400,
            200,
            image::Rgb([9, 9, 9]),
        )));
        let area = Rect::new(0, 0, 60, 20);
        let colors = termide_core::ThemeColors::default();
        let config = termide_core::PanelConfig {
            tab_size: 4,
            word_wrap: false,
            show_line_numbers: false,
            show_hidden_files: false,
        };
        let ctx = RenderContext {
            theme: &colors,
            config: &config,
            is_focused: true,
            panel_index: 0,
            terminal_width: area.width,
            terminal_height: area.height,
            border_right_x: None,
            border_left_x: None,
            border_bottom_y: None,
        };
        let mut previous = Buffer::empty(area);
        for zoom in [0, -1, 2] {
            p.zoom(zoom);
            let mut buf = Buffer::empty(area);
            p.render(area, &mut buf, &ctx);
            termide_core::pin_graphics_anchor_width(&mut buf);
            let anchors: Vec<u16> = (0..area.height)
                .filter(|&y| (0..area.width).any(|x| buf[(x, y)].symbol().starts_with('\x1b')))
                .collect();
            assert!(anchors.len() > 1, "zoom {zoom}: {anchors:?}");
            let sent: Vec<u16> = previous
                .diff(&buf)
                .into_iter()
                .filter(|(_, _, cell)| cell.symbol().starts_with('\x1b'))
                .map(|(_, y, _)| y)
                .collect();
            assert_eq!(sent, anchors, "zoom {zoom}");
            previous = buf;
        }
    }

    /// Every extension the file manager routes to this panel must decode.
    #[test]
    fn the_routed_raster_formats_decode() {
        let dir = std::env::temp_dir().join(format!("termide-image-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([10, 20, 30, 255]));
        for ext in ["png", "jpg", "gif", "webp", "bmp", "ico", "tiff"] {
            let path = dir.join(format!("pixel.{ext}"));
            // JPEG has no alpha channel; the rest take RGBA as found in the wild.
            let saved = if ext == "jpg" {
                image::DynamicImage::ImageRgba8(img.clone())
                    .to_rgb8()
                    .save(&path)
            } else {
                img.save(&path)
            };
            saved.unwrap_or_else(|e| panic!("encode {ext}: {e}"));
            let back = image::open(&path).unwrap_or_else(|e| panic!("decode {ext}: {e}"));
            assert_eq!((back.width(), back.height()), (4, 4), "{ext}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
