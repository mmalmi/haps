//! Fetch and resize signed listing artwork or proxied publisher avatars.
use crate::listing_artwork::{ZAPSTORE_CDN, supports};
use crate::profile::https_url;
use anyhow::{Context, Result, ensure};
use hashtree_core::{Cid, EncryptionMode, decrypt_object, encrypt_object, sha256};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage};
use sha2::{Digest, Sha256};
use std::{io::Cursor, time::Duration};

const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_AVATAR_BYTES: usize = 512 * 1024;
const DEFAULT_IMGPROXY_URL: &str = "https://imgproxy.iris.to";
const DEFAULT_IMGPROXY_KEY: &str =
    "f66233cb160ea07078ff28099bfa3e3e654bc10aa4a745e12176c433d79b8996";
const DEFAULT_IMGPROXY_SALT: &str =
    "5e608e60945dcd2a787e8465d76ba34149894765061d39287609fb9d776caa0c";

const MAX_ARTWORK: usize = 2 * 1024 * 1024;

fn encrypted_cid(url: &str) -> Option<Cid> {
    if !url.starts_with("htree://nhash1") || url.len() > 140 {
        return None;
    }
    let cid = crate::event_catalog::decode_root(url).ok()?;
    if cid.key?.mode() == EncryptionMode::RndV1 || crate::event_catalog::root_url(&cid).ok()? != url
    {
        return None;
    }
    Some(cid)
}

pub(crate) fn accepts(url: &str) -> bool {
    encrypted_cid(url).is_some()
        || supports(
            url,
            &[
                "https://cdn.iris.to/",
                "https://upload.iris.to/",
                ZAPSTORE_CDN,
            ],
        )
}

/// Upload one reviewed raster object. Only the encrypted bytes go to Blossom.
/// A public listing includes the key, so anyone can read its artwork.
pub async fn upload(path: &std::path::Path, server: &str) -> Result<String> {
    use std::{io::Read, process::Command};
    let origin = reqwest::Url::parse(server)?;
    ensure!(
        origin.scheme() == "https"
            && origin.username().is_empty()
            && origin.password().is_none()
            && origin.path() == "/"
            && origin.query().is_none()
            && origin.fragment().is_none(),
        "expected an HTTPS upload origin"
    );
    let file = std::fs::File::open(path)?;
    ensure!(file.metadata()?.is_file(), "expected a regular image file");
    let mut input = Vec::new();
    file.take(MAX_ARTWORK as u64 + 1).read_to_end(&mut input)?;
    ensure!(input.len() <= MAX_ARTWORK, "artwork exceeds 2 MiB");
    resize(&input, 1)?;
    let (ciphertext, key) = encrypt_object(&input, EncryptionMode::ChkV1)?;
    let cid = Cid::encrypted(sha256(&ciphertext), key);
    let hash = crate::event_catalog::root_hash(&cid)?;
    let helper = crate::helpers::find("htree").context("install htree to upload artwork")?;
    let staging = tempfile::tempdir()?;
    let snapshot = staging.path().join("artwork");
    std::fs::write(&snapshot, &input)?;
    let command = || {
        let mut cmd = Command::new(&helper);
        cmd.arg("--data-dir").arg(staging.path().join("data"));
        cmd
    };
    let added = command()
        .args(["add", "--local", "--chunk-size", &MAX_ARTWORK.to_string()])
        .arg(snapshot)
        .output()?;
    ensure!(
        added.status.success(),
        "htree could not stage artwork: {}",
        String::from_utf8_lossy(&added.stderr)
    );
    // Push only the exact encrypted object calculated above, even if the helper's defaults differ.
    let pushed = command()
        .args(["push", &hash, "--server", origin.as_str()])
        .output()?;
    ensure!(
        pushed.status.success(),
        "htree could not upload artwork: {}",
        String::from_utf8_lossy(&pushed.stderr)
    );
    let url = crate::event_catalog::root_url(&cid)?;
    ensure!(read(&url).await? == input, "artwork CDN readback differs");
    Ok(url)
}

pub async fn download(url: &str, edge: u32) -> Result<Vec<u8>> {
    ensure!((1..=1280).contains(&edge), "invalid artwork size");
    resize(&read(url).await?, edge)
}

async fn read(url: &str) -> Result<Vec<u8>> {
    ensure!(accepts(url), "invalid artwork URL");
    let (url, hash, key) = if let Some(cid) = encrypted_cid(url) {
        let hash = hex::encode(cid.hash);
        (format!("https://cdn.iris.to/{hash}.bin"), hash, cid.key)
    } else {
        (
            url.to_owned(),
            url.rsplit('/').next().context("missing artwork digest")?[..64].to_owned(),
            None,
        )
    };
    let limit = if key.is_some() {
        MAX_ARTWORK + 16
    } else {
        MAX_BYTES
    };
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut response = client.get(&url).send().await?;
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
    let bytes = crate::store::bounded_body(response, limit).await?;
    ensure!(
        hex::encode(sha256(&bytes)) == hash,
        "artwork digest mismatch"
    );
    match key {
        Some(key) => Ok(decrypt_object(&bytes, &key)?),
        None => Ok(bytes),
    }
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

fn base64url(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        out.push(TABLE[b0 >> 2] as char);
        out.push(TABLE[((b0 & 3) << 4) | (b1 >> 4)] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((b1 & 15) << 2) | (b2 >> 6)] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[b2 & 63] as char);
        }
    }
    out
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        let digest = Sha256::digest(key);
        block[..32].copy_from_slice(&digest);
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= block[i];
        opad[i] ^= block[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_hash = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

pub fn imgproxy_avatar_url(url: &str, edge: u32) -> Result<String> {
    ensure!((1..=256).contains(&edge), "invalid avatar size");
    ensure!(https_url(url), "invalid avatar URL");
    let key = hex::decode(DEFAULT_IMGPROXY_KEY)?;
    let salt = hex::decode(DEFAULT_IMGPROXY_SALT)?;
    let encoded = base64url(url.as_bytes());
    let path = format!("/rs:fill:{edge}:{edge}/dpr:1/{encoded}.png");
    let mut payload = Vec::with_capacity(salt.len() + path.len());
    payload.extend_from_slice(&salt);
    payload.extend_from_slice(path.as_bytes());
    let signature = base64url(&hmac_sha256(&key, &payload));
    Ok(format!("{DEFAULT_IMGPROXY_URL}/{signature}{path}"))
}

pub async fn download_avatar(url: &str, edge: u32) -> Result<Vec<u8>> {
    let proxied = imgproxy_avatar_url(url, edge)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(8))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    let mut response = client.get(&proxied).send().await?;
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "avatar is unavailable"
    );
    ensure!(
        response
            .content_length()
            .is_none_or(|size| size <= MAX_AVATAR_BYTES as u64),
        "avatar exceeds the download limit"
    );
    let mut input = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            input.len() + chunk.len() <= MAX_AVATAR_BYTES,
            "avatar exceeds the download limit"
        );
        input.extend_from_slice(&chunk);
    }
    circle_crop_png(&input, edge)
}

fn circle_crop_png(input: &[u8], edge: u32) -> Result<Vec<u8>> {
    let mut reader = ImageReader::new(Cursor::new(input)).with_guessed_format()?;
    ensure!(
        matches!(
            reader.format(),
            Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)
        ),
        "unsupported avatar format"
    );
    let mut limits = Limits::default();
    limits.max_image_width = Some(1024);
    limits.max_image_height = Some(1024);
    limits.max_alloc = Some(16 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder()?;
    ensure!(
        decoder.total_bytes() <= 8 * 1024 * 1024,
        "avatar pixel data exceeds the limit"
    );
    let image = DynamicImage::from_decoder(decoder)?;
    let cropped = image.resize_to_fill(edge, edge, image::imageops::FilterType::Triangle);
    let mut rgba: RgbaImage = cropped.to_rgba8();
    let center = edge as f32 / 2.0;
    let radius = center;
    for (x, y, pixel) in rgba.enumerate_pixels_mut() {
        let dx = (x as f32 + 0.5) - center;
        let dy = (y as f32 + 0.5) - center;
        let dist = (dx * dx + dy * dy).sqrt();
        let coverage = (radius - dist).clamp(0.0, 1.0);
        pixel[3] = ((pixel[3] as f32) * coverage).round() as u8;
    }
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(rgba).write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_canonical_single_object_chk_urls_are_accepted() -> Result<()> {
        for mode in [
            EncryptionMode::LegacyChk,
            EncryptionMode::ChkV1,
            EncryptionMode::RndV1,
        ] {
            let (bytes, key) = encrypt_object(b"test", mode)?;
            let cid = Cid::encrypted(sha256(&bytes), key);
            let url = crate::event_catalog::root_url(&cid)?;
            assert_eq!(accepts(&url), mode != EncryptionMode::RndV1);
            for extra in ["/cover", "?host=example.com", "#x", " "] {
                assert!(!accepts(&format!("{url}{extra}")));
            }
            assert!(!accepts(&crate::event_catalog::root_url(&Cid {
                key: None,
                ..cid
            })?));
        }
        Ok(())
    }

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

    #[test]
    fn avatar_imgproxy_signing_and_circular_mask_work() {
        let signed = imgproxy_avatar_url("https://blossom.primal.net/avatar.jpg", 64).unwrap();
        assert!(signed.starts_with("https://imgproxy.iris.to/"));
        assert!(signed.contains("/rs:fill:64:64/dpr:1/"));
        assert!(signed.ends_with(".png"));
        assert!(imgproxy_avatar_url("http://insecure.example/a.png", 64).is_err());
        assert!(imgproxy_avatar_url("https://blossom.primal.net/a.png", 512).is_err());

        let source = DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            120,
            80,
            image::Rgba([20, 140, 220, 255]),
        ));
        let mut input = Cursor::new(Vec::new());
        source.write_to(&mut input, ImageFormat::Png).unwrap();
        let png = circle_crop_png(&input.into_inner(), 48).unwrap();
        let decoded = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!((decoded.width(), decoded.height()), (48, 48));
        assert_eq!(decoded.get_pixel(0, 0)[3], 0);
        assert_eq!(decoded.get_pixel(24, 24)[3], 255);
    }
}
