//! FLOW-07 read-only indexing observations. No indexing submission API.
use super::*;
use crate::domain::seo_urls::ChapterUrl;

const GOOGLE_INSPECTION: &str =
    "https://searchconsole.googleapis.com/v1/urlInspection/index:inspect";

fn google_verdict(value: &Value, inspected: &str) -> Result<InspectionVerdict, E> {
    let result = value
        .get("inspectionResult")
        .and_then(Value::as_object)
        .ok_or(E::InvalidResponse)?;
    let Some(status) = result.get("indexStatusResult") else {
        return Ok(InspectionVerdict::Unknown);
    };
    if !status.is_object() {
        return Err(E::InvalidResponse);
    }
    Ok(match status["verdict"].as_str() {
        Some("PASS") => match status["googleCanonical"].as_str() {
            Some(url) if url == inspected => InspectionVerdict::IndexedCanonical,
            Some(url) if !url.is_empty() => InspectionVerdict::AlternateCanonical,
            _ => InspectionVerdict::Unknown,
        },
        Some("FAIL" | "NEUTRAL") => InspectionVerdict::ExcludedOrError,
        _ => InspectionVerdict::Unknown,
    })
}

fn yandex_history(value: &Value, from: &str, until: &str) -> Result<Option<IndexObservation>, E> {
    let rows = value["history"].as_array().ok_or(E::InvalidResponse)?;
    if rows.len() > 32 {
        return Err(E::InvalidResponse);
    }
    let mut days = BTreeMap::new();
    for row in rows {
        let day = row["date"]
            .as_str()
            .and_then(|s| s.get(..10))
            .filter(|s| valid_day(s) && (from..=until).contains(s))
            .ok_or(E::InvalidResponse)?;
        let count = parse::count(&row["value"])?;
        if days.insert(day, count).is_some_and(|old| old != count) {
            return Err(E::InvalidResponse);
        }
    }
    Ok(days
        .last_key_value()
        .map(|(day, count)| IndexObservation::YandexHost {
            provider_day: (*day).to_owned(),
            in_search: *count,
        }))
}

impl ProviderClient {
    pub async fn inspect_google_chapter(
        &self,
        chapter: ChapterUrl,
    ) -> Result<InspectionVerdict, E> {
        self.inspect_google_at(chapter, GOOGLE_INSPECTION).await
    }

    async fn inspect_google_at(
        &self,
        chapter: ChapterUrl,
        endpoint: &str,
    ) -> Result<InspectionVerdict, E> {
        if self.source.provider != Provider::Google || chapter.id() > 100_000_000 {
            return Err(E::Invalid);
        }
        let inspected = format!("{}{}", self.source.origin, chapter.path());
        let value = self.read(self.client.post(endpoint).json(&json!({
            "inspectionUrl": inspected, "siteUrl": self.source.property, "languageCode": "en-US",
        }))).await?;
        google_verdict(&value, &inspected)
    }

    pub async fn yandex_index_history(
        &self,
        from: &str,
        until: &str,
    ) -> Result<Option<IndexObservation>, E> {
        if self.source.provider != Provider::Yandex
            || !valid_day(from)
            || !valid_day(until)
            || from > until
        {
            return Err(E::Invalid);
        }
        let url = format!(
            "{}/v4/user/{}/hosts/{}/search-urls/in-search/history",
            self.base,
            self.yandex_user.ok_or(E::Invalid)?,
            segment(&self.source.property)
        );
        let start = format!("{from}T00:00:00.000+03:00");
        let end = format!("{until}T23:59:59.999+03:00");
        let response = self
            .read(
                self.client
                    .get(url)
                    .query(&[("date_from", start.as_str()), ("date_to", end.as_str())]),
            )
            .await?;
        yandex_history(&response, from, until)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repositories::seo_provider::tests::server;
    use axum::http::StatusCode;

    #[test]
    fn exact_canonical_and_unknown_are_distinct() {
        let url = "https://example.com/reader/7";
        for (verdict, canonical, expected) in [
            ("PASS", url, InspectionVerdict::IndexedCanonical),
            (
                "PASS",
                "https://other.invalid/private",
                InspectionVerdict::AlternateCanonical,
            ),
            ("PASS", "", InspectionVerdict::Unknown),
            ("NEUTRAL", url, InspectionVerdict::ExcludedOrError),
            ("FAIL", url, InspectionVerdict::ExcludedOrError),
            ("VERDICT_UNSPECIFIED", url, InspectionVerdict::Unknown),
        ] {
            let value = json!({"inspectionResult":{"indexStatusResult":{"verdict":verdict,"googleCanonical":canonical}}});
            assert_eq!(google_verdict(&value, url), Ok(expected));
        }
        assert_eq!(
            google_verdict(&json!({"inspectionResult":{}}), url),
            Ok(InspectionVerdict::Unknown)
        );
        assert_eq!(google_verdict(&json!({}), url), Err(E::InvalidResponse));
    }

    #[tokio::test]
    async fn inspection_uses_canonical_url_and_read_only_wire() {
        let (client, fixture, task) = server(
            Provider::Google,
            vec![
                (
                    StatusCode::OK,
                    json!({"inspectionResult":{"indexStatusResult":{
                "verdict":"PASS","googleCanonical":"https://example.com/reader/7"}}}),
                ),
                (StatusCode::TOO_MANY_REQUESTS, json!({"error":"NOT_LOGGED"})),
            ],
        )
        .await;
        let endpoint = format!("{}/v1/urlInspection/index:inspect", client.base);
        let id = ChapterUrl::from_id(7).unwrap();
        assert_eq!(
            client.inspect_google_at(id, &endpoint).await,
            Ok(InspectionVerdict::IndexedCanonical)
        );
        assert_eq!(
            client.inspect_google_at(id, &endpoint).await,
            Err(E::RateLimited)
        );
        let rows = fixture.requests.lock().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0, "/v1/urlInspection/index:inspect");
        assert_eq!(rows[0].2["inspectionUrl"], "https://example.com/reader/7");
        assert_eq!(rows[0].2["siteUrl"], "https://example.com/");
        assert!(rows[0].1.starts_with("Bearer "));
        task.abort();
    }

    #[tokio::test]
    async fn yandex_host_count_is_latest_provider_day_not_a_sum() {
        let (client, fixture, task) = server(
            Provider::Yandex,
            vec![
                (
                    StatusCode::OK,
                    json!({"history":[
                        {"date":"2027-01-01T00:00:00,000+0300","value":10},
                        {"date":"2026-12-31T00:00:00.000+03:00","value":30}
                    ]}),
                ),
                (StatusCode::OK, json!({"history":[]})),
            ],
        )
        .await;
        assert_eq!(
            client
                .yandex_index_history("2026-12-25", "2027-01-02")
                .await,
            Ok(Some(IndexObservation::YandexHost {
                provider_day: "2027-01-01".into(),
                in_search: 10
            }))
        );
        assert_eq!(
            client
                .yandex_index_history("2026-12-25", "2027-01-02")
                .await,
            Ok(None)
        );
        let rows = fixture.requests.lock().unwrap();
        assert!(rows[0].0.starts_with(
            "/v4/user/123/hosts/https%3Aexample.com%3A443/search-urls/in-search/history?"
        ));
        assert_eq!(rows[0].2, Value::Null);
        task.abort();
        for bad in [
            json!({"history":[{"date":"2027-01-03","value":1}]}),
            json!({"history":[{"date":"2027-01-01","value":-1}]}),
            json!({"history":[{"date":"2027-01-01","value":1},{"date":"2027-01-01","value":2}]}),
        ] {
            assert_eq!(
                yandex_history(&bad, "2026-12-25", "2027-01-02"),
                Err(E::InvalidResponse)
            );
        }
    }
}
