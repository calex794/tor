//! #1522: exercise the real owner HTML and cursors on 500+ and 100k chapter books.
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
    verify_large_book_pages(
        app,
        book,
        session,
        revoked,
        revision,
        (after_number, after_id),
    )
    .await;
}

async fn verify_large_book_pages(
    app: &Router,
    book: i64,
    session: &str,
    revoked: &str,
    revision: i64,
    (anchor_number, anchor_id): (i32, i64),
) {
    const LARGE: i32 = 100_000;
    const LABEL: &str = "OWNER_TOC_100K_DRAFT_PRIVATE";
    let first = anchor_number + 1;
    let last = anchor_number + LARGE;
    let base: i64 = fixture_sql("SELECT COALESCE(max(id),0)+1000000 FROM chapters")
        .parse()
        .unwrap();
    fixture_sql(&format!(
        "INSERT INTO chapters (id,book_id,chapter_no,title,visibility,access_level,price_amount)
         SELECT {base}+n,{book},n,'{LABEL}','draft','free',0
         FROM generate_series({first},{last}) n"
    ));
    let book_url = format!("/books/{book}");
    for (after, id) in [
        (anchor_number, anchor_id),
        (
            anchor_number + LARGE / 2,
            base + i64::from(anchor_number + LARGE / 2),
        ),
        (last - 7, base + i64::from(last - 7)),
    ] {
        let url = format!("{book_url}?limit={PAGE}&after={revision}:{after}.{id}");
        let response = send(app, request("GET", &url, "", session, ORIGIN)).await;
        assert_eq!(response.status(), StatusCode::OK, "cursor after {after}");
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let html = body_of(response).await;
        let actual: Vec<i32> = html
            .split("name=\"toc_chapter\" type=\"checkbox\" value=\"")
            .skip(1)
            .map(|part| part.split_once('"').unwrap().0.parse().unwrap())
            .collect();
        let end = last.min(after + i32::try_from(PAGE).unwrap());
        assert_eq!(actual, ((after + 1)..=end).collect::<Vec<_>>());
        assert_eq!(html.matches(LABEL).count(), actual.len());
        let next = format!("href=\"{book_url}?limit={PAGE}&amp;after=");
        if end == last {
            assert_eq!(html.matches(&next).count(), 0);
        } else {
            assert_eq!(html.matches(&next).count(), 1);
            let expected = format!("{next}{revision}:{end}.{}#chapters", base + i64::from(end));
            assert!(html.contains(&expected), "next cursor must stay exact");
        }
    }

    for cookies in ["", revoked] {
        let url = format!("{book_url}?limit={PAGE}");
        let response = send(app, request("GET", &url, "", cookies, ORIGIN)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let html = body_of(response).await;
        assert!(!html.contains(LABEL));
        assert!(!html.contains("owner-toc-selection"));
    }
    fixture_sql(&format!(
        "DELETE FROM chapters WHERE book_id={book} AND chapter_no BETWEEN {first} AND {last}
           AND title='{LABEL}' AND visibility='draft'"
    ));
    println!("BOOK_08_OWNER_TOC_100K_FIRST_MIDDLE_TAIL_HTTP_OK");
}
