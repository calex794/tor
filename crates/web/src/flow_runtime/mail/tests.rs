use super::*;
use tokio::sync::oneshot;

#[tokio::test]
async fn control_is_shared_and_shutdown_drains_current_attempt() {
    let fence = Arc::new(LaunchFence::new());
    let (started, ready) = oneshot::channel();
    let (stopping, observed) = oneshot::channel();
    let (complete, finish) = oneshot::channel();
    let mail = ManagedMail::spawn(fence.clone(), None, |mut stop| async move {
        started.send(()).unwrap();
        stop.changed().await.unwrap();
        assert!(*stop.borrow());
        stopping.send(()).unwrap();
        // Simulate a current bounded submission finishing after shutdown.
        finish.await.unwrap();
    });
    ready.await.unwrap();
    assert!(Arc::ptr_eq(&fence, &mail.control().fence));
    assert!(mail.control().test_recipient().is_none());
    mail.control().stop().unwrap();
    assert!(!*mail.stop.signal.borrow());
    let stop = mail.stop_handle();
    stop.request_stop();
    observed.await.unwrap();
    let draining = tokio::spawn(mail.drain());
    assert!(!draining.is_finished());
    complete.send(()).unwrap();
    assert!(draining.await.unwrap());
}

#[tokio::test]
async fn dropped_runtime_cancels_worker_without_a_false_acknowledgement() {
    let fence = Arc::new(LaunchFence::new());
    let (started, ready) = oneshot::channel();
    let (finished, result) = oneshot::channel::<()>();
    let mail = ManagedMail::spawn(fence, None, move |_| async move {
        let _finished = finished;
        started.send(()).unwrap();
        std::future::pending::<()>().await;
    });
    ready.await.unwrap();
    let stop = mail.stop_handle();
    drop(mail);
    assert!(*stop.signal.borrow());
    assert!(result.await.is_err());
}

#[test]
fn operator_test_address_requires_exact_canonical_ascii_mailbox() {
    assert_eq!(
        validate_test_recipient("operator@example.invalid".into()).unwrap(),
        "operator@example.invalid"
    );
    for invalid in [
        "",
        "operator@localhost",
        "operator@EXAMPLE.INVALID",
        " operator@example.invalid",
        "operator@example.invalid\n",
        "operator@example.invalid,other@example.invalid",
        "operator@пример.рф",
    ] {
        assert!(validate_test_recipient(invalid.into()).is_err());
    }
}

mod activation_http;
