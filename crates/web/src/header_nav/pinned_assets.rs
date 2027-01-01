//! Shared, fail-closed CSP augmentation for exact, server-owned script hashes.
//! Never grant a script origin or alter other policy directives.
use axum::{http::HeaderValue, response::Response};

const CSP: &str = "content-security-policy";

pub(super) fn script_directive(hashes: &[&str]) -> String {
    format!(
        "script-src {}",
        hashes
            .iter()
            .map(|hash| format!("'{hash}'"))
            .collect::<Vec<_>>()
            .join(" ")
    )
}

// Only a strict script-free policy or an exact previously approved hash list
// may acquire additional pinned assets. Unknown policies stay untouched.
// Callers must supply integrity hashes computed from the actual served bytes.
pub(super) fn allow(response: &mut Response, prior: &[&str], extra: &[&str], needs_connect: bool) {
    if extra.is_empty() || response.headers().get_all(CSP).iter().count() != 1 {
        return;
    }
    let Some(policy) = response.headers().get(CSP).and_then(|v| v.to_str().ok()) else {
        return;
    };
    let mut script = None;
    let mut connect = None;
    for directive in policy.split(';').map(str::trim) {
        match directive.split_whitespace().next() {
            Some("script-src") if script.is_none() => script = Some(directive),
            Some("connect-src") if connect.is_none() => connect = Some(directive),
            Some("script-src" | "script-src-elem" | "script-src-attr" | "connect-src") => {
                return;
            }
            _ => {}
        }
    }
    let Some(script) = script else {
        return;
    };
    let base = script == "script-src 'none'" && connect.is_none();
    let known = !prior.is_empty()
        && script == script_directive(prior)
        && matches!(connect, None | Some("connect-src 'self'"));
    if !base && !known {
        return;
    }
    let mut hashes = if base { Vec::new() } else { prior.to_vec() };
    for hash in extra {
        if !hashes.contains(hash) {
            hashes.push(hash);
        }
    }
    let mut replacement = format!("{};", script_directive(&hashes));
    if needs_connect && connect.is_none() {
        replacement.push_str(" connect-src 'self';");
    }
    let needle = format!("{script};");
    if !policy.contains(&needle) {
        return;
    }
    let updated = policy.replacen(&needle, &replacement, 1);
    if let Ok(value) = HeaderValue::from_str(&updated) {
        response.headers_mut().insert(CSP, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::header;

    const A: &str = "sha256-AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    const B: &str = "sha256-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB=";
    const C: &str = "sha256-CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC=";

    #[test]
    fn presentation_and_network_assets_can_be_added_without_opening_script_origins() {
        let mut reply = crate::auth_cookies::private_response("page", &[]);
        let before = reply.headers()[CSP].to_str().unwrap().to_owned();
        allow(&mut reply, &[], &[A], false);
        assert_eq!(
            reply.headers()[CSP].to_str().unwrap(),
            before.replacen("script-src 'none';", &format!("script-src '{A}';"), 1)
        );
        allow(&mut reply, &[A], &[B, C], true);
        let expected = before.replacen(
            "script-src 'none';",
            &format!("script-src '{A}' '{B}' '{C}'; connect-src 'self';"),
            1,
        );
        assert_eq!(reply.headers()[CSP].to_str().unwrap(), expected);
        allow(&mut reply, &[A, B, C], &[B], true);
        assert_eq!(reply.headers()[CSP].to_str().unwrap(), expected);
        assert_eq!(reply.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(reply.headers()["x-frame-options"], "DENY");
    }

    #[test]
    fn unfamiliar_or_ambiguous_policies_remain_unchanged() {
        for original in [
            "default-src 'none'; script-src 'self';",
            "script-src 'none'; script-src 'none';",
            "script-src 'none'; script-src-elem 'self';",
            "script-src 'none'; script-src-attr 'unsafe-inline';",
            "script-src 'none'; connect-src https://outside.example;",
            "default-src 'none';",
            "script-src 'none'",
        ] {
            let mut reply = crate::auth_cookies::private_response("page", &[]);
            reply
                .headers_mut()
                .insert(CSP, HeaderValue::from_static(original));
            allow(&mut reply, &[], &[A], true);
            assert_eq!(reply.headers()[CSP].to_str().unwrap(), original);
        }
        let mut reply = crate::auth_cookies::private_response("page", &[]);
        reply
            .headers_mut()
            .append(CSP, HeaderValue::from_static("script-src 'none';"));
        let before = reply.headers().clone();
        allow(&mut reply, &[], &[A], true);
        assert_eq!(reply.headers(), &before);
    }
}
