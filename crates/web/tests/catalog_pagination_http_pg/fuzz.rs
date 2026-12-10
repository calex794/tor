//! FUZZ-02B1: real loopback HTTP with existing disposable PostgreSQL fixtures.
use super::sql;
use reqwest::{Client, StatusCode, Url};
use serde_json::Value;
use std::{collections::BTreeSet, time::Duration};
use tor_books::repositories::PgCatalog;

const CATALOG: &str = "/api/v1/books";
const SEARCH: &str = "/api/v1/search/books";
const TERM: &str = "TOR CI public";
const SEEDS: [u64; 2] = [0x544f_522d_5047_465a, 0x9e37_79b9_7f4a_7c15];
const MAX_BODY: usize = 1024 * 1024;

struct Generator(u64);

impl Generator {
    fn index(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(bound).unwrap()).unwrap()
    }

    fn value(&mut self) -> String {
        const VALUES: [&str; 26] = [
            "",
            "0",
            "1",
            "100",
            "101",
            "-1",
            "01",
            "18446744073709551616",
            "9223372036854775808",
            " ",
            "\0",
            "\n",
            "ru",
            "ru-RU",
            "oldest",
            "newest",
            "title",
            "author",
            "true",
            "false",
            "Жюль",
            "书",
            "a,b",
            "%&=",
            "title.0.1",
            TERM,
        ];
        match self.index(5) {
            0 => "я".repeat(81),
            1 => "a".repeat(41),
            _ => VALUES[self.index(VALUES.len())].to_owned(),
        }
    }
}

fn public_ids(url: &str, search: bool) -> BTreeSet<u64> {
    let query = if search {
        "SELECT id FROM books WHERE visibility='public' AND visibility_status='active'
         AND access_level='basic' AND NOT admin_hold AND NOT is_deleted
         AND lifecycle_status<>'pending_deletion' ORDER BY id"
    } else {
        "SELECT id FROM books WHERE visibility='public' AND visibility_status='active'
         AND access_level='basic' AND NOT admin_hold AND NOT is_deleted ORDER BY id"
    };
    sql(url, query)
        .lines()
        .map(|line| line.parse().expect("public fixture ID"))
        .collect()
}

struct Campaign {
    client: Client,
    origin: Url,
    catalog_ids: BTreeSet<u64>,
    search_ids: BTreeSet<u64>,
}

impl Campaign {
    async fn request(
        &self,
        route: &str,
        query: &[(&str, &str)],
        label: &str,
    ) -> (StatusCode, Value) {
        let mut target = self.origin.join(route).unwrap();
        target.query_pairs_mut().extend_pairs(query.iter().copied());
        let mut response = self
            .client
            .get(target.clone())
            .send()
            .await
            .unwrap_or_else(|error| panic!("{label}: {target}: {error}"));
        let status = response.status();
        assert!(
            status == StatusCode::OK || status == StatusCode::BAD_REQUEST,
            "{label}: {target}: unexpected {status}"
        );
        assert!(
            !response.headers().contains_key("location"),
            "{label}: unexpected redirect: {target}"
        );
        if status == StatusCode::OK {
            assert!(
                response
                    .headers()
                    .get("content-type")
                    .is_some_and(|value| value.as_bytes().starts_with(b"application/json")),
                "{label}: expected JSON: {target}"
            );
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.unwrap() {
            assert!(chunk.len() <= MAX_BODY - body.len(), "{label}: body limit");
            body.extend_from_slice(&chunk);
        }
        let text = String::from_utf8_lossy(&body);
        for marker in ["TOR CI hidden", "TOR CI held", "PRIVATE-PAID-MARKER"] {
            assert!(!text.contains(marker), "{label}: private fixture: {target}");
        }
        let page = if status == StatusCode::OK {
            serde_json::from_slice(&body).expect("successful response JSON")
        } else {
            Value::Null
        };
        (status, page)
    }

    async fn catalog(&self, query: &[(&str, &str)], label: &str) -> (StatusCode, usize) {
        let (status, page) = self.request(CATALOG, query, label).await;
        if status != StatusCode::OK {
            return (status, 0);
        }
        let rows = page.as_array().unwrap();
        assert!(rows.len() <= 100, "{label}: unbounded catalog");
        let ids = rows
            .iter()
            .map(|row| {
                assert_eq!(row.as_object().unwrap().len(), 3, "{label}: catalog DTO");
                assert!(row["title"].is_string() && row["target_language"].is_string());
                row["id"].as_u64().expect("numeric catalog ID")
            })
            .collect::<Vec<_>>();
        assert_eq!(
            ids,
            self.catalog_ids
                .iter()
                .copied()
                .take(rows.len())
                .collect::<Vec<_>>(),
            "{label}: catalog visibility/order"
        );
        (status, rows.len())
    }

    async fn search(&self, query: &[(&str, &str)], label: &str) -> (StatusCode, Value) {
        let (status, page) = self.request(SEARCH, query, label).await;
        if status != StatusCode::OK {
            return (status, page);
        }
        let rows = page["items"].as_array().expect("search items");
        assert!(rows.len() <= 100, "{label}: unbounded search");
        let mut ids = BTreeSet::new();
        for row in rows {
            assert_eq!(row.as_object().unwrap().len(), 7, "{label}: search DTO");
            let id: u64 = row["id"].as_str().unwrap().parse().expect("string ID");
            assert!(self.search_ids.contains(&id), "{label}: private ID {id}");
            assert!(ids.insert(id), "{label}: duplicate ID {id}");
            for field in ["title", "language", "author_name"] {
                assert!(row[field].is_string(), "{label}: {field}");
            }
            for field in ["genres", "tags", "fandoms"] {
                assert!(row[field].as_array().unwrap().iter().all(Value::is_string));
            }
        }
        let cursor = page.get("next_cursor").expect("cursor field");
        assert!(cursor.is_null() || cursor.is_string(), "{label}: cursor");
        if let Some(total) = page.get("total") {
            assert!(total.as_u64().unwrap() >= u64::try_from(rows.len()).unwrap());
        }
        (status, page)
    }
}

#[tokio::test]
#[ignore = "requires exact disposable loopback tor_ci PostgreSQL fixture"]
async fn api_fuzz_public_pg_loopback() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated PostgreSQL");
    assert!(
        url == "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci",
        "refuse any non-fixture database URL"
    );
    let catalog_ids = public_ids(&url, false);
    let search_ids = public_ids(&url, true);
    for ids in [&catalog_ids, &search_ids] {
        assert!(ids.contains(&1) && !ids.contains(&2) && !ids.contains(&3));
    }

    let catalog = PgCatalog::connect(&url).await.unwrap();
    let app = tor_web::router_with_postgres(catalog);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let campaign = Campaign {
        client: Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap(),
        origin,
        catalog_ids,
        search_ids,
    };

    let spec: Value = serde_json::from_str(include_str!(
        "../../../../docs/contracts/api-fuzz-public-runtime-v1.json"
    ))
    .unwrap();
    let fields = spec["paths"][SEARCH]["get"]["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|param| param["name"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(fields.len(), 9);
    assert_eq!(
        spec["paths"][CATALOG]["get"]["parameters"][0]["name"],
        "limit"
    );

    for limit in 1..=100 {
        let text = limit.to_string();
        let (status, count) = campaign.catalog(&[("limit", &text)], "limit control").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(count, limit.min(campaign.catalog_ids.len()));
    }
    for value in ["0", "101", "-1", "", "a", "\0", "18446744073709551616"] {
        let (status, _) = campaign.catalog(&[("limit", value)], "invalid limit").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    for sort in ["oldest", "newest", "title", "author"] {
        let query = [
            ("q", TERM),
            ("sort", sort),
            ("limit", "100"),
            ("include_total", "true"),
        ];
        let (status, page) = campaign.search(&query, "positive search control").await;
        assert_eq!(status, StatusCode::OK);
        assert!(page["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == "1"));
        assert!(page["total"].as_u64().unwrap() >= 1);
    }
    for query in [
        vec![("q", TERM), ("limit", "0")],
        vec![("q", TERM), ("limit", "101")],
        vec![("q", TERM), ("language", "bad!lang")],
        vec![("q", TERM), ("genre", "bad\nvalue")],
        vec![("q", TERM), ("after", "01")],
        vec![("q", TERM), ("sort", "unsupported")],
        vec![("q", TERM), ("include_total", "true"), ("after", "1")],
        vec![("q", TERM), ("unknown", "1")],
        vec![("q", TERM), ("q", TERM)],
    ] {
        let (status, _) = campaign.search(&query, "invalid search control").await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{query:?}");
    }

    let mut successes = [0_usize; 2];
    let mut rejected = [0_usize; 2];
    for seed in SEEDS {
        let mut generator = Generator(seed);
        for case in 0..128 {
            let label = format!("seed={seed:#018x} case={case}");
            let value = generator.value();
            let catalog_query = if case % 5 == 0 {
                vec![("limit", "20"), ("limit", value.as_str())]
            } else {
                vec![("limit", value.as_str())]
            };
            let (status, _) = campaign.catalog(&catalog_query, &label).await;
            if status == StatusCode::OK {
                successes[0] += 1;
            } else {
                rejected[0] += 1;
            }

            let field = fields[case % fields.len()];
            let mut query = vec![("q", TERM), ("sort", "oldest")];
            query.retain(|(key, _)| *key != field);
            query.push((field, value.as_str()));
            if case % 7 == 0 {
                query.push((field, "1"));
            }
            let (status, _) = campaign.search(&query, &label).await;
            if status == StatusCode::OK {
                successes[1] += 1;
            } else {
                rejected[1] += 1;
            }
        }
    }
    assert!(successes.iter().all(|count| *count > 0));
    assert!(rejected.iter().all(|count| *count > 0));
    assert_eq!(
        successes.iter().sum::<usize>() + rejected.iter().sum::<usize>(),
        512
    );
    assert_eq!(public_ids(&url, false), campaign.catalog_ids);
    assert_eq!(public_ids(&url, true), campaign.search_ids);
    println!("FUZZ-02B1: generated=512 controls=120 success={successes:?} rejected={rejected:?}");

    // Retain the original failing case and cover both lexical sort directions.
    for sort in ["title", "author"] {
        for key in ["00", "0061", "6100", "610062", "d18f00e4b9a6"] {
            let cursor = format!("{sort}.{key}.1");
            let (status, _) = campaign
                .search(&[("sort", sort), ("after", &cursor)], "cursor NUL control")
                .await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
        }
    }
    server.abort();
    println!("FUZZ-02B1: all cursor controls passed; total requests=642");
}

#[tokio::test]
#[ignore = "requires disposable tor_ci and pinned Schemathesis virtual environment"]
async fn api_fuzz_public_pg_schema() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated PostgreSQL");
    assert!(
        url == "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci",
        "refuse any non-fixture database URL"
    );
    let python = std::env::var_os("TOR_API_FUZZ_PYTHON").expect("pinned fuzz Python");
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/api_fuzz_schemathesis.py");
    let catalog_ids = public_ids(&url, false);
    let search_ids = public_ids(&url, true);
    for ids in [&catalog_ids, &search_ids] {
        assert!(ids.contains(&1) && !ids.contains(&2) && !ids.contains(&3));
    }

    let catalog = PgCatalog::connect(&url).await.unwrap();
    let app = tor_web::router_with_postgres(catalog);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let campaign = Campaign {
        client: Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap(),
        origin: Url::parse(&origin).unwrap(),
        catalog_ids,
        search_ids,
    };
    let (status, count) = campaign.catalog(&[("limit", "1")], "schema control").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(count, 1);
    let (status, page) = campaign.search(&[("q", TERM)], "schema control").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!page["items"].as_array().unwrap().is_empty());

    let result = tokio::task::spawn_blocking(move || {
        std::process::Command::new(python)
            .arg(script)
            .arg(origin)
            .status()
    })
    .await
    .expect("schema runner task")
    .expect("schema runner process");
    server.abort();
    assert_eq!(public_ids(&url, false), campaign.catalog_ids);
    assert_eq!(public_ids(&url, true), campaign.search_ids);
    assert!(result.success(), "Schemathesis failed: {result}");
}
