//! Bounded HTTPS metadata and cover fetches. Rulate book pages remain
//! canonical; direct cover URLs require public DNS, pinned IPv4 and raster MIME.
//! No redirects, proxies, cookies, credentials or unbounded bodies.
use axum::http::StatusCode;
use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{header, redirect, Client, Url};
use serde::Serialize;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;
use tokio::sync::SemaphorePermit;
use tor_ingest::services::book_metadata::{parse_rulate_cover, RulateBookRef, MAX_HTML_BYTES};
use tor_ingest::services::image_pipeline::MAX_SOURCE_BYTES;

const HOST: &str = "tl.rulate.ru";
const UPSTREAM: StatusCode = StatusCode::BAD_GATEWAY;

pub(super) async fn load(book: RulateBookRef) -> Result<(Client, String), StatusCode> {
    let client = client().await?;
    let page = load_card(&client, book).await?;
    Ok((client, page))
}

#[derive(Serialize)]
pub(super) struct CoverPreview {
    mime: &'static str,
    base64: String,
}

fn encode_preview(mime: &'static str, bytes: Vec<u8>) -> Result<CoverPreview, StatusCode> {
    let cleaned = tor_ingest::services::image_pipeline::prepare_cover_source(&bytes, mime)
        .map_err(|_| StatusCode::UNSUPPORTED_MEDIA_TYPE)?;
    let bytes = cleaned.as_deref().unwrap_or(&bytes);
    Ok(CoverPreview {
        mime,
        base64: STANDARD.encode(bytes),
    })
}

/// The URL comes only from the matching card's validated cover candidate.
/// Reuse its pinned HTTPS client and keep admission through bounded decoding.
pub(super) async fn preview_cover(
    client: &Client,
    url: &str,
    permit: SemaphorePermit<'static>,
) -> Result<CoverPreview, StatusCode> {
    let (mime, bytes) = request(client, url, Kind::Cover).await?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        encode_preview(mime, bytes)
    })
    .await
    .map_err(|_| UPSTREAM)?
}

pub(super) async fn load_cover(
    book: RulateBookRef,
    permit: SemaphorePermit<'static>,
) -> Result<(&'static str, Vec<u8>), StatusCode> {
    let client = client().await.inspect_err(|status| {
        tracing::warn!(book_url = %book.canonical_url(), %status, "Rulate cover connection setup failed");
    })?;
    let page = load_card(&client, book).await.inspect_err(|status| {
        tracing::warn!(book_url = %book.canonical_url(), %status, "Rulate cover book page fetch failed");
    })?;
    // The permit remains held even when a disconnected browser drops the
    // request during blocking parse. Reuse the same pinned client for the image.
    let (result, _permit) =
        tokio::task::spawn_blocking(move || (parse_rulate_cover(book, &page), permit))
            .await
            .map_err(|_| UPSTREAM)?;
    let url = result
        .map_err(|error| {
            tracing::warn!(book_url = %book.canonical_url(), ?error, "Rulate cover identity parse failed");
            UPSTREAM
        })?
        .ok_or_else(|| {
            tracing::warn!(book_url = %book.canonical_url(), "Rulate has no supported cover reference");
            StatusCode::NOT_FOUND
        })?;
    // The only URL source is the adapter's validated canonical /i/book/ path.
    request(&client, &url, Kind::Cover)
        .await
        .inspect_err(|status| {
            tracing::warn!(book_url = %book.canonical_url(), %status, "Rulate cover image fetch failed");
        })
}

pub(super) fn direct_cover_url(raw: &str) -> Result<Url, StatusCode> {
    let bad = StatusCode::BAD_REQUEST;
    if raw.len() > 2048
        || raw.chars().any(|c| c.is_whitespace() || c.is_control())
        || raw.contains('\\')
    {
        return Err(bad);
    }
    let url = Url::parse(raw).map_err(|_| bad)?;
    let host = url.host_str().ok_or(bad)?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() != Some(443)
        || url.fragment().is_some()
        || host.parse::<IpAddr>().is_ok()
        || host.contains(':')
        || !host.contains('.')
        || host.ends_with('.')
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
        || host == "pandaolate.ru"
        || host.ends_with(".pandaolate.ru")
    {
        return Err(bad);
    }
    Ok(url)
}

pub(super) async fn load_direct_cover(
    url: Url,
    _permit: SemaphorePermit<'static>,
) -> Result<(&'static str, Vec<u8>), StatusCode> {
    let host = url.host_str().ok_or(StatusCode::BAD_REQUEST)?;
    let client = client_for(host).await?;
    request(&client, url.as_str(), Kind::Cover).await
}

async fn client() -> Result<Client, StatusCode> {
    client_for(HOST).await
}

async fn client_for(host: &str) -> Result<Client, StatusCode> {
    let addresses =
        tokio::time::timeout(Duration::from_secs(3), tokio::net::lookup_host((host, 443)))
            .await
            .map_err(|_| UPSTREAM)?
            .map_err(|_| UPSTREAM)?;
    let address = select_address(addresses).ok_or(UPSTREAM)?;
    Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(redirect::Policy::none())
        .resolve(host, address)
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(8))
        .user_agent("Pandaolate-Metadata/1.0")
        .build()
        .map_err(|_| UPSTREAM)
}

async fn load_card(client: &Client, book: RulateBookRef) -> Result<String, StatusCode> {
    let (_, bytes) = request(client, &book.canonical_url(), Kind::Html).await?;
    String::from_utf8(bytes).map_err(|_| UPSTREAM)
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Html,
    Cover,
}

impl Kind {
    fn limit(self) -> usize {
        match self {
            Self::Html => MAX_HTML_BYTES,
            Self::Cover => MAX_SOURCE_BYTES,
        }
    }

    fn accept(self) -> &'static str {
        match self {
            Self::Html => "text/html",
            Self::Cover => "image/jpeg, image/png, image/webp",
        }
    }

    fn mime(self, value: &str) -> Option<&'static str> {
        let value = value.split(';').next()?.trim().to_ascii_lowercase();
        match (self, value.as_str()) {
            (Self::Html, "text/html") => Some("text/html"),
            (Self::Cover, "image/jpeg") => Some("image/jpeg"),
            (Self::Cover, "image/png") => Some("image/png"),
            (Self::Cover, "image/webp") => Some("image/webp"),
            _ => None,
        }
    }
}

async fn request(
    client: &Client,
    url: &str,
    kind: Kind,
) -> Result<(&'static str, Vec<u8>), StatusCode> {
    let mut response = client
        .get(url)
        .header(header::ACCEPT, kind.accept())
        .header(header::ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(|error| {
            tracing::warn!(
                ?kind,
                connect = error.is_connect(),
                timeout = error.is_timeout(),
                "Cover or metadata HTTP request failed"
            );
            UPSTREAM
        })?;
    if response.status() != StatusCode::OK {
        tracing::warn!(?kind, upstream_status = %response.status(), "Cover or metadata upstream HTTP response");
    }
    if response.status() == StatusCode::NOT_FOUND {
        return Err(StatusCode::NOT_FOUND);
    }
    if response.status() != StatusCode::OK
        || response
            .headers()
            .get(header::CONTENT_ENCODING)
            .is_some_and(|value| value.as_bytes() != b"identity")
        || response
            .content_length()
            .is_some_and(|length| length > kind.limit() as u64)
    {
        return Err(UPSTREAM);
    }
    let mime = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| kind.mime(value))
        .ok_or(UPSTREAM)?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| UPSTREAM)? {
        append(&mut bytes, &chunk, kind.limit())?;
    }
    if bytes.is_empty() {
        return Err(UPSTREAM);
    }
    Ok((mime, bytes))
}

fn append(bytes: &mut Vec<u8>, chunk: &[u8], limit: usize) -> Result<(), StatusCode> {
    if chunk.len() > limit.saturating_sub(bytes.len()) {
        return Err(UPSTREAM);
    }
    bytes.extend_from_slice(chunk);
    Ok(())
}

fn select_address(addresses: impl IntoIterator<Item = SocketAddr>) -> Option<SocketAddr> {
    // IPv4 only in this initial adapter. IPv6 is never contacted.
    // Reject the whole IPv4 DNS answer if any entry is non-public.
    let mut selected = None;
    for address in addresses {
        if let SocketAddr::V4(v4) = address {
            if v4.port() != 443 || !public_ipv4(*v4.ip()) {
                return None;
            }
            selected.get_or_insert(address);
        }
    }
    selected
}

fn public_ipv4(ip: Ipv4Addr) -> bool {
    !matches!(
        ip.octets(),
        [0 | 10 | 127 | 224..=255, ..]
            | [100, 64..=127, ..]
            | [169, 254, ..]
            | [172, 16..=31, ..]
            | [192, 0, 0 | 2, _]
            | [192, 88, 99, _]
            | [192, 168, ..]
            | [198, 18 | 19, ..]
            | [198, 51, 100, _]
            | [203, 0, 113, _]
            | [168, 63, 129, 16]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_cover_preview_requires_valid_raster_and_preserves_bytes() {
        let image = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            80,
            120,
            image::Rgb([30, 90, 160]),
        ));
        let mut output = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut output, image::ImageFormat::Png)
            .unwrap();
        let bytes = output.into_inner();
        let preview = encode_preview("image/png", bytes.clone()).unwrap();
        assert_eq!(preview.mime, "image/png");
        assert_eq!(STANDARD.decode(preview.base64).unwrap(), bytes);
        assert!(encode_preview("image/png", b"<svg/>".to_vec()).is_err());
        assert!(encode_preview("image/jpeg", bytes).is_err());
    }

    #[test]
    fn direct_cover_requires_public_https_domain_and_default_port() {
        let url = direct_cover_url("https://images.example.com/cover.jpg?size=large").unwrap();
        assert_eq!(url.host_str(), Some("images.example.com"));
        for raw in [
            "http://images.example.com/cover.jpg",
            "file:///etc/passwd",
            "https://127.0.0.1/cover.jpg",
            "https://2130706433/cover.jpg",
            "https://[::1]/cover.jpg",
            "https://169.254.169.254/cover.jpg",
            "https://localhost/cover.jpg",
            "https://host.local/cover.jpg",
            "https://images.example.com:8443/cover.jpg",
            "https://user:pass@images.example.com/cover.jpg",
            "https://images.example.com/cover.jpg#fragment",
            "https://pandaolate.ru/cover.jpg",
            "https://internal.pandaolate.ru/cover.jpg",
        ] {
            assert_eq!(
                direct_cover_url(raw).unwrap_err(),
                StatusCode::BAD_REQUEST,
                "{raw}"
            );
        }
    }

    #[test]
    fn rejects_non_public_ipv4_and_mixed_dns_answers() {
        let public: SocketAddr = "1.1.1.1:443".parse().unwrap();
        assert_eq!(select_address([public]), Some(public));
        for raw in [
            "0.0.0.0:443",
            "10.1.2.3:443",
            "100.100.100.200:443",
            "127.0.0.1:443",
            "169.254.169.254:443",
            "172.16.0.1:443",
            "192.168.1.1:443",
            "192.0.2.1:443",
            "198.18.0.1:443",
            "198.51.100.1:443",
            "203.0.113.1:443",
            "224.1.2.3:443",
            "255.255.255.255:443",
            "168.63.129.16:443",
            "1.1.1.1:80",
        ] {
            let blocked: SocketAddr = raw.parse().unwrap();
            assert_eq!(select_address([blocked]), None, "{raw}");
            assert_eq!(select_address([public, blocked]), None, "{raw}");
        }
        let v6: SocketAddr = "[::ffff:127.0.0.1]:443".parse().unwrap();
        assert_eq!(select_address([v6]), None);
        assert_eq!(select_address([v6, public]), Some(public));
    }

    #[test]
    fn cover_accepts_only_the_existing_raster_upload_types() {
        for mime in ["image/jpeg", "image/png", "image/webp"] {
            assert_eq!(Kind::Cover.mime(mime), Some(mime));
        }
        for mime in [
            "text/html",
            "image/svg+xml",
            "image/gif",
            "application/octet-stream",
        ] {
            assert_eq!(Kind::Cover.mime(mime), None);
        }
        assert_eq!(Kind::Html.mime("image/jpeg"), None);
        assert_eq!(Kind::Cover.limit(), MAX_SOURCE_BYTES);
        assert_eq!(Kind::Html.limit(), MAX_HTML_BYTES);
    }

    #[test]
    fn streaming_body_limit_is_checked_before_append() {
        let mut bytes = vec![0; MAX_HTML_BYTES - 2];
        assert_eq!(append(&mut bytes, &[1, 2], MAX_HTML_BYTES), Ok(()));
        assert_eq!(append(&mut bytes, &[3], MAX_HTML_BYTES), Err(UPSTREAM));
        assert_eq!(bytes.len(), MAX_HTML_BYTES);
    }
}
