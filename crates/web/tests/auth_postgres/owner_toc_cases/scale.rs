//! #1522: exercise the real owner HTML and cursors on a 500+ chapter book.
use super::*;

const ADDED: i32 = 517;
const PAGE: usize = 50;
const PRIVATE_TITLE: &str = "OWNER_TOC_SCALE_PRIVATE_FIXTURE";

pub(super) async fn verify_book_pages(
    app: &Router,
    book: i64,
    session: &str,
    revoked: &str,
    after_number: i32,
    after_id: i64,
) {
    // Metadata-only drafts in the disposable test database. Use the same
    // columns as the 100k keyset fixture; no chapter text or S3 is required.
    let first = after_number + 1;
    let last = after_number + ADDED;
    fixture_sql(&format!(
        "WITH base AS (SELECT COALESCE(max(id),0)+1000000 AS id FROM chapters)
         INSERT INTO chapters (id,book_id,chapter_no,title,visibility,access_level,price_amount)
         SELECT base.id+n,{book},n,'{PRIVATE_TITLE}','draft','free',0
         FROM base CROSS JOIN generate_series({first},{last}) n"
    ));

    let book_url = format!("/books/{book}");
    for (url, cookies) in [
        (format!("{book_url}?limit={PAGE}"), ""),
        (format!("{book_url}?limit={PAGE}"), revoked),
        (format!("{book_url}?limit={PAGE}&view=reader"), session),
    ] {
        let response = send(app, request("GET", &url, "", cookies, ORIGIN)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let html = body_of(response).await;
        assert!(!html.contains(PRIVATE_TITLE));
        assert!(!html.contains("owner-toc-selection"));
    }

    let revision: i64 = fixture_sql(&format!(
        "SELECT chapter_display_order_revision FROM books WHERE id={book}"
    ))
    .parse()
    .unwrap();
    assert!(revision > 0);
    let stale = format!("{book_url}?limit={PAGE}&after={after_number}.{after_id}");
    let response = send(app, request("GET", &stale, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        response.headers()[header::LOCATION],
        format!("{book_url}?limit={PAGE}#chapters")
    );
    let reader = format!("{stale}&view=reader");
    let response = send(app, request("GET", &reader, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        response.headers()[header::LOCATION],
        format!("{book_url}?limit={PAGE}&view=reader#chapters")
    );
    let malformed = format!("{book_url}?limit={PAGE}&after=invalid");
    assert_eq!(
        send(app, request("GET", &malformed, "", session, ORIGIN))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let mut url = format!("{book_url}?limit={PAGE}&after={revision}:{after_number}.{after_id}");
    let expected: Vec<i32> = (first..=last).collect();
    for (index, numbers) in expected.chunks(PAGE).enumerate() {
        let response = send(app, request("GET", &url, "", session, ORIGIN)).await;
        assert_eq!(response.status(), StatusCode::OK, "owner page {index}");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let html = body_of(response).await;
        let actual: Vec<i32> = html
            .split("name=\"toc_chapter\" type=\"checkbox\" value=\"")
            .skip(1)
            .map(|part| part.split_once('"').unwrap().0.parse().unwrap())
            .collect();
        assert_eq!(actual.as_slice(), numbers, "owner page {index}");
        assert_eq!(html.matches(PRIVATE_TITLE).count(), numbers.len());
        let next = format!("href=\"{book_url}?limit={PAGE}&amp;after=");
        let link = html.split_once(&next);
        if index + 1 == expected.chunks(PAGE).len() {
            assert!(
                link.is_none(),
                "last partial page must not have a next link"
            );
        } else {
            let cursor = link
                .expect("exactly one next-page link")
                .1
                .split_once("#chapters\"")
                .unwrap()
                .0;
            assert_eq!(html.matches(&next).count(), 1);
            let (cursor_revision, position) = cursor.split_once(':').unwrap();
            assert_eq!(cursor_revision.parse::<i64>().unwrap(), revision);
            let (last_seen, _) = position.split_once('.').unwrap();
            assert_eq!(last_seen.parse::<i32>().unwrap(), *numbers.last().unwrap());
            url = format!("{book_url}?limit={PAGE}&after={cursor}");
        }
    }

    fixture_sql(&format!(
        "DELETE FROM chapters WHERE book_id={book} AND chapter_no BETWEEN {first} AND {last}
           AND title='{PRIVATE_TITLE}' AND visibility='draft'"
    ));
    println!("BOOK_04_OWNER_TOC_517_DRAFTS_HTTP_OK");
}
