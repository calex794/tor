//! One canonical HTTPS Rulate book URL; no redirects, proxy, cookies,
//! arbitrary hosts, chapter requests or unbounded bodies.
use axum::http::StatusCode;
use reqwest::{header, redirect, Client};
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;
use tor_ingest::services::book_metadata::{RulateBookRef, MAX_HTML_BYTES};

const HOST: &str = "tl.rulate.ru";
const UPSTREAM: StatusCode = StatusCode::BAD_GATEWAY;

pub(super) async fn load(book: RulateBookRef) -> Result<String, StatusCode> {
    let addresses =
        tokio::time::timeout(Duration::from_secs(3), tokio::net::lookup_host((HOST, 443)))
            .await
            .map_err(|_| UPSTREAM)?
            .map_err(|_| UPSTREAM)?;
    let address = select_address(addresses).ok_or(UPSTREAM)?;
    // Pin exactly the checked IPv4 address, retaining TLS verification.
    let client = Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(redirect::Policy::none())
        .resolve(HOST, address)
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(8))
        .user_agent("Pandaolate-Metadata/1.0")
        .build()
        .map_err(|_| UPSTREAM)?;
    let mut response = client
        .get(book.canonical_url())
        .header(header::ACCEPT, "text/html")
        .header(header::ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(|_| UPSTREAM)?;
    if response.status() == StatusCode::NOT_FOUND {
        return Err(StatusCode::NOT_FOUND);
    }
    if response.status() != StatusCode::OK
        || response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(';').next())
            .map(str::trim)
            .is_none_or(|value| !value.eq_ignore_ascii_case("text/html"))
        || response
            .headers()
            .get(header::CONTENT_ENCODING)
            .is_some_and(|value| value.as_bytes() != b"identity")
        || response
            .content_length()
            .is_some_and(|length| length > MAX_HTML_BYTES as u64)
    {
        return Err(UPSTREAM);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| UPSTREAM)? {
        append(&mut bytes, &chunk)?;
    }
    String::from_utf8(bytes).map_err(|_| UPSTREAM)
}

fn append(bytes: &mut Vec<u8>, chunk: &[u8]) -> Result<(), StatusCode> {
    if chunk.len() > MAX_HTML_BYTES.saturating_sub(bytes.len()) {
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
    fn streaming_body_limit_is_checked_before_append() {
        let mut bytes = vec![0; MAX_HTML_BYTES - 2];
        assert_eq!(append(&mut bytes, &[1, 2]), Ok(()));
        assert_eq!(append(&mut bytes, &[3]), Err(UPSTREAM));
        assert_eq!(bytes.len(), MAX_HTML_BYTES);
    }
}
