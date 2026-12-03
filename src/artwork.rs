//! Fetch and resize a public image whose SHA-256 is in its listing URL.
use crate::listing_artwork::{ZAPSTORE_CDN, supports};
use anyhow::{Context, Result, ensure};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use sha2::{Digest, Sha256};
use std::{io::Cursor, time::Duration};

const MAX_BYTES: usize = 4 * 1024 * 1024;

pub async fn download(url: &str, edge: u32) -> Result<Vec<u8>> {
    ensure!((1..=1280).contains(&edge), "invalid artwork size");
    ensure!(
        supports(
            url,
            &[
                "https://cdn.iris.to/",
                "https://upload.iris.to/",
                ZAPSTORE_CDN
            ]
        ),
        "invalid artwork URL"
    );
    let hash = &url.rsplit('/').next().context("missing artwork digest")?[..64];
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut response = client.get(url).send().await?;
    if response.status().is_redirection() && url.starts_with(ZAPSTORE_CDN) {
        let destination = response.url().join(
            response
                .headers()
                .get(reqwest::header::LOCATION)
                .context("missing artwork redirect")?
                .to_str()?,
        )?;
        ensure!(
            destination.scheme() == "https"
                && destination.host_str() == Some("zsapk.b-cdn.net")
                && destination.port_or_known_default() == Some(443)
                && destination.username().is_empty()
                && destination.password().is_none(),
            "unapproved artwork redirect"
        );
        response = client.get(destination).send().await?;
    }
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "artwork is unavailable"
    );
    ensure!(
        response
            .content_length()
            .is_none_or(|size| size <= MAX_BYTES as u64),
        "artwork exceeds the download limit"
    );
    let mut input = Vec::new();
    let mut digest = Sha256::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            input.len() + chunk.len() <= MAX_BYTES,
            "artwork exceeds the download limit"
        );
        digest.update(&chunk);
        input.extend_from_slice(&chunk);
    }
    ensure!(
        hex::encode(digest.finalize()) == hash,
        "artwork digest mismatch"
    );
    resize(&input, edge)
}

fn resize(input: &[u8], edge: u32) -> Result<Vec<u8>> {
    let mut reader = ImageReader::new(Cursor::new(input)).with_guessed_format()?;
    ensure!(
        matches!(
            reader.format(),
            Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)
        ),
        "unsupported artwork format"
    );
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder()?;
    ensure!(
        decoder.total_bytes() <= 32 * 1024 * 1024,
        "artwork pixel data exceeds the limit"
    );
    let (width, height) = decoder.dimensions();
    let image = DynamicImage::from_decoder(decoder)?;
    let image = if width.max(height) > edge {
        image.thumbnail(edge, edge)
    } else {
        image
    };
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_artwork_formats_render_as_bounded_pngs() {
        let source = DynamicImage::new_rgb8(160, 80);
        for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::WebP] {
            let mut input = Cursor::new(Vec::new());
            source.write_to(&mut input, format).unwrap();
            let png = resize(&input.into_inner(), 96).unwrap();
            assert_eq!(image::guess_format(&png).unwrap(), ImageFormat::Png);
            let resized = image::load_from_memory(&png).unwrap();
            assert_eq!((resized.width(), resized.height()), (96, 48));
        }
        assert!(resize(b"<svg/>", 96).is_err());
    }
}
