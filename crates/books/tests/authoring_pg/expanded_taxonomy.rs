//! Expanded B-owned metadata constraints on disposable PostgreSQL.
use super::{PgAuthoring, PgPool};

#[path = "book_creation_permission.rs"]
mod book_creation_permission;

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b_01_expanded_taxonomy_survives_postgres_and_enforces_bound() {
    use tor_books::services::authoring::{
        new_book_with_taxonomy, TaxonomyFields, MAX_BOOK_TAXONOMY_TERMS,
    };
    let url = std::env::var("TEST_DATABASE_URL").expect("test URL");
    assert!(url.ends_with("/tor_ci"), "never mutate production");
    let pool = PgPool::connect(&url).await.unwrap();
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash,can_create_books)
         VALUES ('expanded-taxonomy@tor-ci.example','Taxonomy Owner','$argon2id$test',true)
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name,can_create_books=true
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let labels = (0..MAX_BOOK_TAXONOMY_TERMS)
        .map(|index| format!("тег {index}"))
        .collect::<Vec<_>>();
    let raw = labels.join(", ");
    let fandom = "Marvel Comics / Marvel Universe / Вселенная Марвел";
    let request = new_book_with_taxonomy(
        &format!("ci:expanded-taxonomy:{owner}"),
        "ru",
        "Расширенная таксономия",
        &"q".repeat(43),
        "",
        &raw,
        TaxonomyFields {
            tags: &raw,
            fandoms: fandom,
        },
    )
    .unwrap();
    let author = PgAuthoring::new(pool.clone());
    let id = author.create_owned_book(owner, &request).await.unwrap();
    assert_eq!(author.create_owned_book(owner, &request).await, Ok(id));
    let stored: (Vec<String>, Vec<String>, Vec<String>) =
        sqlx::query_as("SELECT genres,tags,fandoms FROM books WHERE id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored.0, labels);
    assert_eq!(stored.1, labels);
    assert_eq!(stored.2, vec![fandom.to_lowercase()]);
    // Each database constraint must still reject oversized, empty and NULL labels.
    for sql in [
        "UPDATE books SET genres=array_fill('label'::text, ARRAY[17]) WHERE id=$1",
        "UPDATE books SET genres=ARRAY['']::text[] WHERE id=$1",
        "UPDATE books SET genres=ARRAY[NULL]::text[] WHERE id=$1",
        "UPDATE books SET tags=array_fill('label'::text, ARRAY[17]) WHERE id=$1",
        "UPDATE books SET tags=ARRAY['']::text[] WHERE id=$1",
        "UPDATE books SET tags=ARRAY[NULL]::text[] WHERE id=$1",
        "UPDATE books SET fandoms=array_fill('label'::text, ARRAY[17]) WHERE id=$1",
        "UPDATE books SET fandoms=ARRAY['']::text[] WHERE id=$1",
        "UPDATE books SET fandoms=ARRAY[NULL]::text[] WHERE id=$1",
    ] {
        let error = sqlx::query(sql).bind(id).execute(&pool).await.unwrap_err();
        assert_eq!(
            error
                .as_database_error()
                .and_then(|db| db.code())
                .as_deref(),
            Some("23514")
        );
    }
}
