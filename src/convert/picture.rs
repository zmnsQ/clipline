use image::{
    DynamicImage, GenericImageView, ImageDecoder, ImageEncoder, ImageFormat, ImageReader,
    codecs::{
        bmp::BmpEncoder,
        jpeg::JpegEncoder,
        png::{PngDecoder, PngEncoder},
        tiff::TiffEncoder,
        webp::{WebPDecoder, WebPEncoder},
    },
};
use std::{
    fs::File,
    io::{BufReader, BufWriter, Write},
    path::Path,
};

fn encode(
    img: &DynamicImage,
    profile: Option<Vec<u8>>,
    mut encoder: impl ImageEncoder,
) -> Result<(), String> {
    if let Some(icc) = profile {
        encoder
            .set_icc_profile(icc)
            .map_err(|_| "目标无法保留色彩配置，请选 PNG 或 TIFF")?;
    }
    img.write_with_encoder(encoder)
        .map_err(|_| "图片编码失败，请检查剩余空间或更换格式".into())
}

pub(super) fn write(src: &Path, out: &Path, target: &str) -> Result<bool, String> {
    let bad = "无法读取图片";
    let read = || File::open(src).map(BufReader::new).map_err(|_| bad);
    let reader = ImageReader::new(read()?)
        .with_guessed_format()
        .map_err(|_| bad)?;
    let animated = match reader.format() {
        Some(ImageFormat::Tiff) => tiff::decoder::Decoder::new(read()?)
            .map_err(|_| bad)?
            .more_images(),
        Some(ImageFormat::Png) => PngDecoder::new(read()?)
            .and_then(|d| d.is_apng())
            .map_err(|_| bad)?,
        Some(ImageFormat::WebP) => WebPDecoder::new(read()?).map_err(|_| bad)?.has_animation(),
        _ => false,
    };
    if animated {
        return Err("动画或多页图片不能只保留第一帧".into());
    }
    let mut decoder = reader.into_decoder().map_err(|_| bad)?;
    let orientation = decoder.orientation().map_err(|_| bad)?;
    let icc = decoder.icc_profile().map_err(|_| bad)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|_| bad)?;
    image.apply_orientation(orientation);
    let color = image.color();
    let bits = color.bits_per_pixel() / u16::from(color.channel_count());
    if bits > 16 || (bits > 8 && !matches!(target, "PNG" | "TIFF")) {
        return Err("目标位深不足，请选 PNG 或 TIFF".into());
    }
    if matches!(target, "JPG" | "BMP")
        && color.has_alpha()
        && image.pixels().any(|(_, _, pixel)| pixel.0[3] < 255)
    {
        return Err("图片含透明像素，请选 PNG、WebP 或 TIFF".into());
    }
    let mut file = BufWriter::new(File::create_new(out).map_err(|_| "无法写入图片")?);
    match target {
        "PNG" => encode(&image, icc, PngEncoder::new(&mut file)),
        "JPG" => encode(&image, icc, JpegEncoder::new_with_quality(&mut file, 98)),
        "TIFF" => encode(&image, icc, TiffEncoder::new(&mut file)),
        "WebP" => encode(&image, icc, WebPEncoder::new_lossless(&mut file)),
        "BMP" => encode(&image, icc, BmpEncoder::new(&mut file)),
        _ => Err("不支持的图片格式".into()),
    }?;
    file.flush().map_err(|_| "写入失败，请检查剩余空间")?;
    Ok(target == "JPG")
}
