//! Topic sitemap must use the same live public first-page facts as the SSR catalogue.
use sqlx::PgPool;
use tor_search::{
    domain::{
        indexnow::IndexNowScope,
        seo_analytics::{Metrics, PageMetrics, Provider, Snapshot, SourceKey},
        seo_urls::{CatalogTopic, CatalogTopicKind, TOPIC_MIN_PUBLISHED_BOOKS},
    },
    repositories::seo_analytics::PgSeoAnalytics,
    services::seo_analytics::SeoAnalyticsStore,
    PgSearch,
};

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL with current migrations"]
async fn seo_topics_require_live_public_books_and_released_chapters() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL URL");
    let pool = PgPool::connect(&url).await.unwrap();
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(database, "tor_ci");

    let label: String = sqlx::query_scalar("SELECT 'seo-тема & '||gen_random_uuid()::text")
        .fetch_one(&pool)
        .await
        .unwrap();
    let mut books = Vec::new();
    let mut chapters = Vec::new();
    let mut versions = Vec::new();
    let mut tx = pool.begin().await.unwrap();
    // Five real public books and a sixth public metadata-only book.
    for i in 0..=TOPIC_MIN_PUBLISHED_BOOKS {
        let book: i64 = sqlx::query_scalar(
            "INSERT INTO books(source_identity,target_language,title,visibility,access_level,
                                genres,tags,fandoms,visibility_status)
             VALUES ($1,'ru','SEO topic fixture','public','basic',ARRAY[$2],ARRAY[$2],ARRAY[$2],'active')
             RETURNING id",
        )
        .bind(format!("ci:{label}:{i}"))
        .bind(&label)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        books.push(book);
        if i == TOPIC_MIN_PUBLISHED_BOOKS {
            continue;
        }
        let chapter: i64 = sqlx::query_scalar(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             VALUES ($1,1,'SEO topic chapter','public','free',0) RETURNING id",
        )
        .bind(book)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        let version: i64 = sqlx::query_scalar(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
             VALUES ($1,1,'SEO topic test content') RETURNING id",
        )
        .bind(chapter)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        sqlx::query("INSERT INTO chapter_publications(chapter_id,version_id) VALUES ($1,$2)")
            .bind(chapter)
            .bind(version)
            .execute(&mut *tx)
            .await
            .unwrap();
        chapters.push(chapter);
        versions.push(version);
    }
    tx.commit().await.unwrap();

    let search = PgSearch::new(pool.clone());
    let kinds = [
        CatalogTopicKind::Genre,
        CatalogTopicKind::Tag,
        CatalogTopicKind::Fandom,
    ];
    async fn assert_topic(
        search: &PgSearch,
        kinds: &[CatalogTopicKind],
        label: &str,
        expected: bool,
    ) {
        for kind in kinds {
            let topics = search.seo_catalog_topics(*kind).await.unwrap();
            assert_eq!(topics.iter().any(|topic| topic.name() == label), expected);
        }
    }
    assert_topic(&search, &kinds, &label, true).await;
    for kind in kinds {
        let dates = search.seo_catalog_topic_rows(kind).await.unwrap();
        assert!(dates
            .iter()
            .any(|(t, date)| t.name() == label && date.is_some()));
    }
    let topic_scope = IndexNowScope::new(true, None, true).unwrap();
    let topic = CatalogTopic::new(CatalogTopicKind::Genre, &label).unwrap();
    let baseline = search
        .indexnow_reconcile_topic_hint(topic_scope, &topic)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((baseline.changed, baseline.withdrawn), (1, 0));
    let unchanged = search
        .indexnow_reconcile_topic_hint(topic_scope, &topic)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((unchanged.changed, unchanged.withdrawn), (0, 0));
    sqlx::query("UPDATE books SET description='Updated topic card' WHERE id=$1")
        .bind(books[0])
        .execute(&pool)
        .await
        .unwrap();
    let edited = search
        .indexnow_reconcile_topic_hint(topic_scope, &topic)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((edited.changed, edited.withdrawn), (1, 0));
    let analytics = PgSeoAnalytics::new(pool.clone());
    let origin = "https://flow-seo-topic-ci.test";
    sqlx::query("DELETE FROM flow_seo_sources WHERE origin=$1")
        .bind(origin)
        .execute(&pool)
        .await
        .unwrap();
    let mut pages: Vec<_> = kinds
        .iter()
        .map(|kind| PageMetrics {
            path: CatalogTopic::new(*kind, &label).unwrap().path(),
            metrics: Metrics {
                clicks: 3,
                impressions: 20,
                position: Some(4.0),
            },
        })
        .collect();
    pages.push(PageMetrics {
        path: "/catalog?tag=not-a-public-topic".into(),
        metrics: Metrics {
            clicks: 1,
            impressions: 2,
            position: None,
        },
    });
    let snapshot = Snapshot {
        totals: Some(Metrics {
            clicks: 30,
            impressions: 100,
            position: Some(5.0),
        }),
        pages,
        provider_rows: 4,
        omitted_rows: 0,
        limit_reached: false,
    };
    for provider in [Provider::Google, Provider::Yandex] {
        let property = match provider {
            Provider::Google => format!("{origin}/"),
            Provider::Yandex => "https:flow-seo-topic-ci.test:443".into(),
        };
        let source = analytics
            .configure(SourceKey {
                provider,
                property,
                origin: origin.into(),
            })
            .await
            .unwrap();
        analytics.request_refresh(provider).await.unwrap();
        let job = analytics.claim(&source).await.unwrap().unwrap();
        analytics.finish(&job, &snapshot).await.unwrap();
        let report = analytics.report(30, provider, None).await.unwrap();
        assert_eq!(report.current.clicks, Some(30));
        assert_eq!(report.current.omitted_rows, 1);
        assert_eq!(report.pages.len(), 3);
        assert!(report.pages.iter().all(|p| p.title.contains(&label)));
        for p in &report.pages {
            assert!(snapshot
                .pages
                .iter()
                .any(|original| original.path == p.path));
            assert_eq!(p.clicks, 3);
        }
        let after = &report.pages[0].path;
        let next = analytics.report(30, provider, Some(after)).await.unwrap();
        assert_eq!(next.pages.len(), 2);
        let invalid = sqlx::query(
            "UPDATE flow_seo_topic_pages SET path=path||'&q=invalid' WHERE source_id=$1",
        )
        .bind(source.id)
        .execute(&pool)
        .await
        .unwrap_err();
        assert_eq!(
            invalid
                .as_database_error()
                .and_then(|e| e.code())
                .as_deref(),
            Some("23514")
        );
    }
    assert!(search
        .with_session_digest(Some([1; 32]))
        .seo_catalog_topics(CatalogTopicKind::Genre)
        .await
        .is_err());

    // The projected metadata count is still >=5, but live release evidence is not.
    sqlx::query("UPDATE chapters SET reader_released_at=now()+interval '1 day' WHERE id=$1")
        .bind(chapters[0])
        .execute(&pool)
        .await
        .unwrap();
    assert_topic(&search, &kinds, &label, false).await;
    let withdrawn = search
        .indexnow_reconcile_topic_hint(topic_scope, &topic)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((withdrawn.changed, withdrawn.withdrawn), (0, 1));
    for provider in [Provider::Google, Provider::Yandex] {
        let report = analytics.report(30, provider, None).await.unwrap();
        assert!(report.pages.is_empty());
        assert_eq!(report.current.clicks, Some(30));
    }
    sqlx::query("UPDATE chapters SET reader_released_at=NULL WHERE id=$1")
        .bind(chapters[0])
        .execute(&pool)
        .await
        .unwrap();
    assert_topic(&search, &kinds, &label, true).await;
    let restored = search
        .indexnow_reconcile_topic_hint(topic_scope, &topic)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((restored.changed, restored.withdrawn), (1, 0));
    for provider in [Provider::Google, Provider::Yandex] {
        assert_eq!(
            analytics
                .report(30, provider, None)
                .await
                .unwrap()
                .pages
                .len(),
            3
        );
    }
    // A previous binary can refresh the parent daily snapshot without
    // knowing the new table. It must not leave stale topic rows visible.
    sqlx::query(
        "UPDATE flow_seo_daily SET measured_at=measured_at+interval '1 second'
        WHERE source_id IN (SELECT id FROM flow_seo_sources WHERE origin=$1 AND provider='google')",
    )
    .bind(origin)
    .execute(&pool)
    .await
    .unwrap();
    assert!(analytics
        .report(30, Provider::Google, None)
        .await
        .unwrap()
        .pages
        .is_empty());
    assert_eq!(
        analytics
            .report(30, Provider::Yandex, None)
            .await
            .unwrap()
            .pages
            .len(),
        3
    );

    // Losing the sixth card leaves five live published books.
    sqlx::query("UPDATE books SET tags=ARRAY[]::text[] WHERE id=$1")
        .bind(*books.last().unwrap())
        .execute(&pool)
        .await
        .unwrap();
    let stamp: i64 = sqlx::query_scalar(
        "SELECT floor(extract(epoch FROM changed_at))::bigint FROM seo_topic_departures WHERE kind='tag' AND name=$1",
    )
    .bind(&label)
    .fetch_one(&pool)
    .await
    .unwrap();
    let dates = search
        .seo_catalog_topic_rows(CatalogTopicKind::Tag)
        .await
        .unwrap();
    assert!(dates
        .iter()
        .any(|(t, date)| t.name() == label && *date == Some(stamp)));
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(books[0])
        .execute(&pool)
        .await
        .unwrap();
    assert_topic(&search, &kinds, &label, false).await;
    for provider in [Provider::Google, Provider::Yandex] {
        assert!(analytics
            .report(30, provider, None)
            .await
            .unwrap()
            .pages
            .is_empty());
    }
    sqlx::query("DELETE FROM flow_seo_sources WHERE origin=$1")
        .bind(origin)
        .execute(&pool)
        .await
        .unwrap();

    sqlx::query("DELETE FROM seo_indexnow_urls WHERE path=$1")
        .bind(topic.path())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM seo_indexnow_checkpoint WHERE family='topic'")
        .execute(&pool)
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("DELETE FROM chapter_publications WHERE chapter_id=ANY($1)")
        .bind(&chapters)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM chapter_versions WHERE id=ANY($1)")
        .bind(&versions)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM chapters WHERE id=ANY($1)")
        .bind(&chapters)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM books WHERE id=ANY($1)")
        .bind(&books)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}
