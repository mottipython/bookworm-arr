//! The page, its script, style, font and art, all inside the binary, plus the response type.
use serde_json::Value;
use std::io::Read;

#[derive(Debug)]
pub struct Asset {
    pub path: &'static str,
    pub mime: &'static str,
    pub body: &'static [u8],
}

macro_rules! asset {
    ($path:literal, $mime:literal, $file:literal) => {
        Asset {
            path: $path,
            mime: $mime,
            body: include_bytes!(concat!("../web/", $file)),
        }
    };
}

pub const ASSETS: &[Asset] = &[
    asset!("/", "text/html; charset=utf-8", "index.html"),
    asset!("/app.js", "text/javascript; charset=utf-8", "app.js"),
    asset!("/style.css", "text/css; charset=utf-8", "style.css"),
    asset!("/fonts/comfortaa.otf", "font/otf", "fonts/Comfortaa-Bold.otf"),
    asset!("/art/mascot.svg", "image/svg+xml", "art/mascot.svg"),
    asset!("/art/hero.jpg", "image/jpeg", "art/hero.jpg"),
    asset!("/art/empty.webp", "image/webp", "art/empty.webp"),
    asset!("/art/busy-sprite.webp", "image/webp", "art/busy-sprite.webp"),
    asset!("/art/oops.webp", "image/webp", "art/oops.webp"),
];

pub fn asset(path: &str) -> Option<&'static Asset> {
    ASSETS.iter().find(|a| a.path == path)
}

/// What a handler answers; `main` adds the security headers on the way out.
pub struct Resp {
    pub status: u16,
    pub mime: &'static str,
    pub body: Vec<u8>,
    pub headers: Vec<(&'static str, String)>,
    /// Sent instead of `body`, read as it goes out: a reader and its length.
    pub stream: Option<(Box<dyn Read + Send>, u64)>,
}

impl Resp {
    pub fn json(status: u16, value: &Value) -> Self {
        Self {
            status,
            mime: "application/json",
            body: value.to_string().into_bytes(),
            headers: Vec::new(),
            stream: None,
        }
    }

    pub fn ok(value: Value) -> Self {
        Self::json(200, &value)
    }

    pub fn error(status: u16, message: impl Into<String>) -> Self {
        Self::json(status, &serde_json::json!({ "error": message.into() }))
    }

    pub fn bytes(mime: &'static str, body: Vec<u8>) -> Self {
        Self {
            status: 200,
            mime,
            body,
            headers: Vec::new(),
            stream: None,
        }
    }

    pub fn stream(status: u16, mime: &'static str, reader: Box<dyn Read + Send>, len: u64) -> Self {
        Self {
            status,
            stream: Some((reader, len)),
            ..Self::bytes(mime, Vec::new())
        }
    }

    pub fn download(mime: &'static str, name: &str, body: String) -> Self {
        Self::bytes(mime, body.into_bytes()).with("Content-Disposition", format!("attachment; filename=\"{name}\""))
    }

    pub fn with(mut self, name: &'static str, value: String) -> Self {
        self.headers.push((name, value));
        self
    }
}

/// Sent with every answer. No inline script or style anywhere, so the policy can be strict.
pub const SECURITY_HEADERS: [(&str, &str); 6] = [
    (
        "Content-Security-Policy",
        "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; \
         connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'",
    ),
    ("X-Content-Type-Options", "nosniff"),
    ("Referrer-Policy", "no-referrer"),
    ("X-Frame-Options", "DENY"),
    ("Cross-Origin-Opener-Policy", "same-origin"),
    ("Permissions-Policy", "camera=(), microphone=(), geolocation=()"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_has_no_inline_script_or_style() {
        let page = std::str::from_utf8(asset("/").unwrap().body).unwrap();
        assert!(!page.contains("<script>"), "scripts must come from app.js");
        assert!(!page.contains("<style"), "styles must come from style.css");
        assert!(!page.contains(" style="));
        assert!(!page.contains(" onclick="));
    }

    #[test]
    fn every_asset_has_a_body() {
        assert!(ASSETS.iter().all(|a| !a.body.is_empty()));
    }
}
