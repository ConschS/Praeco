//! Inline terminal images. Network, disk, decoding, resizing and encoding stay off the UI thread.
use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{Cursor, Read, Write},
    num::NonZeroU16,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::SystemTime,
};

use anyhow::{Context, Result, ensure};
use image::{DynamicImage, ImageDecoder, ImageReader, Limits};
use ratatui::{
    Frame,
    buffer::{Buffer, CellDiffOption},
    layout::Rect,
    widgets::{Paragraph, Widget, Wrap},
};
use ratatui_image::{
    Image, Resize,
    picker::{Picker, ProtocolType},
    protocol::{Protocol, halfblocks::Halfblocks},
};
use reqwest::blocking::Client;
use sha2::{Digest, Sha256};

use crate::{subscriptions::http_url, web};

const MAX_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_PIXELS: u64 = 16 * 1024 * 1024;
const MAX_CACHE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_CACHE_FILES: usize = 128;

/// Keep caches for different --cache databases separate, including relative paths.
pub fn cache_path(database: &Path) -> PathBuf {
    let mut name = database.as_os_str().to_owned();
    name.push(".images");
    PathBuf::from(name)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Request {
    url: String,
    width: u16,
    height: u16,
    top: u16,
    visible: u16,
}

impl Request {
    fn same_canvas(&self, other: &Self) -> bool {
        self.url == other.url && self.width == other.width && self.height == other.height
    }
}

struct Rendered {
    canvas: Arc<DynamicImage>,
    protocol: Protocol,
    preview: Arc<Buffer>,
    // Conservative accounting includes both the RGBA canvas and terminal encoding.
    cost: usize,
}

type Loaded = std::result::Result<Rendered, String>;
const MAX_MEMORY_BYTES: usize = 64 * 1024 * 1024;
const MAX_RENDERED: usize = 16;

#[derive(Default)]
pub struct Gallery {
    config: Option<(PathBuf, Picker)>,
    desired: Vec<Request>,
    worker: Option<(Request, Receiver<Loaded>)>,
    loaded: VecDeque<(Request, Loaded)>,
}

impl Gallery {
    pub fn enabled(cache: PathBuf, picker: Picker) -> Self {
        Self {
            config: Some((cache, picker)),
            ..Self::default()
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.config.is_some()
    }

    /// Leaving the alternate screen for an external tool can discard native
    /// graphics. Re-encode/retransmit on return; the disk cache still survives.
    pub fn reset_terminal(&mut self) {
        self.desired.clear();
        self.loaded.clear();
        self.worker = None;
    }

    /// Stable reservations prevent images arriving from moving the prose around.
    pub fn inline_height(width: u16) -> u16 {
        (width / 4).clamp(4, 18)
    }

    /// Called even when help, a small terminal, or another screen hides the images.
    pub fn begin_frame(&mut self) {
        self.desired.clear();
    }

    #[cfg(test)]
    fn render(&mut self, frame: &mut Frame, area: Rect, url: &str) {
        self.render_inline(frame, area, url, area.height, 0);
    }

    /// Clip a fixed-size image canvas by terminal rows. Never fit the whole image
    /// into the smaller visible rectangle: that would squash it while scrolling.
    pub fn render_inline(
        &mut self,
        frame: &mut Frame,
        area: Rect,
        url: &str,
        height: u16,
        top: u16,
    ) {
        if area.is_empty() {
            return;
        }
        if self.config.is_none() {
            frame.render_widget(
                Paragraph::new("Image loading is off (--no-images). --demo always stays offline.")
                    .wrap(Wrap { trim: false }),
                area,
            );
            return;
        }
        // Kitty placeholders and half-block cells can be clipped directly. Cache
        // their whole canvas, not a different encoding for every scroll position.
        let reusable = matches!(
            self.config.as_ref().unwrap().1.protocol_type(),
            ProtocolType::Kitty | ProtocolType::Halfblocks
        );
        let request = Request {
            url: url.into(),
            width: area.width,
            height,
            top: if reusable { 0 } else { top },
            visible: if reusable { height } else { area.height },
        };
        if !self.desired.contains(&request) && self.desired.len() < MAX_RENDERED {
            self.desired.push(request.clone());
        }
        // Mark hits as recently used. Repeated images can share the same encoding.
        if let Some(index) = self.loaded.iter().position(|(key, _)| key == &request) {
            let hit = self.loaded.remove(index).unwrap();
            self.loaded.push_back(hit);
        }
        match self
            .loaded
            .back()
            .filter(|(key, _)| key == &request)
            .map(|(_, result)| result)
        {
            Some(Ok(rendered)) => {
                if reusable {
                    render_rows(&rendered.protocol, frame, area, height, top);
                } else {
                    frame.render_widget(Image::new(&rendered.protocol), area);
                }
                // ratatui-image 10 embeds native graphics escape sequences in
                // the first cell of each Kitty row (or just the first cell for
                // Sixel/iTerm2). They are commands, not wide text. Without an
                // explicit width Ratatui skips subsequent rows, leaving stripes
                // and stale article text, and can swallow the footer entirely.
                if !matches!(rendered.protocol, Protocol::Halfblocks(_)) {
                    for y in area.top()..area.bottom() {
                        let cell = &mut frame.buffer_mut()[(area.x, y)];
                        if cell.symbol().contains('\x1b') {
                            // Native payloads move the cursor themselves. In
                            // particular Kitty's row payload ends at the bottom
                            // of the *whole* image. Restore the cursor to where
                            // Crossterm expects it after this one buffer cell;
                            // otherwise a following adjacent write can cut into
                            // the image or land on the wrong row.
                            let symbol =
                                format!("{}\x1b[{};{}H\x1b[C", cell.symbol(), y + 1, area.x + 1,);
                            cell.set_symbol(&symbol);
                            cell.set_diff_option(CellDiffOption::ForcedWidth(
                                NonZeroU16::new(1).unwrap(),
                            ));
                        }
                    }
                }
            }
            Some(Err(error)) => frame.render_widget(
                Paragraph::new(format!("Image unavailable: {error}")).wrap(Wrap { trim: false }),
                area,
            ),
            None => {
                // Sixel/iTerm2 need a newly encoded crop. Keep showing the
                // correct rows of the cached image while that job runs, rather
                // than flashing a loading message on every scroll step.
                if let Some(result) = self
                    .loaded
                    .iter()
                    .rev()
                    .find_map(|(key, result)| key.same_canvas(&request).then_some(result))
                {
                    match result {
                        Ok(rendered) => copy_rows(&rendered.preview, frame, area, top),
                        Err(error) => frame.render_widget(
                            Paragraph::new(format!("Image unavailable: {error}"))
                                .wrap(Wrap { trim: false }),
                            area,
                        ),
                    }
                } else {
                    frame.render_widget(Paragraph::new("Loading image…"), area);
                }
            }
        }
    }

    /// Only visible images are requested, one job at a time. Keep a bounded LRU of
    /// canvases/encoded slices so ordinary scrolling doesn't re-download images.
    pub fn tick(&mut self) -> bool {
        let mut changed = false;
        if let Some((request, receiver)) = &self.worker {
            let result = match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => {
                    Some(Err("Image worker stopped unexpectedly".into()))
                }
            };
            if let Some(result) = result {
                // A completed image is useful when scrolling back, even if it
                // left the viewport while the worker was running.
                if result.is_ok() || self.desired.iter().any(|key| key.same_canvas(request)) {
                    self.loaded.push_back((request.clone(), result));
                    changed = true;
                }
                self.worker = None;
            }
        }
        // Keep the bounded LRU when images leave the viewport: scrolling back
        // should reuse decoded/encoded images, not start over.
        while self.loaded.len() > 1
            && (self.loaded.len() > MAX_RENDERED
                || self
                    .loaded
                    .iter()
                    .map(|(_, item)| item.as_ref().map_or(1024, |image| image.cost))
                    .sum::<usize>()
                    > MAX_MEMORY_BYTES)
        {
            // Evict redundant crops before the last canvas of another image.
            let redundant = self
                .loaded
                .iter()
                .enumerate()
                .position(|(index, (key, _))| {
                    !self.desired.contains(key)
                        && self
                            .loaded
                            .iter()
                            .skip(index + 1)
                            .any(|(other, _)| key.same_canvas(other))
                });
            if let Some(index) = redundant.or_else(|| {
                self.loaded
                    .iter()
                    .position(|(key, _)| !self.desired.iter().any(|wanted| key.same_canvas(wanted)))
            }) {
                self.loaded.remove(index);
            } else if let Some((_, result)) =
                self.loaded.iter_mut().find(|(_, result)| result.is_ok())
            {
                // Avoid an eviction/reload loop on exceptionally large viewports.
                *result = Err("Too many large images visible; reduce the terminal size".into());
            } else {
                break;
            }
        }
        if self.worker.is_none()
            && let Some(request) = self
                .desired
                .iter()
                .find(|key| !self.loaded.iter().any(|(loaded, _)| loaded == *key))
                .cloned()
            && let Some((directory, picker)) = self.config.clone()
        {
            let canvas = self.loaded.iter().rev().find_map(|(key, result)| {
                if key.same_canvas(&request) {
                    result
                        .as_ref()
                        .ok()
                        .map(|image| (image.canvas.clone(), image.preview.clone()))
                } else {
                    None
                }
            });
            // A failure is shared by all slices of an image; scrolling must not
            // repeatedly retry an unreachable URL.
            if let Some(error) = self.loaded.iter().find_map(|(key, result)| {
                if key.same_canvas(&request) {
                    result.as_ref().err().cloned()
                } else {
                    None
                }
            }) {
                self.loaded.push_back((request, Err(error)));
                return true;
            }
            let (sender, receiver) = mpsc::channel();
            let work = request.clone();
            match thread::Builder::new()
                .name("praeco-image".into())
                .spawn(move || {
                    let result = (|| -> Result<Rendered> {
                        let (canvas, preview) = match canvas {
                            Some(cached) => cached,
                            None => {
                                let image =
                                    Cache::new(directory).load(&web::client()?, &work.url)?;
                                let canvas =
                                    Arc::new(make_canvas(&image, &work, picker.font_size())?);
                                let area = Rect::new(0, 0, work.width, work.height);
                                let mut preview = Buffer::empty(area);
                                let protocol =
                                    Protocol::Halfblocks(Halfblocks::new((*canvas).clone(), area)?);
                                Image::new(&protocol).render(area, &mut preview);
                                (canvas, Arc::new(preview))
                            }
                        };
                        ensure!(
                            u32::from(work.top) + u32::from(work.visible) <= u32::from(work.height),
                            "Invalid image clipping bounds"
                        );
                        let (_, font_height) = picker.font_size();
                        let slice = canvas.crop_imm(
                            0,
                            u32::from(work.top) * u32::from(font_height),
                            canvas.width(),
                            u32::from(work.visible) * u32::from(font_height),
                        );
                        let cost = canvas.as_bytes().len()
                            + slice.as_bytes().len() * 4
                            + preview.content.len() * std::mem::size_of::<ratatui::buffer::Cell>();
                        let protocol = picker.new_protocol(
                            slice,
                            Rect::new(0, 0, work.width, work.visible),
                            Resize::Fit(None),
                        )?;
                        Ok(Rendered {
                            canvas,
                            protocol,
                            preview,
                            cost,
                        })
                    })()
                    .map_err(|error| web::clean_text(&format!("{error:#}")));
                    // Quitting drops the receiver; never join or wait on network work.
                    let _ = sender.send(result);
                }) {
                Ok(_) => self.worker = Some((request, receiver)),
                Err(error) => {
                    self.loaded.push_back((request, Err(error.to_string())));
                    changed = true;
                }
            }
        }
        changed
    }
}

/// Render the full reusable encoding, then copy only the visible terminal rows.
/// Kitty's one-time upload lives in row zero; carry it to the first visible row
/// when the top is clipped, otherwise the terminal never receives the image.
fn render_rows(protocol: &Protocol, frame: &mut Frame, area: Rect, height: u16, top: u16) {
    let full = Rect::new(0, 0, area.width, height);
    let mut buffer = Buffer::empty(full);
    Image::new(protocol).render(full, &mut buffer);
    if top > 0 && matches!(protocol, Protocol::Kitty(_)) {
        let first = buffer[(0, 0)].symbol();
        if let Some(end) = first.find("\x1b[s") {
            let upload = first[..end].to_owned();
            let symbol = format!("{upload}{}", buffer[(0, top)].symbol());
            buffer[(0, top)].set_symbol(&symbol);
        }
    }
    copy_rows(&buffer, frame, area, top);
}

fn copy_rows(buffer: &Buffer, frame: &mut Frame, area: Rect, top: u16) {
    for y in 0..area.height {
        for x in 0..area.width {
            if let Some(cell) = buffer.cell((x, top.saturating_add(y))) {
                frame.buffer_mut()[(area.x + x, area.y + y)] = cell.clone();
            }
        }
    }
}

fn make_canvas(image: &DynamicImage, request: &Request, font: (u16, u16)) -> Result<DynamicImage> {
    let width = u32::from(request.width) * u32::from(font.0);
    let height = u32::from(request.height) * u32::from(font.1);
    ensure!(
        width > 0 && height > 0 && u64::from(width) * u64::from(height) <= 2 * 1024 * 1024,
        "Image viewport exceeds rendering limits"
    );
    let scaled = image.resize(width, height, image::imageops::FilterType::Triangle);
    let mut canvas = DynamicImage::new_rgba8(width, height);
    image::imageops::overlay(
        &mut canvas,
        &scaled,
        i64::from((width - scaled.width()) / 2),
        i64::from((height - scaled.height()) / 2),
    );
    Ok(canvas)
}

struct Cache {
    directory: PathBuf,
    max_bytes: u64,
    max_files: usize,
}

impl Cache {
    fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            max_bytes: MAX_CACHE_BYTES,
            max_files: MAX_CACHE_FILES,
        }
    }

    fn path(&self, url: &str) -> PathBuf {
        self.directory
            .join(format!("{:x}.img", Sha256::digest(url.as_bytes())))
    }

    fn load(&self, client: &Client, url: &str) -> Result<DynamicImage> {
        // Validate cached URLs too; file://, data:, credentials, etc. never load.
        http_url(url)?;
        let path = self.path(url);
        if let Ok(metadata) = fs::symlink_metadata(&path)
            && metadata.is_file()
            && metadata.len() <= MAX_IMAGE_BYTES
            && let Ok(file) = File::open(&path)
            && let Ok(bytes) = read_bytes(file)
            && let Ok(image) = decode(&bytes)
        {
            // Best-effort LRU access time; a read-only cache still works offline.
            let _ = File::open(&path).and_then(|file| file.set_modified(SystemTime::now()));
            return Ok(image);
        }
        let response = client
            .get(url)
            .timeout(std::time::Duration::from_secs(10))
            .send()?
            .error_for_status()?;
        ensure!(
            response
                .content_length()
                .is_none_or(|size| size <= MAX_IMAGE_BYTES),
            "Image exceeds the 8 MiB download limit"
        );
        let bytes = read_bytes(response)?;
        let image = decode(&bytes)
            .context("Unsupported or invalid image (PNG, JPEG, GIF and WebP supported)")?;
        // A full/unwritable cache must not prevent viewing a valid image.
        let _ = self.store(url, &bytes);
        Ok(image)
    }

    fn store(&self, url: &str, bytes: &[u8]) -> Result<()> {
        ensure!(
            bytes.len() as u64 <= self.max_bytes && bytes.len() as u64 <= MAX_IMAGE_BYTES,
            "Image exceeds cache limit"
        );
        fs::create_dir_all(&self.directory)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.directory.join(".lock"))?;
        fs2::FileExt::lock_exclusive(&lock)?;
        let path = self.path(url);
        let mut files = Vec::new();
        for entry in fs::read_dir(&self.directory)? {
            let entry = entry?;
            let metadata = fs::symlink_metadata(entry.path())?;
            if entry.path().extension().is_some_and(|ext| ext == "img") && metadata.is_file() {
                files.push((
                    metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                    metadata.len(),
                    entry.path(),
                ));
            }
        }
        files.sort_by_key(|(modified, _, _)| *modified);
        // Reserve room before writing, even when overwriting an invalid cached file.
        let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
        let mut count = files.len();
        for (_, size, old) in files {
            if total + bytes.len() as u64 <= self.max_bytes && count < self.max_files {
                break;
            }
            fs::remove_file(old)?;
            total -= size;
            count -= 1;
        }
        // The lock serializes writers across UI processes. One fixed temporary file
        // is reused after a crash; only complete downloads are atomically published.
        let temporary = self.directory.join("download.part");
        let result = (|| -> Result<()> {
            let mut file = File::create(&temporary)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            fs::rename(&temporary, path)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(temporary);
        }
        result
    }
}

fn read_bytes(reader: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader.take(MAX_IMAGE_BYTES + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() as u64 <= MAX_IMAGE_BYTES,
        "Image exceeds the 8 MiB download limit"
    );
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Result<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    ensure!(
        u64::from(width) * u64::from(height) <= MAX_PIXELS,
        "Image exceeds the 16 megapixel limit"
    );
    // Animated formats intentionally display only their first frame.
    Ok(DynamicImage::from_decoder(decoder)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, RgbaImage};
    use std::{
        io::Write,
        net::TcpListener,
        time::{Duration, Instant},
    };
    use tempfile::tempdir;

    fn png() -> Vec<u8> {
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])))
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    fn server(response: Vec<u8>) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/image", listener.local_addr().unwrap());
        let worker = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let _ = stream.read(&mut [0; 8192]);
            let _ = stream.write_all(&response);
        });
        (url, worker)
    }

    #[test]
    fn downloads_valid_images_and_reuses_them_offline() {
        let dir = tempdir().unwrap();
        let cache = Cache::new(dir.path().join("images"));
        let bytes = png();
        let (url, worker) = server(
            [
                format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", bytes.len()).into_bytes(),
                bytes,
            ]
            .concat(),
        );
        let client = web::client().unwrap();
        assert_eq!(cache.load(&client, &url).unwrap().width(), 4);
        worker.join().unwrap();
        assert_eq!(cache.load(&client, &url).unwrap().height(), 4);
        assert!(cache.path(&url).is_file());
        assert!(!cache.path(&url).to_string_lossy().contains("http:"));
    }

    #[test]
    fn corrupt_or_unwritable_cache_does_not_prevent_a_preview() {
        let dir = tempdir().unwrap();
        let client = web::client().unwrap();
        for writable in [true, false] {
            let cache = Cache::new(dir.path().join(if writable {
                "corrupt"
            } else {
                "not-a-directory"
            }));
            let bytes = png();
            let (url, worker) = server(
                [
                    format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", bytes.len())
                        .into_bytes(),
                    bytes,
                ]
                .concat(),
            );
            if writable {
                cache.store(&url, b"corrupt").unwrap();
            } else {
                fs::write(&cache.directory, b"a file cannot hold cached images").unwrap();
            }
            assert_eq!(cache.load(&client, &url).unwrap().width(), 4);
            worker.join().unwrap();
            if writable {
                assert!(decode(&fs::read(cache.path(&url)).unwrap()).is_ok());
            }
        }
    }

    #[test]
    fn rejects_unsafe_invalid_large_and_failed_responses() {
        let dir = tempdir().unwrap();
        let cache = Cache::new(dir.path().join("images"));
        let client = web::client().unwrap();
        for url in [
            "file:///etc/passwd",
            "data:image/png,abc",
            "https://user:secret@example.org/x",
        ] {
            assert!(cache.load(&client, url).is_err());
        }
        assert!(!cache.directory.exists());
        for response in [
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec(),
            format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n",
                MAX_IMAGE_BYTES + 1
            )
            .into_bytes(),
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n<html".to_vec(),
            b"HTTP/1.1 302 Found\r\nLocation: file:///etc/passwd\r\nContent-Length: 0\r\n\r\n"
                .to_vec(),
        ] {
            let (url, worker) = server(response);
            assert!(cache.load(&client, &url).is_err());
            assert!(!cache.path(&url).exists());
            worker.join().unwrap();
        }
        assert!(read_bytes(Cursor::new(vec![0; MAX_IMAGE_BYTES as usize + 1])).is_err());
        let mut large = Cursor::new(Vec::new());
        DynamicImage::new_luma8(8193, 1)
            .write_to(&mut large, ImageFormat::Png)
            .unwrap();
        assert!(decode(large.get_ref()).is_err());
    }

    #[test]
    fn cache_evicts_oldest_and_limits_both_bytes_and_file_count() {
        let dir = tempdir().unwrap();
        let cache = Cache {
            directory: dir.path().join("images"),
            max_bytes: 6,
            max_files: 2,
        };
        cache.store("one", b"123").unwrap();
        File::open(cache.path("one"))
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH)
            .unwrap();
        cache.store("two", b"456").unwrap();
        cache.store("three", b"789").unwrap();
        assert!(!cache.path("one").exists());
        assert!(cache.path("two").exists());
        assert!(cache.path("three").exists());
        assert!(cache.store("large", b"1234567").is_err());
    }

    #[test]
    fn disabled_gallery_never_starts_workers_and_stale_results_are_discarded() {
        let request = Request {
            url: "https://example.test/image".into(),
            width: 20,
            height: 10,
            top: 0,
            visible: 10,
        };
        let mut gallery = Gallery {
            desired: vec![request.clone()],
            ..Gallery::default()
        };
        assert!(!gallery.tick());
        assert!(gallery.worker.is_none());
        let (sender, receiver) = mpsc::channel();
        gallery.worker = Some((request, receiver));
        gallery.begin_frame();
        sender.send(Err("stale failure".into())).unwrap();
        gallery.tick();
        assert!(gallery.loaded.is_empty());
        assert!(gallery.worker.is_none());
    }

    #[test]
    fn returning_from_external_tools_invalidates_native_protocol_state() {
        let dir = tempdir().unwrap();
        let mut gallery = Gallery::enabled(dir.path().into(), Picker::halfblocks());
        let request = Request {
            url: "https://example.test/image.png".into(),
            width: 20,
            height: 10,
            top: 0,
            visible: 10,
        };
        gallery.desired.push(request.clone());
        gallery
            .loaded
            .push_back((request, Err("old encoding".into())));
        gallery.reset_terminal();
        assert!(gallery.is_enabled());
        assert!(
            gallery.desired.is_empty() && gallery.loaded.is_empty() && gallery.worker.is_none()
        );
    }

    #[test]
    fn image_metadata_survives_cache_restart_and_opening_the_reader() {
        let dir = tempdir().unwrap();
        let database = dir.path().join("cache.sqlite3");
        let source = "https://example.test/feed";
        let feed = web::parse(br#"<rss version="2.0"><channel><title>Images</title>
            <item><guid>picture</guid><description><![CDATA[<p>Text<img src="/photo.png" alt="A photo"/></p>]]></description></item>
            </channel></rss>"#, source, &url::Url::parse(source).unwrap()).unwrap();
        let expected = feed.entries[0].images.clone();
        let expected_spans = feed.entries[0].image_spans.clone();
        assert_eq!(expected_spans.len(), 1);
        let mut store = crate::store::Store::open(&database).unwrap();
        store.merge(&feed).unwrap();
        drop(store);
        let mut store = crate::store::Store::open(&database).unwrap();
        let subscriptions = crate::subscriptions::parse(source).unwrap();
        let mut app = crate::app::App::new(store.load(&subscriptions).unwrap());
        crate::apply_action(&mut app, crate::app::Action::Open, Some(&mut store)).unwrap();
        crate::apply_action(&mut app, crate::app::Action::Open, Some(&mut store)).unwrap();
        assert_eq!(app.selected_article().unwrap().images, expected);
        assert_eq!(app.selected_article().unwrap().image_spans, expected_spans);
    }

    fn settle(gallery: &mut Gallery) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            gallery.tick();
            if gallery
                .desired
                .iter()
                .all(|request| gallery.loaded.iter().any(|(key, _)| key == request))
            {
                assert!(gallery.loaded.iter().all(|(_, image)| image.is_ok()));
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("Image rendering did not finish");
    }

    #[test]
    fn default_reader_replaces_cached_photo_links_in_place() {
        let dir = tempdir().unwrap();
        let bytes = png();
        let (url, worker) = server(
            [
                format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", bytes.len()).into_bytes(),
                bytes,
            ]
            .concat(),
        );
        let url = format!("{url}.png");
        let source = "https://example.test/feed";
        let original = "https://example.test/article";
        let other = "https://example.test/context";
        let mut feed = web::parse(br#"<rss version="2.0"><channel><title>Photos</title><item><guid>one</guid><description>Cached article</description></item></channel></rss>"#,
            source, &url::Url::parse(source).unwrap()).unwrap();
        // Legacy social-feed photo links must work without refreshing the feed.
        feed.entries[0].url = original.into();
        feed.entries[0].body = format!("BEFORE PHOTO\n\n[photo] [{url}][2]\n\nAFTER PHOTO [3]");
        feed.entries[0].links = vec![original.into(), url.clone(), other.into()];
        let mut store = crate::store::Store::open(&dir.path().join("cache.sqlite3")).unwrap();
        store.merge(&feed).unwrap();
        let mut app = crate::app::App::new(
            store
                .load(&crate::subscriptions::parse(source).unwrap())
                .unwrap(),
        );
        let options = crate::cli::Options::parse(std::iter::empty()).unwrap();
        assert!(options.images && options.inline_images);
        let mut view = crate::ui::ViewState::default();
        view.inline_images = options.inline_images;
        view.images = Gallery::enabled(dir.path().join("images"), Picker::halfblocks());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 50)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app, &mut view))
            .unwrap();
        assert!(view.images.desired.is_empty());
        for _ in 0..2 {
            crate::apply_action(&mut app, crate::app::Action::Open, Some(&mut store)).unwrap();
        }
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app, &mut view))
            .unwrap();
        assert_eq!(view.images.desired.len(), 1);
        let scroll_limit = app.reader_max_scroll;
        settle(&mut view.images);
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app, &mut view))
            .unwrap();
        worker.join().unwrap();
        assert_eq!(app.reader_max_scroll, scroll_limit);
        let rows = terminal
            .backend()
            .buffer()
            .content
            .chunks(100)
            .collect::<Vec<_>>();
        let text_rows = rows
            .iter()
            .map(|row| row.iter().map(|cell| cell.symbol()).collect::<String>())
            .collect::<Vec<_>>();
        let photo = rows
            .iter()
            .position(|row| {
                row.iter()
                    .any(|cell| cell.bg == ratatui::style::Color::Rgb(255, 0, 0))
            })
            .unwrap();
        let before = text_rows
            .iter()
            .position(|row| row.contains("BEFORE PHOTO"))
            .unwrap();
        let after = text_rows
            .iter()
            .position(|row| row.contains("AFTER PHOTO [3]"))
            .unwrap();
        assert!(before < photo && photo < after);
        let output = text_rows.join("\n");
        assert!(!output.contains("[photo]") && !output.contains("[Image:"));
        assert!(!output.contains(&url));
        assert!(output.contains(&format!("[1]: {original}")));
        assert!(output.contains(&format!("[3]: {other}")));

        // Hiding the article schedules nothing; returning reuses the loaded
        // image immediately, even though the download server is now gone.
        app.update(crate::app::Action::Help);
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app, &mut view))
            .unwrap();
        view.images.tick();
        assert!(view.images.desired.is_empty());
        app.update(crate::app::Action::Back);
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app, &mut view))
            .unwrap();
        assert!(
            view.images
                .loaded
                .iter()
                .any(|(key, result)| key == &view.images.desired[0] && result.is_ok())
        );
        view.images.tick();
        assert!(view.images.worker.is_none());

        // Opting out preserves the original text/URL and never schedules a load.
        let disabled = crate::cli::Options::parse(["--no-images".into()]).unwrap();
        let mut text_view = crate::ui::ViewState::default();
        text_view.inline_images = disabled.inline_images;
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app, &mut text_view))
            .unwrap();
        let text = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect::<String>();
        assert!(text.contains("[photo]"));
        assert!(text.contains(&url));
        text_view.images.tick();
        assert!(text_view.images.desired.is_empty() && text_view.images.worker.is_none());
    }

    #[test]
    fn partial_images_are_cropped_not_squashed() {
        let dir = tempdir().unwrap();
        let mut pixels = RgbaImage::from_pixel(4, 8, image::Rgba([255, 0, 0, 255]));
        for y in 4..8 {
            for x in 0..4 {
                pixels.put_pixel(x, y, image::Rgba([0, 0, 255, 255]));
            }
        }
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(pixels)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        let url = "https://example.test/striped.png";
        Cache::new(dir.path().into())
            .store(url, bytes.get_ref())
            .unwrap();
        let mut gallery = Gallery::enabled(dir.path().into(), Picker::halfblocks());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(4, 2)).unwrap();
        terminal
            .draw(|frame| gallery.render_inline(frame, frame.area(), url, 4, 2))
            .unwrap();
        settle(&mut gallery);
        terminal
            .draw(|frame| gallery.render_inline(frame, frame.area(), url, 4, 2))
            .unwrap();
        let cells = &terminal.backend().buffer().content;
        assert!(
            cells
                .iter()
                .any(|cell| cell.bg == ratatui::style::Color::Rgb(0, 0, 255))
        );
        assert!(
            !cells
                .iter()
                .any(|cell| cell.bg == ratatui::style::Color::Rgb(255, 0, 0))
        );
    }

    #[test]
    fn scrolling_loaded_images_never_flashes_a_loading_placeholder() {
        let dir = tempdir().unwrap();
        let url = "https://example.test/scroll.png";
        let mut pixels = RgbaImage::from_pixel(4, 8, image::Rgba([255, 0, 0, 255]));
        for y in 4..8 {
            for x in 0..4 {
                pixels.put_pixel(x, y, image::Rgba([0, 0, 255, 255]));
            }
        }
        let mut bytes = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(pixels)
            .write_to(&mut bytes, ImageFormat::Png)
            .unwrap();
        Cache::new(dir.path().into())
            .store(url, bytes.get_ref())
            .unwrap();

        for kind in [
            ProtocolType::Halfblocks,
            ProtocolType::Kitty,
            ProtocolType::Sixel,
            ProtocolType::Iterm2,
        ] {
            let mut picker = Picker::halfblocks();
            picker.set_protocol_type(kind);
            let mut gallery = Gallery::enabled(dir.path().into(), picker);
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(4, 2)).unwrap();
            terminal
                .draw(|frame| gallery.render_inline(frame, frame.area(), url, 4, 0))
                .unwrap();
            settle(&mut gallery);
            for (step, top) in [2, 1, 0, 2, 0].into_iter().enumerate() {
                gallery.begin_frame();
                terminal
                    .draw(|frame| gallery.render_inline(frame, frame.area(), url, 4, top))
                    .unwrap();
                let cells = &terminal.backend().buffer().content;
                let text = cells.iter().map(|cell| cell.symbol()).collect::<String>();
                assert!(!text.contains("Loading"), "{kind:?}, top={top}");
                if kind == ProtocolType::Kitty {
                    // First paint is already clipped: the upload from hidden
                    // row zero must reach the first visible row, exactly once.
                    assert_eq!(text.contains("\x1b_G"), step == 0);
                }
                if (kind == ProtocolType::Halfblocks && top != 1)
                    || (step == 0 && kind != ProtocolType::Kitty)
                {
                    let color = if top == 0 {
                        ratatui::style::Color::Rgb(255, 0, 0)
                    } else {
                        ratatui::style::Color::Rgb(0, 0, 255)
                    };
                    assert!(
                        cells.iter().any(|cell| cell.bg == color),
                        "{kind:?}, top={top}"
                    );
                }
                // No settling between scroll events: reusable encodings must
                // not schedule another worker, and other protocols use preview
                // cells immediately while their native crop is encoded.
                gallery.tick();
                if matches!(kind, ProtocolType::Kitty | ProtocolType::Halfblocks) {
                    assert!(gallery.worker.is_none());
                    assert_eq!(gallery.loaded.len(), 1);
                }
            }
        }
    }

    #[test]
    fn completed_images_remain_cached_after_scrolling_out_of_view() {
        let dir = tempdir().unwrap();
        let url = "https://example.test/offscreen.png";
        Cache::new(dir.path().into()).store(url, &png()).unwrap();
        let mut gallery = Gallery::enabled(dir.path().into(), Picker::halfblocks());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(20, 10)).unwrap();
        terminal
            .draw(|frame| gallery.render(frame, frame.area(), url))
            .unwrap();
        gallery.tick();
        assert!(gallery.worker.is_some());
        gallery.begin_frame();
        let deadline = Instant::now() + Duration::from_secs(5);
        while gallery.worker.is_some() && Instant::now() < deadline {
            gallery.tick();
            thread::sleep(Duration::from_millis(5));
        }
        assert!(gallery.worker.is_none());
        assert_eq!(gallery.loaded.len(), 1);
        terminal
            .draw(|frame| gallery.render(frame, frame.area(), url))
            .unwrap();
        assert!(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .any(|cell| { cell.bg == ratatui::style::Color::Rgb(255, 0, 0) })
        );
        gallery.tick();
        assert!(gallery.worker.is_none());
    }

    #[test]
    fn article_loads_multiple_visible_images_automatically_and_preserves_text_order() {
        let dir = tempdir().unwrap();
        let red = png();
        let mut blue = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 255, 255])))
            .write_to(&mut blue, ImageFormat::Png)
            .unwrap();
        let response = |bytes: Vec<u8>| {
            [
                format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", bytes.len()).into_bytes(),
                bytes,
            ]
            .concat()
        };
        let (first, first_worker) = server(response(red));
        let (second, second_worker) = server(response(blue.into_inner()));
        let feed = web::parse(format!("<rss version='2.0'><channel><title>Images</title><item><guid>one</guid><description><![CDATA[<p>BEFORE FIRST</p><img src='{first}' alt='Red'/><p>BETWEEN PICTURES</p><img src='{second}' alt='Blue'/><p>AFTER SECOND</p>]]></description></item></channel></rss>").as_bytes(), "https://example.test/feed", &url::Url::parse("https://example.test/feed").unwrap()).unwrap();
        let mut app = crate::app::App::new(vec![feed]);
        app.update(crate::app::Action::Open);
        app.update(crate::app::Action::Open);
        let mut view = crate::ui::ViewState::default();
        view.images = Gallery::enabled(dir.path().into(), Picker::halfblocks());
        view.inline_images = true;
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(100, 80)).unwrap();
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app, &mut view))
            .unwrap();
        let limit = app.reader_max_scroll;
        assert_eq!(view.images.desired.len(), 2);
        settle(&mut view.images);
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app, &mut view))
            .unwrap();
        assert_eq!(app.reader_max_scroll, limit);
        let rows = terminal
            .backend()
            .buffer()
            .content
            .chunks(100)
            .collect::<Vec<_>>();
        let text_row = |text: &str| {
            rows.iter()
                .position(|row| {
                    row.iter()
                        .map(|cell| cell.symbol())
                        .collect::<String>()
                        .contains(text)
                })
                .unwrap()
        };
        let red = rows
            .iter()
            .position(|row| {
                row.iter()
                    .any(|cell| cell.bg == ratatui::style::Color::Rgb(255, 0, 0))
            })
            .unwrap();
        let blue = rows
            .iter()
            .position(|row| {
                row.iter()
                    .any(|cell| cell.bg == ratatui::style::Color::Rgb(0, 0, 255))
            })
            .unwrap();
        assert!(text_row("BEFORE FIRST") < red && red < text_row("BETWEEN PICTURES"));
        assert!(text_row("BETWEEN PICTURES") < blue && blue < text_row("AFTER SECOND"));
        first_worker.join().unwrap();
        second_worker.join().unwrap();
        // Help must not schedule hidden inline images.
        app.update(crate::app::Action::Help);
        terminal
            .draw(|frame| crate::ui::draw(frame, &mut app, &mut view))
            .unwrap();
        assert!(view.images.desired.is_empty());
    }

    #[test]
    fn native_graphics_emit_every_row_and_do_not_swallow_surrounding_text() {
        use ratatui::{buffer::Buffer, widgets::Widget};
        use ratatui_image::picker::ProtocolType;

        let dir = tempdir().unwrap();
        let url = "https://example.test/native.png";
        Cache::new(dir.path().into()).store(url, &png()).unwrap();
        let screen = Rect::new(0, 0, 32, 14);
        let preview = Rect::new(3, 3, 24, 8);
        for kind in [
            ProtocolType::Kitty,
            ProtocolType::Sixel,
            ProtocolType::Iterm2,
        ] {
            let mut picker = Picker::halfblocks();
            picker.set_protocol_type(kind);
            let mut gallery = Gallery::enabled(dir.path().into(), picker);
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(32, 14)).unwrap();
            terminal
                .draw(|frame| gallery.render(frame, preview, url))
                .unwrap();
            settle(&mut gallery);

            let mut previous = Buffer::empty(screen);
            Paragraph::new("OLD ARTICLE\n\nLinks:\n[1]: old URL").render(screen, &mut previous);
            // Capture the widget buffer, not just TestBackend's final cells: it is
            // the buffer diff that used to mistake escape payloads for wide text.
            for _ in 0..2 {
                let mut next = Buffer::empty(screen);
                terminal
                    .draw(|frame| {
                        gallery.begin_frame();
                        gallery.render(frame, preview, url);
                        frame
                            .render_widget(Paragraph::new("BACK TO TEXT"), Rect::new(3, 12, 24, 1));
                        next = frame.buffer_mut().clone();
                    })
                    .unwrap();
                let updates = previous.diff(&next);
                if kind == ProtocolType::Kitty {
                    for y in preview.top()..preview.bottom() {
                        assert!(
                            updates.iter().any(|(x, row, cell)| {
                                *x == preview.x && *row == y && cell.symbol().contains('\u{10eeee}')
                            }),
                            "Kitty image row {y} was lost in the buffer diff"
                        );
                    }
                } else {
                    assert!(updates.iter().any(|(x, y, cell)| {
                        *x == preview.x && *y == preview.y && cell.symbol().contains('\x1b')
                    }));
                }
                assert!(
                    updates
                        .iter()
                        .any(|(x, y, cell)| { *x == 3 && *y == 12 && cell.symbol() == "B" }),
                    "{kind:?} swallowed the footer"
                );
                // Returning to text must erase all graphics placeholders, including
                // cells marked skipped by the protocol, then allow reopening.
                let restored = Buffer::empty(screen);
                let cleared = next.diff(&restored);
                for y in preview.top()..preview.bottom() {
                    for x in preview.left()..preview.right() {
                        assert!(cleared.iter().any(|(col, row, _)| *col == x && *row == y));
                    }
                }
                previous = restored;
            }
        }
    }

    #[test]
    fn clipped_native_images_restore_the_cursor_before_adjacent_text() {
        use ratatui_image::picker::ProtocolType;

        let dir = tempdir().unwrap();
        let url = "https://example.test/narrow.png";
        Cache::new(dir.path().into()).store(url, &png()).unwrap();
        for kind in [
            ProtocolType::Kitty,
            ProtocolType::Sixel,
            ProtocolType::Iterm2,
        ] {
            let mut picker = Picker::halfblocks();
            picker.set_protocol_type(kind);
            let mut gallery = Gallery::enabled(dir.path().into(), picker);
            let mut terminal =
                ratatui::Terminal::new(ratatui::backend::TestBackend::new(8, 6)).unwrap();
            // A one-row slice exercises CSI 0B in Kitty's cursor dance;
            // a one-column image also makes the next write adjacent, so
            // Crossterm won't issue a cursor move of its own.
            let area = Rect::new(2, 4, 1, 1);
            terminal
                .draw(|frame| gallery.render_inline(frame, area, url, 4, 3))
                .unwrap();
            settle(&mut gallery);
            terminal
                .draw(|frame| {
                    gallery.begin_frame();
                    gallery.render_inline(frame, area, url, 4, 3);
                    frame.render_widget(Paragraph::new("TEXT"), Rect::new(3, 4, 4, 1));
                    let cell = &frame.buffer_mut()[(2, 4)];
                    assert!(cell.symbol().ends_with("\x1b[5;3H\x1b[C"), "{kind:?}");
                    assert_eq!(
                        cell.diff_option,
                        CellDiffOption::ForcedWidth(NonZeroU16::new(1).unwrap())
                    );
                })
                .unwrap();
            assert_eq!(terminal.backend().buffer()[(3, 4)].symbol(), "T");
        }
    }

    #[test]
    fn gallery_encodes_cached_image_on_worker_without_a_terminal() {
        let dir = tempdir().unwrap();
        let url = "https://example.test/cached";
        Cache::new(dir.path().into()).store(url, &png()).unwrap();
        let mut gallery = Gallery::enabled(dir.path().into(), Picker::halfblocks());
        gallery.desired = vec![Request {
            url: url.into(),
            width: 20,
            height: 10,
            top: 0,
            visible: 10,
        }];
        let deadline = Instant::now() + Duration::from_secs(5);
        while gallery.loaded.is_empty() && Instant::now() < deadline {
            gallery.tick();
            thread::sleep(Duration::from_millis(10));
        }
        assert!(gallery.loaded.back().unwrap().1.is_ok());
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(20, 10)).unwrap();
        terminal
            .draw(|frame| gallery.render(frame, frame.area(), url))
            .unwrap();
        assert!(
            terminal
                .backend()
                .buffer()
                .content
                .iter()
                .any(|cell| cell.bg == ratatui::style::Color::Rgb(255, 0, 0))
        );
        // Resizing requests a new encoding, never rendering the old-sized protocol.
        terminal.backend_mut().resize(10, 5);
        gallery.begin_frame();
        terminal
            .draw(|frame| gallery.render(frame, frame.area(), url))
            .unwrap();
        assert_eq!(gallery.desired.last().unwrap().width, 10);
        gallery.tick();
        assert!(gallery.worker.is_some());
        gallery.begin_frame();
        assert!(gallery.desired.is_empty());
    }
}
