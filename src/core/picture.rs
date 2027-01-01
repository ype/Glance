//! The dashboard as a picture, for screens that can't run the page: jailbroken
//! Kindles and Kobos, and e-paper boards (ESP32 + Waveshare and friends).
//!
//! `GET /image.png?width=758&height=1024` renders the real page in a headless
//! Chromium, then converts it for the device: greyscale (or 1, 2 or 4 bits,
//! dithered), rotated, as PNG or BMP. Each picture is cached until the page
//! (or its clock) changes, so devices can poll cheaply.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, bail};

/// How a device wants its picture.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Options {
    /// The device's framebuffer size, in pixels.
    pub width: u32,
    pub height: u32,
    /// Clockwise degrees to turn the page, for a screen mounted sideways:
    /// 0, 90, 180 or 270. With 90/270 the page is drawn landscape.
    pub rotate: u32,
    /// 1, 2, 4 or 8 bits of grey, or 24 for full colour.
    pub bits: u8,
    pub format: Format,
    /// Swap black and white (some e-paper drivers want 1 = white).
    pub invert: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Png,
    Bmp,
}

impl Options {
    pub fn check(&self) -> anyhow::Result<()> {
        if !(64..=4096).contains(&self.width) || !(64..=4096).contains(&self.height) {
            bail!("width and height must be between 64 and 4096");
        }
        if ![0, 90, 180, 270].contains(&self.rotate) {
            bail!("rotate must be 0, 90, 180 or 270");
        }
        let ok = match self.format {
            Format::Png => [1, 2, 4, 8, 24].contains(&self.bits),
            Format::Bmp => [1, 4, 8, 24].contains(&self.bits),
        };
        if !ok {
            bail!("bits must be 1, 2, 4, 8 or 24 (BMP: 1, 4, 8 or 24)");
        }
        Ok(())
    }

    /// The size the page is drawn at, before turning.
    pub fn page_size(&self) -> (u32, u32) {
        if self.rotate % 180 == 90 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        }
    }
}

// ---------------------------------------------------------------------------
// Finding and running a browser.

const CANDIDATES: &[&str] = &[
    "chrome-headless-shell",
    "chromium",
    "chromium-browser",
    "google-chrome",
    "google-chrome-stable",
    "microsoft-edge",
];

/// The browser to render with: `GLANCE_BROWSER`, else the first of the usual
/// Chromium names on PATH.
pub fn find_browser() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("GLANCE_BROWSER") {
        let p = PathBuf::from(p);
        return p.is_file().then_some(p);
    }
    let path = std::env::var_os("PATH")?;
    CANDIDATES
        .iter()
        .flat_map(|name| std::env::split_paths(&path).map(move |d| d.join(name)))
        .find(|p| p.is_file())
}

/// Screenshot `url` at `w`×`h` CSS pixels; returns the PNG.
pub async fn screenshot(browser: &Path, url: &str, w: u32, h: u32) -> anyhow::Result<Vec<u8>> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "glance-shot-{}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&dir)?;
    let out = dir.join("page.png");
    let shell = browser
        .file_name()
        .is_some_and(|n| n.to_string_lossy().contains("headless-shell"));
    let mut cmd = tokio::process::Command::new(browser);
    if !shell {
        cmd.arg("--headless=new");
    }
    cmd.args([
        // Only ever loads our own page on 127.0.0.1; the sandbox needs
        // privileges that containers and root services often lack.
        "--no-sandbox",
        "--disable-gpu",
        "--disable-extensions",
        "--no-first-run",
        "--hide-scrollbars",
        "--force-device-scale-factor=1",
        "--virtual-time-budget=2500",
    ])
    .arg(format!("--user-data-dir={}", dir.join("profile").display()))
    .arg(format!("--window-size={w},{h}"))
    .arg(format!("--screenshot={}", out.display()))
    .arg(url)
    .stdout(std::process::Stdio::null())
    .stderr(std::process::Stdio::null())
    .kill_on_drop(true);
    let result = async {
        let status = tokio::time::timeout(Duration::from_secs(45), cmd.status())
            .await
            .context("the browser took too long")??;
        let png = std::fs::read(&out)
            .with_context(|| format!("the browser made no picture (exit status {status})"))?;
        anyhow::Ok(png)
    }
    .await;
    let _ = std::fs::remove_dir_all(&dir);
    result
}

// ---------------------------------------------------------------------------
// Converting for the device.

/// An image as RGB bytes.
struct Rgb {
    w: u32,
    h: u32,
    px: Vec<u8>,
}

fn decode(png_bytes: &[u8]) -> anyhow::Result<Rgb> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(png_bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info()?;
    let mut buf = vec![0; reader.output_buffer_size().context("picture too large")?];
    let info = reader.next_frame(&mut buf)?;
    let buf = &buf[..info.buffer_size()];
    let px = match info.color_type {
        png::ColorType::Rgb => buf.to_vec(),
        png::ColorType::Rgba => buf
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect(),
        png::ColorType::Grayscale => buf.iter().flat_map(|&g| [g, g, g]).collect(),
        png::ColorType::GrayscaleAlpha => buf
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0]])
            .collect(),
        png::ColorType::Indexed => bail!("unexpected palette picture"),
    };
    Ok(Rgb {
        w: info.width,
        h: info.height,
        px,
    })
}

/// Turn clockwise by 90°, 180° or 270°.
fn rotate(img: Rgb, deg: u32) -> Rgb {
    if deg == 0 {
        return img;
    }
    let (w, h) = (img.w as usize, img.h as usize);
    let (nw, nh) = if deg == 180 { (w, h) } else { (h, w) };
    let mut px = vec![0u8; w * h * 3];
    for y in 0..h {
        for x in 0..w {
            let (nx, ny) = match deg {
                90 => (h - 1 - y, x),
                180 => (w - 1 - x, h - 1 - y),
                _ => (y, w - 1 - x),
            };
            let (s, d) = ((y * w + x) * 3, (ny * nw + nx) * 3);
            px[d..d + 3].copy_from_slice(&img.px[s..s + 3]);
        }
    }
    Rgb {
        w: nw as u32,
        h: nh as u32,
        px,
    }
}

/// Grey levels 0..=2^bits-1, Floyd–Steinberg dithered below 8 bits so
/// greys and anti-aliased text survive on 1-bit e-paper.
fn to_grey(img: &Rgb, bits: u8, invert: bool) -> Vec<u8> {
    let (w, h) = (img.w as usize, img.h as usize);
    let mut lum: Vec<f32> = img
        .px
        .as_chunks::<3>()
        .0
        .iter()
        .map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32)
        .collect();
    let max = ((1u32 << bits) - 1) as f32;
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            let old = lum[i].clamp(0.0, 255.0);
            let level = (old / 255.0 * max).round();
            out[i] = level as u8;
            if bits < 8 {
                let err = old - level / max * 255.0;
                let mut spread = |dx: isize, dy: usize, f: f32| {
                    let nx = x as isize + dx;
                    if nx >= 0 && (nx as usize) < w && y + dy < h {
                        lum[(y + dy) * w + nx as usize] += err * f;
                    }
                };
                spread(1, 0, 7.0 / 16.0);
                spread(-1, 1, 3.0 / 16.0);
                spread(0, 1, 5.0 / 16.0);
                spread(1, 1, 1.0 / 16.0);
            }
        }
    }
    if invert {
        for v in &mut out {
            *v = max as u8 - *v;
        }
    }
    out
}

/// Pack rows of small values MSB-first, each row starting on a byte.
fn pack(levels: &[u8], w: usize, bits: u8, row_align: usize) -> Vec<u8> {
    let row_bytes = (w * bits as usize).div_ceil(8).div_ceil(row_align) * row_align;
    let mut out = Vec::with_capacity(row_bytes * levels.len() / w.max(1));
    for row in levels.chunks_exact(w) {
        let mut bytes = vec![0u8; row_bytes];
        for (x, &v) in row.iter().enumerate() {
            let bit = x * bits as usize;
            bytes[bit / 8] |= v << (8 - bits as usize - bit % 8);
        }
        out.extend_from_slice(&bytes);
    }
    out
}

fn encode_png(
    w: u32,
    h: u32,
    color: png::ColorType,
    bits: u8,
    data: &[u8],
) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(color);
        enc.set_depth(png::BitDepth::from_u8(bits).context("bit depth")?);
        let mut writer = enc.write_header()?;
        writer.write_image_data(data)?;
    }
    Ok(out)
}

/// Uncompressed BMP: bottom-up rows padded to 4 bytes, with a grey palette
/// below 24 bits. Microcontroller libraries read these directly.
fn encode_bmp(w: u32, h: u32, bits: u8, rows_top_down: Vec<Vec<u8>>) -> Vec<u8> {
    let palette_len = if bits == 24 { 0 } else { 1usize << bits };
    let row_len = rows_top_down.first().map_or(0, Vec::len);
    let data_len = row_len * h as usize;
    let offset = 14 + 40 + palette_len * 4;
    let mut b = Vec::with_capacity(offset + data_len);
    b.extend_from_slice(b"BM");
    b.extend_from_slice(&((offset + data_len) as u32).to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&(offset as u32).to_le_bytes());
    b.extend_from_slice(&40u32.to_le_bytes());
    b.extend_from_slice(&(w as i32).to_le_bytes());
    b.extend_from_slice(&(h as i32).to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&(bits as u16).to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes()); // no compression
    b.extend_from_slice(&(data_len as u32).to_le_bytes());
    b.extend_from_slice(&2835u32.to_le_bytes()); // 72 dpi
    b.extend_from_slice(&2835u32.to_le_bytes());
    b.extend_from_slice(&(palette_len as u32).to_le_bytes());
    b.extend_from_slice(&0u32.to_le_bytes());
    for i in 0..palette_len {
        let g = (i * 255 / (palette_len - 1)) as u8;
        b.extend_from_slice(&[g, g, g, 0]);
    }
    for row in rows_top_down.iter().rev() {
        b.extend_from_slice(row);
    }
    b
}

/// Convert a screenshot for the device.
pub fn convert(screenshot_png: &[u8], o: &Options) -> anyhow::Result<Vec<u8>> {
    let img = rotate(decode(screenshot_png)?, o.rotate);
    let (w, h) = (img.w, img.h);
    if o.bits == 24 {
        return match o.format {
            Format::Png => encode_png(w, h, png::ColorType::Rgb, 8, &img.px),
            Format::Bmp => {
                let pad = (w as usize * 3).div_ceil(4) * 4;
                let rows = img
                    .px
                    .chunks_exact(w as usize * 3)
                    .map(|r| {
                        let mut row: Vec<u8> = r
                            .as_chunks::<3>()
                            .0
                            .iter()
                            .flat_map(|p| [p[2], p[1], p[0]])
                            .collect();
                        row.resize(pad, 0);
                        row
                    })
                    .collect();
                Ok(encode_bmp(w, h, 24, rows))
            }
        };
    }
    let levels = to_grey(&img, o.bits, o.invert);
    match o.format {
        Format::Png => {
            let data = if o.bits == 8 {
                levels
            } else {
                pack(&levels, w as usize, o.bits, 1)
            };
            encode_png(w, h, png::ColorType::Grayscale, o.bits, &data)
        }
        Format::Bmp => {
            let packed = pack(&levels, w as usize, o.bits, 4);
            let row = packed.len() / h as usize;
            Ok(encode_bmp(
                w,
                h,
                o.bits,
                packed.chunks_exact(row).map(<[u8]>::to_vec).collect(),
            ))
        }
    }
}

// ---------------------------------------------------------------------------
// Cache: the last few pictures, keyed by what's in them.

type Key = (Options, String, String);
type Cache = Mutex<VecDeque<(Key, Vec<u8>)>>;

fn cache() -> &'static Cache {
    static C: OnceLock<Cache> = OnceLock::new();
    C.get_or_init(|| Mutex::new(VecDeque::new()))
}

/// One render at a time: a Pi shouldn't start five browsers at once.
pub fn render_lock() -> &'static tokio::sync::Mutex<()> {
    static L: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    L.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// `version` is the page's data version; `minute` its clock, since a
/// picture can't tick.
pub fn cached(o: &Options, version: &str, minute: &str) -> Option<Vec<u8>> {
    let key = (o.clone(), version.to_string(), minute.to_string());
    cache()
        .lock()
        .unwrap()
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v.clone())
}

pub fn remember(o: &Options, version: &str, minute: &str, bytes: Vec<u8>) {
    let mut c = cache().lock().unwrap();
    c.push_front(((o.clone(), version.to_string(), minute.to_string()), bytes));
    c.truncate(8);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 4×2: black, white, mid-grey, red / white, black, white, black.
    fn sample() -> Vec<u8> {
        let px: Vec<u8> = [
            [0, 0, 0],
            [255, 255, 255],
            [128, 128, 128],
            [255, 0, 0],
            [255, 255, 255],
            [0, 0, 0],
            [255, 255, 255],
            [0, 0, 0],
        ]
        .concat();
        encode_png(4, 2, png::ColorType::Rgb, 8, &px).unwrap()
    }

    fn opts(bits: u8, format: Format, rotate: u32) -> Options {
        Options {
            width: 4,
            height: 2,
            rotate,
            bits,
            format,
            invert: false,
        }
    }

    #[test]
    fn grey_png_round_trips() {
        let out = convert(&sample(), &opts(8, Format::Png, 0)).unwrap();
        let img = decode(&out).unwrap();
        assert_eq!((img.w, img.h), (4, 2));
        let g: Vec<u8> = img.px.chunks(3).map(|p| p[0]).collect();
        assert_eq!(&g[..3], &[0, 255, 128]);
        assert_eq!(g[3], 76); // red's luminance
    }

    #[test]
    fn one_bit_png_is_packed_and_readable() {
        let out = convert(&sample(), &opts(1, Format::Png, 0)).unwrap();
        let mut dec = png::Decoder::new(std::io::Cursor::new(&out[..]));
        dec.set_transformations(png::Transformations::IDENTITY);
        let r = dec.read_info().unwrap();
        assert_eq!(r.info().bit_depth, png::BitDepth::One);
        let img = decode(&out).unwrap();
        let g: Vec<u8> = img.px.chunks(3).map(|p| p[0]).collect();
        assert!(g.iter().all(|&v| v == 0 || v == 255));
        assert_eq!((g[0], g[1]), (0, 255));
    }

    #[test]
    fn rotation_turns_clockwise() {
        let out = convert(&sample(), &opts(8, Format::Png, 90)).unwrap();
        let img = decode(&out).unwrap();
        assert_eq!((img.w, img.h), (2, 4));
        // Clockwise: the old bottom-left (white) is now top-left; old top-left (black) top-right.
        assert_eq!((img.px[0], img.px[3]), (255, 0));
        let back = rotate(rotate(rotate(img, 90), 90), 90);
        assert_eq!(back.w, 4);
    }

    #[test]
    fn bmp_headers_and_padding() {
        let out = convert(&sample(), &opts(1, Format::Bmp, 0)).unwrap();
        assert_eq!(&out[..2], b"BM");
        assert_eq!(
            u32::from_le_bytes(out[2..6].try_into().unwrap()) as usize,
            out.len()
        );
        assert_eq!(u16::from_le_bytes(out[28..30].try_into().unwrap()), 1);
        // 2-entry palette, then 2 rows of 4 bytes (4 px → 1 byte, padded).
        assert_eq!(out.len(), 14 + 40 + 8 + 8);
        let bottom_row = out[62]; // rows are bottom-up: white, black, white, black
        assert_eq!(bottom_row & 0xF0, 0b1010_0000);
        let inverted = convert(
            &sample(),
            &Options {
                invert: true,
                ..opts(1, Format::Bmp, 0)
            },
        )
        .unwrap();
        assert_eq!(inverted[62] & 0xF0, 0b0101_0000);
    }

    #[test]
    fn options_are_checked() {
        assert!(opts(8, Format::Png, 0).check().is_err()); // too small
        let ok = Options {
            width: 800,
            height: 480,
            rotate: 90,
            bits: 1,
            format: Format::Bmp,
            invert: false,
        };
        assert!(ok.check().is_ok());
        assert_eq!(ok.page_size(), (480, 800));
        assert!(
            Options {
                bits: 2,
                ..ok.clone()
            }
            .check()
            .is_err()
        );
        assert!(Options { rotate: 45, ..ok }.check().is_err());
    }
}
