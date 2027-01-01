//! Same FLOW scheduler and credentials; only the separately approved read-only
//! observation scope. Never invoke inspection from a web request.
use crate::seo_http::{self, runtime_policy::SeoRuntimePolicy};
use std::time::Duration;
use tor_search::{
    domain::seo_analytics::{
        IndexClaim, IndexObservation, InspectionVerdict, Provider, SeoAnalyticsError, Source,
    },
    repositories::{seo_analytics::PgSeoAnalytics, seo_provider::ProviderClient},
    PgSearch,
};

type E = SeoAnalyticsError;

fn google_generation(source: &Source, chapter_source_ready: bool) -> Option<i64> {
    if !chapter_source_ready
        || !SeoRuntimePolicy::from_environment(false).ok()?.chapters
        || std::env::var("TOR_PUBLIC_ORIGIN")
            .ok()?
            .trim_end_matches('/')
            != source.key.origin
    {
        return None;
    }
    seo_http::preparation_generation()
}

async fn google_sample(
    search: &PgSearch,
    client: &ProviderClient,
    configured: i64,
) -> Result<Option<IndexObservation>, E> {
    let rollout = search
        .seo_rollout(configured)
        .await
        .map_err(|_| E::Unavailable)?;
    let seed = time::OffsetDateTime::now_utc()
        .unix_timestamp()
        .div_euclid(86400) as u64;
    let chapters = search
        .seo_inspection_sample(rollout.active, seed)
        .await
        .map_err(|_| E::Unavailable)?;
    let selected = chapters.len() as u32;
    if selected == 0 {
        return Ok(None);
    }
    let (mut indexed, mut alternate, mut excluded, mut unknown, mut skipped) = (0, 0, 0, 0, 0);
    for chapter in chapters {
        // Recheck the live verified edition immediately before sending.
        // A revocation does not become an outbound inspection URL.
        if !search
            .seo_inspection_current(rollout.active, chapter)
            .await
            .map_err(|_| E::Unavailable)?
        {
            skipped += 1;
            continue;
        }
        match client.inspect_google_chapter(chapter).await? {
            InspectionVerdict::IndexedCanonical => indexed += 1,
            InspectionVerdict::AlternateCanonical => alternate += 1,
            InspectionVerdict::ExcludedOrError => excluded += 1,
            InspectionVerdict::Unknown => unknown += 1,
        }
    }
    if search
        .seo_rollout(configured)
        .await
        .map_err(|_| E::Unavailable)?
        != rollout
    {
        return Err(E::Stale);
    }
    if skipped == selected {
        return Ok(None);
    }
    Ok(Some(IndexObservation::GoogleSample {
        generation: rollout.active,
        revision: rollout.revision,
        selected,
        indexed,
        alternate,
        excluded,
        unknown,
        skipped,
    }))
}

async fn collect(
    search: &PgSearch,
    client: &ProviderClient,
    claim: &IndexClaim,
    generation: Option<i64>,
) -> Result<Option<IndexObservation>, E> {
    match claim.source.key.provider {
        Provider::Google => google_sample(search, client, generation.ok_or(E::Invalid)?).await,
        Provider::Yandex => client.yandex_index_history(&claim.from, &claim.day).await,
    }
}

pub(super) async fn poll(
    store: &PgSeoAnalytics,
    search: &PgSearch,
    client: &ProviderClient,
    source: &Source,
    chapter_source_ready: bool,
) -> Result<bool, E> {
    // The existing FLOW opt-in remains required by the parent worker.
    if std::env::var("TOR_FLOW_SEO_INDEX_IMPORT").as_deref() != Ok("1") {
        return Ok(false);
    }
    let generation = match source.key.provider {
        Provider::Google => {
            let Some(generation) = google_generation(source, chapter_source_ready) else {
                return Ok(false);
            };
            Some(generation)
        }
        Provider::Yandex => None,
    };
    let Some(claim) = store.claim_index_observation(source).await? else {
        return Ok(false);
    };
    // Reserve the entire daily budget before network I/O; after interruption
    // the same date is never attempted again. Stop on first provider error,
    // preserving prior complete observations rather than fabricating zeros.
    let result = tokio::time::timeout(
        Duration::from_secs(120),
        collect(search, client, &claim, generation),
    )
    .await
    .unwrap_or(Err(E::Unavailable));
    let failure = result.as_ref().err().copied();
    store.finish_index_observation(&claim, result).await?;
    if let Some(error) = failure {
        return Err(error);
    }
    Ok(true)
}
