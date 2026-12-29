//! Privileged schema operations are isolated to the dedicated CI matrix.
//! No application code receives migration credentials or executes DDL.
use super::{Fixture, GuestReadingPilot};
use std::process::{Command, Output};

const MIGRATOR: &str = "postgresql://tor_migrator:tor-ci-migrate@127.0.0.1:5432/tor_auth_read_ci";
const CLOSED: &str = "books_guest_read_rollout_closed";
const SCOPED: &str = "books_guest_read_pilot_scope";

fn execute(f: &Fixture, url: &str, sql: &str) -> Output {
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(std::env::var("TOR_AUTH_READ_MATRIX_CI").as_deref(), Ok("1"));
    assert_eq!(
        f.url,
        "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_auth_read_ci"
    );
    assert!(url == MIGRATOR || url == f.url);
    assert!(f.book > 0);
    Command::new("psql")
        .args([
            "-X",
            "-q",
            "-v",
            "ON_ERROR_STOP=1",
            "-v",
            "VERBOSITY=verbose",
            "--dbname",
            url,
            "--command",
            sql,
        ])
        .output()
        .unwrap()
}

fn ddl(f: &Fixture, sql: &str) {
    let output = execute(f, MIGRATOR, sql);
    assert!(
        output.status.success(),
        "isolated scope DDL: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn rejected(f: &Fixture, url: &str, sql: &str, constraint: &str) {
    let output = execute(f, url, sql);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "unexpected successful scoped write"
    );
    assert!(
        stderr.contains("23514") && stderr.contains(constraint),
        "{stderr}"
    );
}

fn replace_scope(f: &Fixture, expression: &str, suffix: &str) {
    ddl(
        f,
        &format!(
            "BEGIN; ALTER TABLE public.books DROP CONSTRAINT IF EXISTS {SCOPED};
             ALTER TABLE public.books ADD CONSTRAINT {SCOPED}
             CHECK ({expression}) {suffix}; COMMIT;"
        ),
    );
}

fn predicate(id: i64) -> String {
    format!("guest_read_mode = 'open' OR id = '{id}'::bigint")
}

fn closed_restore() -> String {
    format!(
        "BEGIN; ALTER TABLE public.books ADD CONSTRAINT {CLOSED}
         CHECK (guest_read_mode = 'open');
         ALTER TABLE public.books DROP CONSTRAINT {SCOPED}; COMMIT;"
    )
}

async fn denied(f: &Fixture) {
    assert!(GuestReadingPilot::prepare(&f.catalog, f.book, true)
        .await
        .is_err());
}

pub(super) async fn install(f: &Fixture) {
    denied(f).await;
    rejected(
        f,
        &f.url,
        &format!(
            "UPDATE public.books SET guest_read_mode='login_preview' WHERE id={}",
            f.book
        ),
        CLOSED,
    );
    let correct = predicate(f.book);
    ddl(
        f,
        &format!(
            "BEGIN; ALTER TABLE public.books ADD CONSTRAINT {SCOPED}
             CHECK ({correct}); ALTER TABLE public.books DROP CONSTRAINT {CLOSED};
             COMMIT;"
        ),
    );
    assert!(GuestReadingPilot::prepare(&f.catalog, f.book, true)
        .await
        .is_ok());

    // Deliberately malformed catalog states in this isolated CI DB only.
    ddl(
        f,
        &format!("ALTER TABLE public.books DROP CONSTRAINT {SCOPED}"),
    );
    denied(f).await;
    replace_scope(f, &predicate(f.book.checked_add(1).unwrap()), "");
    denied(f).await;
    replace_scope(f, "TRUE", "");
    denied(f).await;
    replace_scope(f, &correct, "NOT VALID");
    denied(f).await;
    replace_scope(f, &correct, "NOT ENFORCED");
    denied(f).await;
    replace_scope(f, &correct, "");
    assert!(GuestReadingPilot::prepare(&f.catalog, f.book, true)
        .await
        .is_ok());
}

pub(super) fn reject_other_book(f: &Fixture, other: i64) {
    assert_ne!(other, f.book);
    rejected(
        f,
        &f.url,
        &format!("UPDATE public.books SET guest_read_mode='login_preview' WHERE id={other}"),
        SCOPED,
    );
    rejected(
        f,
        &f.url,
        &format!(
            "INSERT INTO public.books(source_identity,target_language,title,visibility,
             owner_user_id,guest_read_mode) VALUES('ci:scope:forbidden-insert',
             'ru','Scope denied','draft',{},'login_preview')",
            f.actor
        ),
        SCOPED,
    );
    assert_eq!(
        super::pg(
            &f.url,
            &format!("SELECT guest_read_mode FROM public.books WHERE id={other}")
        ),
        "open"
    );
}

pub(super) fn reject_early_restore(f: &Fixture) {
    rejected(f, MIGRATOR, &closed_restore(), CLOSED);
    assert_eq!(
        super::pg(
            &f.url,
            &format!("SELECT count(*) FROM pg_constraint WHERE conname='{SCOPED}'")
        ),
        "1"
    );
}

pub(super) async fn restore(f: &Fixture) {
    ddl(f, &closed_restore());
    denied(f).await;
    rejected(
        f,
        &f.url,
        &format!(
            "UPDATE public.books SET guest_read_mode='login_preview' WHERE id={}",
            f.book
        ),
        CLOSED,
    );
    println!("AUTH_READ_DB_SCOPE_PASS: exact validated scope, direct SQL denial, closed restore");
}

const GENERAL: &str = "books_guest_read_general_scope";
const INSTALL_GENERAL: &str = include_str!("../../../../ops/auth-read-general-scope.sql");
const CLOSE_GENERAL: &str = include_str!("../../../../ops/auth-read-general-close.sql");

pub(super) async fn install_general(f: &Fixture) -> GuestReadingPilot {
    assert!(GuestReadingPilot::prepare_general(&f.catalog, true)
        .await
        .unwrap()
        .is_none());
    // A name alone is not admission. Leave the closed fence in place.
    ddl(
        f,
        &format!("ALTER TABLE public.books ADD CONSTRAINT {GENERAL} CHECK (TRUE)"),
    );
    assert!(GuestReadingPilot::prepare_general(&f.catalog, true)
        .await
        .is_err());
    ddl(
        f,
        &format!("ALTER TABLE public.books DROP CONSTRAINT {GENERAL}"),
    );
    ddl(f, INSTALL_GENERAL);
    denied(f).await;
    assert!(GuestReadingPilot::prepare_general(&f.catalog, false)
        .await
        .is_err());
    GuestReadingPilot::prepare_general(&f.catalog, true)
        .await
        .unwrap()
        .unwrap()
}

pub(super) fn reject_early_general_close(f: &Fixture) {
    rejected(f, MIGRATOR, CLOSE_GENERAL, CLOSED);
    assert_eq!(
        super::pg(
            &f.url,
            &format!("SELECT count(*) FROM pg_constraint WHERE conname='{GENERAL}'"),
        ),
        "1"
    );
}

pub(super) async fn close_general(f: &Fixture) {
    ddl(f, CLOSE_GENERAL);
    assert!(GuestReadingPilot::prepare_general(&f.catalog, true)
        .await
        .unwrap()
        .is_none());
    denied(f).await;
    println!(
        "AUTH_READ_GENERAL_SCOPE_PASS: exact general scope, runtime admission, audited restore"
    );
}
