//! S060. Exercise the real source route with a stalled shared pool outside
//! the timing samples. No wall-clock race between 32 spawned requests.
use super::*;
use std::{future::poll_fn, task::Poll};
use tokio::time::timeout;

async fn refused(response: Response) {
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert!(html_body(response).await.is_empty());
}

pub(super) async fn verify_and_hide(
    url: &str,
    accounts: &PgAccounts,
    app: &Router,
    book: i64,
    chapter: i64,
) {
    let path = format!("/api/v1/chapters/{chapter}/free-grant?format=source");
    let pool = accounts.pool();
    let mut connections = Vec::new();
    for _ in 0..pool.options().get_max_connections() {
        connections.push(pool.acquire().await.unwrap());
    }
    // Hold each request at its first suspension point. The first 16 wait
    // for the DB. The next 16 must wait outside it, behind the source gate.
    let mut requests = Vec::new();
    let mut wait_ms = 0;
    for index in 0..32 {
        if index == 16 {
            // The very next request must time out before reaching the DB.
            let start = Instant::now();
            let expired = timeout(Duration::from_secs(2), private_get(app, &path, None))
                .await
                .expect("waiting for a source slot was not bounded");
            wait_ms = start.elapsed().as_millis();
            assert!(wait_ms >= 250);
            refused(expired).await;
        }
        let mut request = Box::pin(private_get(app, &path, None));
        let result = poll_fn(|cx| Poll::Ready(request.as_mut().poll(cx))).await;
        assert!(result.is_pending());
        requests.push(request);
    }
    let overflow = timeout(Duration::from_millis(100), private_get(app, &path, None))
        .await
        .expect("overflow was queued");
    refused(overflow).await;

    // Cancel one waiter and immediately reuse its place. Hide the book
    // before releasing the stalled requests. The queued read must apply
    // current access rules after admission and never return the text.
    drop(requests.pop().unwrap());
    let mut queued = Box::pin(private_get(app, &path, None));
    let result = poll_fn(|cx| Poll::Ready(queued.as_mut().poll(cx))).await;
    assert!(result.is_pending());
    pg(
        url,
        &format!("UPDATE books SET admin_hold=true WHERE id={book}"),
    );
    drop(requests);
    drop(connections);
    let hidden = timeout(Duration::from_secs(3), queued).await.unwrap();
    assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
    assert_eq!(hidden.headers()[header::CACHE_CONTROL], "no-store");
    assert!(html_body(hidden).await.is_empty());
    println!(
        "S060_READER_LIMIT active=16 waiting=16 overflow=429 timeout=429 wait_ms={wait_ms} hidden=404"
    );
}
