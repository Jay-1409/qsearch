use std::{
    fs::{self, File, Metadata},
    io::{self, BufReader, Seek},
    path::{Component, Path},
};

use anyhow::{Context, Result, ensure};
use cap_std::fs::Dir;
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, Rgb, RgbImage, RgbaImage,
    codecs::jpeg::JpegEncoder, imageops::FilterType, metadata::Orientation,
};

const MAX_PIXELS: u64 = 64_000_000;

pub fn media_type(path: &Path) -> Option<&'static str> {
    Some(
        match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" | "jfif" => "image/jpeg",
            "png" => "image/png",
            "webp" => "image/webp",
            "avif" => "image/avif",
            "gif" => "image/gif",
            "tif" | "tiff" => "image/tiff",
            _ => return None,
        },
    )
}

pub fn missing(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

#[cfg(unix)]
fn stamp(metadata: &Metadata) -> String {
    use std::os::unix::fs::MetadataExt;

    let ns = |seconds, nanos| i128::from(seconds) * 1_000_000_000 + i128::from(nanos);
    format!(
        "{}:{}:{}",
        metadata.len(),
        ns(metadata.mtime(), metadata.mtime_nsec()),
        ns(metadata.ctime(), metadata.ctime_nsec())
    )
}

#[cfg(windows)]
fn stamp(file: &File, metadata: &Metadata) -> io::Result<String> {
    use std::{
        mem::{MaybeUninit, size_of},
        os::windows::io::AsRawHandle,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_BASIC_INFO, FileBasicInfo, GetFileInformationByHandleEx,
    };

    let mut info = MaybeUninit::<FILE_BASIC_INFO>::uninit();
    // FileBasicInfo fills a FILE_BASIC_INFO for this live handle on success.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileBasicInfo,
            info.as_mut_ptr().cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    let info = unsafe { info.assume_init() };
    let ns = |ticks| (i128::from(ticks) - 116_444_736_000_000_000) * 100;
    Ok(format!(
        "{}:{}:{}",
        metadata.len(),
        ns(info.LastWriteTime),
        ns(info.ChangeTime)
    ))
}

pub fn stamp_file(file: &File) -> io::Result<Option<String>> {
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Ok(None);
    }
    #[cfg(unix)]
    let value = stamp(&metadata);
    #[cfg(windows)]
    let value = stamp(file, &metadata)?;
    Ok(Some(value))
}

pub fn stamp_path(path: &Path) -> io::Result<Option<String>> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_file() {
        return Ok(None);
    }
    #[cfg(unix)]
    return Ok(Some(stamp(&metadata)));
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
        };
        let file = fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)?;
        stamp_file(&file)
    }
}

pub fn open_image(dir: &Dir, root: &Path, relative: &Path) -> io::Result<File> {
    if !relative
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err(io::ErrorKind::NotFound.into());
    }
    let path = root.join(relative);
    if fs::canonicalize(&path)? != path || !fs::symlink_metadata(path)?.is_file() {
        return Err(io::ErrorKind::NotFound.into());
    }
    // Resolve against the directory handle in case a path component changes after validation.
    Ok(dir.open(relative)?.into_std())
}

pub fn prepare(file: &File, path: &Path, width: u32, height: u32) -> Result<DynamicImage> {
    let mut reader = ImageReader::new(BufReader::new(file));
    if let Ok(format) = ImageFormat::from_path(path) {
        reader.set_format(format);
    }
    let reader = reader.with_guessed_format()?;
    let format = reader.format();
    let image = if format == Some(ImageFormat::Avif) {
        let options = heifer::Options::new()
            .with_max_pixels(MAX_PIXELS)
            .with_max_threads(1)
            .with_fallback_to_coded_color(true);
        let decoded = heifer::decode_reader_srgb_rgba8(reader.into_inner(), &options)?;
        let rgba = RgbaImage::from_raw(decoded.width, decoded.height, decoded.data)
            .context("Invalid AVIF pixel data.")?;
        DynamicImage::ImageRgba8(rgba)
    } else if let Some(image) = read_ycbcr_tiff(file, format)? {
        image
    } else {
        let mut input = reader.into_inner();
        input.rewind()?;
        let mut reader = ImageReader::new(input);
        if let Some(format) = format {
            reader.set_format(format);
        }
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_PIXELS as u32);
        limits.max_image_height = Some(MAX_PIXELS as u32);
        limits.max_alloc = Some(512 * 1024 * 1024);
        reader.limits(limits);
        let mut decoder = reader.into_decoder()?;
        let (w, h) = decoder.dimensions();
        ensure!(
            u64::from(w) * u64::from(h) <= MAX_PIXELS,
            "Image exceeds 64 million pixels."
        );
        let orientation = decoder.orientation()?;
        // shortcut: use the first frame/page, extend if searches need text from later frames.
        let mut image = DynamicImage::from_decoder(decoder)?;
        image.apply_orientation(orientation);
        image
    };
    let image = if image.width() > width || image.height() > height {
        image.resize(width, height, FilterType::Lanczos3)
    } else {
        image
    };
    if !image.color().has_alpha() {
        return Ok(image);
    }
    let rgba = image.into_rgba8();
    Ok(DynamicImage::ImageRgb8(RgbImage::from_fn(
        rgba.width(),
        rgba.height(),
        |x, y| {
            let [r, g, b, alpha] = rgba.get_pixel(x, y).0;
            let alpha = u32::from(alpha);
            Rgb([r, g, b].map(|channel| {
                ((u32::from(channel) * alpha + 255 * (255 - alpha) + 127) / 255) as u8
            }))
        },
    )))
}

fn read_ycbcr_tiff(file: &File, format: Option<ImageFormat>) -> Result<Option<DynamicImage>> {
    use tiff::{
        ColorType,
        decoder::{Decoder, DecodingResult},
        tags::Tag,
    };

    if format != Some(ImageFormat::Tiff) {
        return Ok(None);
    }
    let mut input = BufReader::new(file);
    input.rewind()?;
    let mut decoder = Decoder::new(input)?;
    if decoder.colortype()? != ColorType::YCbCr(8) {
        return Ok(None);
    }
    let (w, h) = decoder.dimensions()?;
    ensure!(
        u64::from(w) * u64::from(h) <= MAX_PIXELS,
        "Image exceeds 64 million pixels."
    );
    let orientation = decoder
        .get_tag_unsigned(Tag::Orientation)
        .ok()
        .and_then(Orientation::from_exif);
    let DecodingResult::U8(samples) = decoder.read_image()? else {
        anyhow::bail!("Invalid YCbCr TIFF data.");
    };
    let mut pixels = RgbImage::from_raw(w, h, samples).context("Invalid YCbCr TIFF dimensions.")?;
    for pixel in pixels.pixels_mut() {
        let [y, cb, cr] = pixel.0.map(f32::from);
        let (cb, cr) = (cb - 128.0, cr - 128.0);
        pixel.0 = [
            y + 1.402 * cr,
            y - 0.344_136 * cb - 0.714_136 * cr,
            y + 1.772 * cb,
        ]
        .map(|channel| channel.round().clamp(0.0, 255.0) as u8);
    }
    let mut image = DynamicImage::ImageRgb8(pixels);
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    Ok(Some(image))
}

pub fn preview(file: &File, path: &Path) -> Result<Vec<u8>> {
    let image = prepare(file, path, 560, 420)?;
    let mut jpeg = Vec::new();
    JpegEncoder::new_with_quality(&mut jpeg, 76).encode_image(&image)?;
    Ok(jpeg)
}
