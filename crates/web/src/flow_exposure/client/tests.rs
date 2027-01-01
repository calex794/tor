#[cfg(test)]
mod cases {
    use super::super::*;
    use axum::{middleware, routing::get, Extension, Router};
    use std::sync::{Arc, Mutex};
    use tor_contracts::exposure::{CardObservation, ObservationIssuer};
    use tower::ServiceExt;

    const SCRIPT: &str = "<script defer src=\"/assets/flow-observations.js\"></script>";
    const HTML: &str = "<html><body><h1>/assets/flow-observations.js</h1><article data-flow-proof=\"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\">Book</article></body></html>";

    struct TestIssuer;
    impl ObservationIssuer for TestIssuer {
        fn issue(&self, _: CardObservation) -> Option<String> {
            None
        }
    }

    async fn apply(response: Response) -> Response {
        let response = Arc::new(Mutex::new(Some(response)));
        let issuer: Arc<dyn ObservationIssuer> = Arc::new(TestIssuer);
        Router::new()
            .route(
                "/",
                get(move || {
                    let response = response.lock().unwrap().take().unwrap();
                    async move { response }
                }),
            )
            .layer(middleware::from_fn_with_state(
                None::<Runtime>,
                append_script,
            ))
            .layer(Extension(issuer))
            .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    fn response(body: Body) -> Response {
        Response::builder()
            .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
            .header(header::CACHE_CONTROL, "public, max-age=600")
            .header(header::ETAG, "\"shared-html\"")
            .body(body)
            .unwrap()
    }

    fn isolated(response: &Response) {
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert!(!response.headers().contains_key(header::ETAG));
    }

    #[tokio::test]
    async fn title_containing_asset_path_cannot_suppress_script_or_cache_isolation() {
        let mut input = response(Body::from(HTML));
        input.headers_mut().insert(
            header::CONTENT_LENGTH,
            HeaderValue::from_str(&HTML.len().to_string()).unwrap(),
        );
        let output = apply(input).await;
        isolated(&output);
        // Axum may regenerate the header after middleware, but never retain the
        // original shorter value that would truncate the inserted script/body.
        if let Some(length) = output.headers().get(header::CONTENT_LENGTH) {
            assert_eq!(
                length.to_str().unwrap().parse::<usize>().unwrap(),
                HTML.len() + SCRIPT.len()
            );
        }
        let bytes = to_bytes(output.into_body(), 4096).await.unwrap();
        let html = std::str::from_utf8(&bytes).unwrap();
        assert!(html.contains("<h1>/assets/flow-observations.js</h1>"));
        assert_eq!(html.matches(SCRIPT).count(), 1);
        assert_eq!(html, HTML.replace("</body>", &format!("{SCRIPT}</body>")));
    }

    #[tokio::test]
    async fn csp_directives_stay_separate_with_or_without_a_trailing_semicolon() {
        for policy in [
            "default-src 'none'; script-src 'none'; frame-ancestors 'none'",
            "default-src 'none'; script-src 'none'; frame-ancestors 'none';",
            "default-src 'none'; script-src 'none'; frame-ancestors 'none'; connect-src 'none'",
            "default-src 'none'; script-src 'self'; frame-ancestors 'none'; connect-src 'self';",
        ] {
            let mut input = response(Body::from(HTML));
            input.headers_mut().insert(
                "content-security-policy",
                HeaderValue::from_str(policy).unwrap(),
            );
            let output = apply(input).await;
            let actual = output.headers()["content-security-policy"]
                .to_str()
                .unwrap();
            let directives: Vec<_> = actual
                .split(';')
                .map(str::trim)
                .filter(|d| !d.is_empty())
                .collect();
            let script_policy = if policy.contains("script-src 'none'") {
                format!("script-src '{}'", observation_integrity())
            } else {
                "script-src 'self'".to_owned()
            };
            assert_eq!(
                directives,
                [
                    "default-src 'none'",
                    script_policy.as_str(),
                    "frame-ancestors 'none'",
                    "connect-src 'self'",
                ],
                "{policy}"
            );
            let bytes = to_bytes(output.into_body(), 4096).await.unwrap();
            let html = std::str::from_utf8(&bytes).unwrap();
            if policy.contains("script-src 'none'") {
                let flow = observation_integrity();
                assert!(html.contains(&format!(
                    "src=\"/assets/flow-observations.js?v={flow}\" integrity=\"{flow}\""
                )));
                assert!(!html.contains(SCRIPT));
            } else {
                assert!(html.contains(SCRIPT));
            }
        }
    }

    #[tokio::test]
    async fn strict_page_without_proof_keeps_no_script_policy_and_body() {
        let html = "<html><body><h1>Book</h1></body></html>";
        let policy = "default-src 'none'; script-src 'none'; frame-ancestors 'none';";
        let mut input = response(Body::from(html));
        input
            .headers_mut()
            .insert("content-security-policy", HeaderValue::from_static(policy));
        let output = apply(input).await;
        isolated(&output);
        assert_eq!(output.headers()["content-security-policy"], policy);
        let bytes = to_bytes(output.into_body(), 4096).await.unwrap();
        assert_eq!(bytes.as_ref(), html.as_bytes());
    }

    #[tokio::test]
    async fn guest_dialog_and_flow_scripts_are_both_pinned_without_general_script_access() {
        let auth = crate::header_nav::dialog_integrity();
        let flow = observation_integrity();
        let mut input = response(Body::from(HTML));
        let policy = format!(
            "default-src 'none'; script-src '{auth}'; connect-src 'self'; frame-ancestors 'none';"
        );
        input.headers_mut().insert(
            "content-security-policy",
            HeaderValue::from_str(&policy).unwrap(),
        );
        let output = apply(input).await;
        isolated(&output);
        assert_eq!(
            output.headers()["content-security-policy"].to_str().unwrap(),
            format!(
                "default-src 'none'; script-src '{auth}' '{flow}'; connect-src 'self'; frame-ancestors 'none';"
            )
        );
        let bytes = to_bytes(output.into_body(), 4096).await.unwrap();
        let html = std::str::from_utf8(&bytes).unwrap();
        assert!(html.contains(&format!(
            "src=\"/assets/flow-observations.js?v={flow}\" integrity=\"{flow}\""
        )));
        let foreign = "script-src 'sha256-foreign'; connect-src 'none';";
        assert!(observation_policy(foreign).contains("script-src 'sha256-foreign';"));
    }

    #[tokio::test]
    async fn global_shell_and_observation_preserve_exact_script_pins() {
        use crate::header_nav::global_ui::{preferences_integrity, support_integrity};
        let preferences = preferences_integrity();
        let support = support_integrity();
        let auth = crate::header_nav::dialog_integrity();
        let flow = observation_integrity();
        for prior in [String::new(), format!("'{auth}' ")] {
            let scripts = format!("script-src {prior}'{preferences}' '{support}'");
            let policy = format!(
                "default-src 'none'; {scripts}; connect-src 'self'; frame-ancestors 'none';"
            );
            let mut input = response(Body::from(HTML));
            input.headers_mut().insert(
                "content-security-policy",
                HeaderValue::from_str(&policy).unwrap(),
            );
            let output = apply(input).await;
            isolated(&output);
            assert_eq!(
                output.headers()["content-security-policy"]
                    .to_str()
                    .unwrap(),
                policy.replace(&scripts, &format!("{scripts} '{flow}'"))
            );
            let bytes = to_bytes(output.into_body(), 4096).await.unwrap();
            let html = std::str::from_utf8(&bytes).unwrap();
            assert!(html.contains(&format!(
                "src=\"/assets/flow-observations.js?v={flow}\" integrity=\"{flow}\""
            )));
            assert!(!html.contains(SCRIPT));
        }
        let foreign = format!("script-src '{preferences}' '{support}' 'sha256-foreign'");
        assert!(!pinned_directive(&foreign));
        assert!(!observation_policy(&foreign).contains(&format!("'{flow}'")));
    }

    #[tokio::test]
    async fn untransformed_html_remains_exact_and_cannot_cache_per_response_proofs() {
        let large = HTML.replace("Book", &"x".repeat(2 * 1024 * 1024));
        let fragment = HTML.replace("</body>", "");
        let invalid_utf8 = vec![0xff, 0xfe];
        for bytes in [large.into_bytes(), fragment.into_bytes(), invalid_utf8] {
            let output = apply(response(Body::from(bytes.clone()))).await;
            isolated(&output);
            let actual = to_bytes(output.into_body(), 3 * 1024 * 1024).await.unwrap();
            assert_eq!(actual.as_ref(), bytes, "fallback must not distort HTML");
        }
        let streaming = Body::from_stream(Body::from(HTML).into_data_stream());
        assert!(streaming.size_hint().exact().is_none());
        let output = apply(response(streaming)).await;
        isolated(&output);
        assert_eq!(
            to_bytes(output.into_body(), 4096).await.unwrap().as_ref(),
            HTML.as_bytes()
        );
    }

    #[tokio::test]
    async fn saved_reader_pins_the_exact_served_bundle_without_other_script_access() {
        let response = script(axum::extract::RawQuery(Some("reading=3".into()))).await;
        let js = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
        let hash = format!("sha256-{}", STANDARD.encode(Sha256::digest(js)));
        assert_eq!(hash, reading_integrity());
        assert_ne!(hash, observation_integrity());
        let policy = "default-src 'none'; script-src 'none'; frame-ancestors 'none'";
        assert_eq!(
            asset_policy(policy, &hash),
            format!(
                "default-src 'none'; script-src '{hash}'; frame-ancestors 'none'; connect-src 'self';"
            )
        );
    }

    #[tokio::test]
    async fn public_script_asset_keeps_its_cache_policy() {
        let output = apply(script(axum::extract::RawQuery(None)).await).await;
        assert_eq!(output.status(), StatusCode::OK);
        assert_eq!(
            output.headers()[header::CACHE_CONTROL],
            "public, max-age=300"
        );
    }
}
