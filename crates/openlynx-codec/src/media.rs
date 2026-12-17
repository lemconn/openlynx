//! Media envelope conversion only: no fetching, image decoding or transcoding.
use crate::CodecError;
use crate::ir::ImageUrl;
use base64::{Engine, engine::general_purpose::STANDARD};

pub(crate) enum ImageSource<'a> {
    Url(&'a str),
    Base64 { mime: &'a str, data: &'a str },
}

pub(crate) fn parse_image_source(url: &str) -> Result<ImageSource<'_>, CodecError> {
    let bad = || CodecError("unsupported or invalid image source/detail".into());
    if let Some(value) = url.strip_prefix("data:") {
        let (mime, data) = value.split_once(";base64,").ok_or_else(bad)?;
        if !matches!(
            mime,
            "image/png" | "image/jpeg" | "image/webp" | "image/gif"
        ) || data.is_empty()
        {
            return Err(bad());
        }
        STANDARD.decode(data).map_err(|_| bad())?;
        Ok(ImageSource::Base64 { mime, data })
    } else {
        let parsed = url::Url::parse(url).map_err(|_| bad())?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            return Err(bad());
        }
        Ok(ImageSource::Url(url))
    }
}

pub(crate) fn chat_image_source(image: &ImageUrl) -> Result<ImageSource<'_>, CodecError> {
    if image
        .detail
        .as_deref()
        .is_some_and(|d| !matches!(d, "auto" | "low" | "high" | "original"))
    {
        return Err(CodecError(
            "unsupported or invalid image source/detail".into(),
        ));
    }
    parse_image_source(&image.url)
}

pub(crate) fn require_default_image_detail(image: &ImageUrl) -> Result<(), CodecError> {
    if image.detail.as_deref().is_some_and(|d| d != "auto") {
        Err(CodecError(
            "image detail cannot be represented by this destination".into(),
        ))
    } else {
        Ok(())
    }
}
