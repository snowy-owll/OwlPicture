//! Reading pictures. Windows' own codecs (WIC) come first: they are fast,
//! already loaded by the system and extended from the Store (HEIC, AVIF,
//! JPEG XL, camera raw). The `image` crate covers what they do not know.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use image::ImageDecoder;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapDecoder,
    IWICBitmapFrameDecode, IWICImagingFactory, WICConvertBitmapSource,
    WICDecodeMetadataCacheOnDemand, WICRect,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::Interface;

use crate::animation::may_move;
use crate::lang::{fill, t};
use crate::meta::{self, Row};
use crate::render::{Level, Pyramid};
use crate::view::Turn;

/// Two gigabytes of pixels; a damaged header can ask for much more. The tests
/// read many such headers and get by with less.
const MAX_PIXELS: usize = if cfg!(test) { 1 << 24 } else { 1 << 29 };

/// Rows decoded between two looks at `Stop`: a few milliseconds of work even
/// in wide panoramas.
const STRIP: usize = 64;

/// Tells a thread that its picture is not needed any more.
#[derive(Debug, Clone, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn set(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn is_set(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub fn same(&self, other: &Stop) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Debug)]
pub struct Picture {
    pub pixels: Pyramid,
    /// How the file asks to be turned.
    pub turn: Turn,
    /// The file itself when there may be more frames in it.
    pub animation: Option<Arc<Vec<u8>>>,
}

/// What came of a file. The rows are there even when the picture is not.
#[derive(Debug)]
pub struct Loaded {
    pub path: PathBuf,
    /// The length of the file.
    pub bytes: Option<u64>,
    pub picture: Result<Picture, String>,
    pub rows: Vec<Row>,
}

/// Loads a file; `None` if it was stopped. COM must be initialized on the
/// calling thread.
pub fn load(path: &Path, stop: &Stop) -> Option<Loaded> {
    let failed = |bytes, why| {
        Some(Loaded {
            path: path.to_path_buf(),
            bytes,
            picture: Err(why),
            rows: meta::file_rows(path, None, ""),
        })
    };
    let data = match std::fs::read(path) {
        Ok(data) => data,
        Err(e) => return failed(None, fill(t().read_failed, &[&e])),
    };
    let bytes = data.len() as u64;
    // A library that stumbles over a damaged file is not to take the whole
    // program down.
    catch_unwind(AssertUnwindSafe(|| read(path, data, stop)))
        .unwrap_or_else(|_| failed(Some(bytes), fill(t().open_failed, &[&t().damaged])))
}

/// `load` for the contents of a file.
pub fn read(path: &Path, data: Vec<u8>, stop: &Stop) -> Option<Loaded> {
    let exif = meta::read_exif(&data);
    let decoded = decode(path, &data, stop);
    if stop.is_set() {
        return None;
    }
    let (mut picture, size, format) = match decoded {
        Ok((level, format)) => {
            let turn = match &exif {
                // Containers of this family have their own rotation, which
                // decoders apply; the EXIF tag only repeats it.
                Some(e) if !is_heif(&data) => Turn::from_exif(meta::orientation(e)),
                _ => Turn::default(),
            };
            let pixels = Pyramid::new(level);
            let size = turn.size(pixels.size());
            let picture = Picture {
                pixels,
                turn,
                animation: None,
            };
            (Ok(picture), Some(size), format)
        }
        Err(e) => (Err(e), None, String::new()),
    };
    let mut rows = meta::file_rows(path, size, &format);
    rows.extend(exif.iter().flat_map(meta::exif_rows));
    rows.extend(meta::png_rows(&data));
    let bytes = Some(data.len() as u64);
    if let Ok(p) = &mut picture
        && may_move(&data)
    {
        p.animation = Some(Arc::new(data));
    }
    Some(Loaded {
        path: path.to_path_buf(),
        bytes,
        picture,
        rows,
    })
}

fn is_heif(data: &[u8]) -> bool {
    data.get(4..8) == Some(b"ftyp")
}

fn decode(path: &Path, data: &[u8], stop: &Stop) -> Result<(Level, String), String> {
    // WIC gives the first frame of a GIF without the canvas it belongs on.
    if data.starts_with(b"GIF8")
        && let Some(Ok(r)) = decode_image(path, data)
    {
        return Ok(r);
    }
    // Windows' WebP extension takes longer to start than a small picture
    // takes to decode here; on large ones it catches up.
    if data.len() < 2_000_000
        && data.starts_with(b"RIFF")
        && data.get(8..12) == Some(b"WEBP")
        && let Some(Ok(r)) = decode_image(path, data)
    {
        return Ok(r);
    }
    if let Some(png) = icon_png(data)
        && let Ok((level, _)) = decode_wic(png, stop)
    {
        return Ok((level, "ICO".to_string()));
    }
    let wic = match decode_wic(data, stop) {
        Ok(r) => return Ok(r),
        Err(e) if stop.is_set() => return Err(e),
        Err(e) => e,
    };
    match decode_image(path, data) {
        Some(Ok(r)) => Ok(r),
        Some(Err(e)) => Err(fill(t().open_failed, &[&e])),
        None => Err(fill(t().open_failed, &[&wic])),
    }
}

/// The largest image of an icon file if it is a PNG inside. WIC takes only
/// some of those icons, but reads the PNG itself.
fn icon_png(data: &[u8]) -> Option<&[u8]> {
    let entries = data.strip_prefix(&[0, 0, 1, 0])?;
    let (count, entries) = entries.split_first_chunk::<2>()?;
    let count = usize::from(u16::from_le_bytes(*count));
    let number = |b: &[u8]| Some(u32::from_le_bytes(b.try_into().ok()?) as usize);
    // A side of 256 is written as 0; the depth decides between equal sizes.
    let side = |b: u8| if b == 0 { 256u32 } else { u32::from(b) };
    let entry = entries
        .as_chunks::<16>()
        .0
        .iter()
        .take(count)
        .max_by_key(|e| (side(e[0]) * side(e[1]), e[6]))?;
    let (len, start) = (number(&entry[8..12])?, number(&entry[12..16])?);
    let image = data.get(start..start.checked_add(len)?)?;
    image.starts_with(b"\x89PNG").then_some(image)
}

/// The number of pixels if so many can be read, with memory for `copies` of
/// them: running out of it later would end the program.
fn check_size(w: usize, h: usize, copies: usize) -> Result<usize, String> {
    match w.checked_mul(h) {
        Some(0) => Err(t().empty_picture.to_string()),
        Some(n) if n > MAX_PIXELS => Err(fill(t().huge_picture, &[&w, &h])),
        Some(n) if has_memory(n * copies) => Ok(n),
        Some(_) => Err(t().no_memory.to_string()),
        None => Err(fill(t().huge_picture, &[&w, &h])),
    }
}

/// Whether so many pixels can be had now. Memory that is not written to
/// costs next to nothing to ask for.
pub fn has_memory(pixels: usize) -> bool {
    let mut probe = Vec::<u32>::new();
    let given = probe.try_reserve_exact(pixels).is_ok();
    // Without this the compiler may leave the question out.
    std::hint::black_box(&probe);
    given
}

fn decode_wic(data: &[u8], stop: &Stop) -> Result<(Level, String), String> {
    let text = |e: windows::core::Error| match e.message() {
        m if m.is_empty() => fill(t().error_code, &[&format!("{:#010X}", e.code().0)]),
        m => m,
    };
    // SAFETY: COM is initialized by the caller; the interfaces are used on
    // this thread only and `data` is copied into the stream.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(text)?;
        let stream = SHCreateMemStream(Some(data)).ok_or(t().no_memory)?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .map_err(text)?;
        let frame = largest_frame(&decoder).map_err(text)?;
        let (w, h) = frame_size(&frame).map_err(text)?;
        let n = check_size(w as usize, h as usize, 2)?;
        let source =
            WICConvertBitmapSource(&GUID_WICPixelFormat32bppPBGRA, &frame).map_err(text)?;
        let mut px = vec![0u32; n];
        let stride = w as usize * 4;
        // A single call's buffer length must fit 32 bits.
        let rows = STRIP.min((1 << 30) / stride).max(1);
        for (i, part) in px.chunks_mut(rows * w as usize).enumerate() {
            if stop.is_set() {
                return Err(String::new());
            }
            let rect = WICRect {
                X: 0,
                Y: (i * rows) as i32,
                Width: w as i32,
                Height: (part.len() / w as usize) as i32,
            };
            let bytes =
                std::slice::from_raw_parts_mut(part.as_mut_ptr().cast::<u8>(), part.len() * 4);
            source
                .CopyPixels(&rect, stride as u32, bytes)
                .map_err(text)?;
        }
        let level = Level {
            w: w as usize,
            h: h as usize,
            px,
        };
        Ok((level, format_name(&decoder)))
    }
}

unsafe fn frame_size(frame: &IWICBitmapFrameDecode) -> windows::core::Result<(u32, u32)> {
    let (mut w, mut h) = (0, 0);
    // SAFETY: the pointers are to live integers.
    unsafe { frame.GetSize(&mut w, &mut h)? };
    Ok((w, h))
}

/// Icons hold one picture at several sizes. Other formats show the first
/// frame.
unsafe fn largest_frame(
    decoder: &IWICBitmapDecoder,
) -> windows::core::Result<IWICBitmapFrameDecode> {
    use windows::Win32::Graphics::Imaging::GUID_ContainerFormatIco;
    // SAFETY: plain calls on a live decoder.
    unsafe {
        let mut best = decoder.GetFrame(0)?;
        if decoder.GetContainerFormat()? == GUID_ContainerFormatIco {
            let mut area = frame_size(&best)?;
            for i in 1..decoder.GetFrameCount()? {
                let Ok(frame) = decoder.GetFrame(i) else {
                    continue;
                };
                let size = frame_size(&frame)?;
                if size > area {
                    (best, area) = (frame, size);
                }
            }
        }
        Ok(best)
    }
}

/// "JPEG", "PNG" and so on, from the codec's own name ("JPEG Decoder").
unsafe fn format_name(decoder: &IWICBitmapDecoder) -> String {
    let mut buffer = [0u16; 128];
    let mut len = 0;
    // SAFETY: the buffer's length is passed along with it.
    let ok = unsafe {
        decoder
            .GetDecoderInfo()
            .and_then(|i| i.cast::<windows::Win32::Graphics::Imaging::IWICComponentInfo>())
            .and_then(|i| i.GetFriendlyName(&mut buffer, &mut len))
    };
    if ok.is_err() {
        return String::new();
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let name = String::from_utf16_lossy(&buffer[..end]);
    name.trim_end_matches(" Decoder").to_string()
}

/// A picture of the `image` crate as the window draws it.
pub fn level_of(rgba: &image::RgbaImage) -> Level {
    let px = rgba
        .pixels()
        .map(|p| {
            let [r, g, b, a] = p.0.map(u32::from);
            let mul = |c: u32| (c * a + 127) / 255;
            (a << 24) | (mul(r) << 16) | (mul(g) << 8) | mul(b)
        })
        .collect();
    Level {
        w: rgba.width() as usize,
        h: rgba.height() as usize,
        px,
    }
}

/// `None` when this is not a format of the `image` crate either.
fn decode_image(path: &Path, data: &[u8]) -> Option<Result<(Level, String), String>> {
    let format = image::guess_format(data)
        .or_else(|_| image::ImageFormat::from_path(path))
        .ok()
        .filter(image::ImageFormat::reading_enabled)?;
    let read = || {
        let mut reader = image::ImageReader::with_format(std::io::Cursor::new(data), format);
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(MAX_PIXELS as u64 * 4);
        reader.limits(limits);
        let decoder = reader.into_decoder().map_err(|e| e.to_string())?;
        let (w, h) = decoder.dimensions();
        check_size(w as usize, h as usize, 3)?;
        let rgba = image::DynamicImage::from_decoder(decoder)
            .map_err(|e| e.to_string())?
            .into_rgba8();
        Ok((level_of(&rgba), format!("{format:?}").to_uppercase()))
    };
    Some(read())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    fn decode(path: &Path, data: &[u8]) -> Result<(Level, String), String> {
        super::decode(path, data, &Stop::default())
    }

    #[test]
    fn stopping() {
        com();
        let stop = Stop::default();
        assert!(super::decode(Path::new("a.bmp"), &bmp(), &stop).is_ok());
        stop.set();
        assert!(super::decode(Path::new("a.bmp"), &bmp(), &stop).is_err());
        let file = Path::new("assets/owlpicture.png");
        assert!(load(file, &stop).is_none());
        assert!(load(file, &Stop::default()).unwrap().picture.is_ok());
    }

    /// 2 x 1, 24 bits: red, blue.
    fn bmp() -> Vec<u8> {
        let mut b =
            b"BM\x3E\0\0\0\0\0\0\0\x36\0\0\0\x28\0\0\0\x02\0\0\0\x01\0\0\0\x01\0\x18\0".to_vec();
        b.resize(54, 0);
        b.extend([0, 0, 255, 255, 0, 0, 0, 0]);
        b
    }

    fn com() {
        // SAFETY: initialization may be repeated on a thread.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    }

    #[test]
    fn windows_codecs() {
        com();
        let (level, format) = decode(Path::new("wrong.jpg"), &bmp()).unwrap();
        assert_eq!((level.w, level.h), (2, 1));
        assert_eq!(level.px, [0xFFFF_0000, 0xFF00_00FF]);
        assert_eq!(format, "BMP");
    }

    #[test]
    fn other_formats() {
        com();
        let ppm = b"P6 1 1 255\n\x10\x20\x30";
        let (level, format) = decode(Path::new("a.ppm"), ppm).unwrap();
        assert_eq!(
            (level.px.as_slice(), format.as_str()),
            (&[0xFF10_2030][..], "PNM")
        );
        // TGA has no signature and is known by its extension only. One
        // half-transparent red pixel.
        let mut tga = vec![0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 32, 8];
        tga.extend([0, 0, 255, 128]);
        let (level, _) = decode(Path::new("a.tga"), &tga).unwrap();
        assert_eq!(level.px, [0x8080_0000]);
    }

    #[test]
    fn icons_with_png_inside() {
        let png = b"\x89PNG and so on";
        let entry = |w: u8, len: u32, start: u32| {
            let mut e = vec![w, w, 0, 0, 1, 0, 32, 0];
            e.extend(len.to_le_bytes());
            e.extend(start.to_le_bytes());
            e
        };
        let mut ico = vec![0, 0, 1, 0, 2, 0];
        ico.extend(entry(0, png.len() as u32, 38));
        ico.extend(entry(16, 4, 0));
        ico.extend(png);
        assert_eq!(icon_png(&ico), Some(&png[..]));
        for n in 0..ico.len() {
            assert_eq!(icon_png(&ico[..n]), None);
        }
        // The program's own icon.
        com();
        let own = include_bytes!("../assets/owlpicture.ico");
        let (level, format) = decode(Path::new("a.ico"), own).unwrap();
        assert_eq!((level.w, level.h, format.as_str()), (256, 256, "ICO"));
    }

    #[test]
    fn damaged_files_are_errors() {
        com();
        for (name, data) in [
            ("empty.png", &b""[..]),
            ("text.jpg", b"not a picture"),
            ("cut.png", b"\x89PNG\r\n\x1a\n\0\0\0\x0DIHDR"),
            ("none.xyz", b"?"),
        ] {
            assert!(decode(Path::new(name), data).is_err(), "{name}");
        }
        let mut huge = bmp();
        huge[18..26].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0x7F, 0xFF, 0xFF, 0xFF, 0x7F]);
        assert!(decode(Path::new("huge.bmp"), &huge).is_err());
        let missing = load(Path::new("no-such-file.png"), &Stop::default()).unwrap();
        assert!(missing.picture.is_err());
    }
}
