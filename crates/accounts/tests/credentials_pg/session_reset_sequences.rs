//! FUZZ-10C: model-based state sequences against the real PostgreSQL repositories.
//! This is bounded integration evidence, not coverage-guided fuzzing.
use std::{
    num::NonZeroU32,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tor_accounts::{
    domain::access_audit::{LoginAuditContext, LoginEventKind, UserAgentFamily},
    repositories::PgAccounts,
    services::security::session_token_digest,
};

const CI_URL: &str = "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci";
const ORIGINAL: &str = "$argon2id$fixture";
const STALE: &str = "$argon2id$never-current";
const TTL: u32 = 3600;
const SEEDS: [u64; 2] = [0x544f_522d_5345_5353, 0x9e37_79b9_7f4a_7c15];

struct Session {
    digest: [u8; 32],
    id: String,
    live: bool,
}

struct Reset {
    digest: [u8; 32],
    live: bool,
}

struct Scenario {
    accounts: PgAccounts,
    label: String,
    owner: i64,
    foreign: i64,
    foreign_session: Session,
    sessions: Vec<Session>,
    resets: Vec<Reset>,
    hash: String,
    serial: usize,
}

impl Scenario {
    async fn create(accounts: PgAccounts, label: String) -> Self {
        let first = session_token_digest(&format!("{label}-owner"));
        let outsider = session_token_digest(&format!("{label}-foreign"));
        let ttl = NonZeroU32::new(TTL).unwrap();
        let owner = accounts
            .register_with_session(
                &format!("{label}-a@example.invalid"),
                "Synthetic owner",
                ORIGINAL,
                &first,
                ttl,
            )
            .await
            .unwrap();
        let foreign = accounts
            .register_with_session(
                &format!("{label}-b@example.invalid"),
                "Synthetic outsider",
                ORIGINAL,
                &outsider,
                ttl,
            )
            .await
            .unwrap();
        let session = Self::session(&accounts, first).await;
        let foreign_session = Self::session(&accounts, outsider).await;
        Self {
            accounts,
            label,
            owner,
            foreign,
            foreign_session,
            sessions: vec![session],
            resets: Vec::new(),
            hash: ORIGINAL.to_owned(),
            serial: 0,
        }
    }

    async fn session(accounts: &PgAccounts, digest: [u8; 32]) -> Session {
        let id = sqlx::query_scalar("SELECT session_id::text FROM sessions WHERE token_hash=$1")
            .bind(digest.as_slice())
            .fetch_one(accounts.pool())
            .await
            .unwrap();
        Session {
            digest,
            id,
            live: true,
        }
    }

    fn next_digest(&mut self, kind: &str) -> [u8; 32] {
        self.serial += 1;
        session_token_digest(&format!("{}-{kind}-{}", self.label, self.serial))
    }

    async fn login(&mut self, valid: bool) {
        let digest = self.next_digest("login");
        let proof = if valid { self.hash.as_str() } else { STALE };
        let audit = LoginAuditContext {
            verified_ip: None,
            agent_family: UserAgentFamily::Unknown,
            event_kind: LoginEventKind::PasswordLogin,
        };
        let accepted = self
            .accounts
            .insert_verified_session(
                self.owner,
                proof,
                &digest,
                NonZeroU32::new(TTL).unwrap(),
                audit,
            )
            .await
            .unwrap();
        assert_eq!(accepted, valid);
        if accepted {
            self.sessions
                .push(Self::session(&self.accounts, digest).await);
        } else {
            assert_eq!(
                self.accounts.active_session_user(&digest).await.unwrap(),
                None
            );
            let exists: bool =
                sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sessions WHERE token_hash=$1)")
                    .bind(digest.as_slice())
                    .fetch_one(self.accounts.pool())
                    .await
                    .unwrap();
            assert!(!exists);
        }
    }

    async fn renew(&self, index: usize) {
        let session = &self.sessions[index];
        let age = self
            .accounts
            .renew_session_on_activity(&session.digest)
            .await
            .unwrap();
        assert_eq!(age.is_some(), session.live);
        if let Some(age) = age {
            assert!((1..=2_592_000).contains(&age));
        }
    }

    // Only the synthetic row's clock is changed; production expiry checks run next.
    async fn expire_session(&mut self, index: usize) {
        let session = &mut self.sessions[index];
        if session.live {
            let changed = sqlx::query(
                "UPDATE sessions SET created_at=now()-INTERVAL '2 days',
                 expires_at=now()-INTERVAL '1 day' WHERE user_id=$1 AND token_hash=$2",
            )
            .bind(self.owner)
            .bind(session.digest.as_slice())
            .execute(self.accounts.pool())
            .await
            .unwrap();
            assert_eq!(changed.rows_affected(), 1);
            session.live = false;
        }
    }

    async fn revoke(&mut self, actor: usize, target: usize, valid: bool, foreign: bool) {
        let requester = &self.sessions[actor];
        let selected = if foreign {
            &self.foreign_session
        } else {
            &self.sessions[target]
        };
        let permitted = requester.live && selected.live && valid && !foreign;
        let expected = permitted.then_some(actor == target);
        let proof = if valid { self.hash.as_str() } else { STALE };
        let actual = self
            .accounts
            .revoke_owned_session(self.owner, &requester.digest, &selected.id, proof)
            .await
            .unwrap();
        assert_eq!(actual, expected);
        if permitted {
            self.sessions[target].live = false;
        }
    }

    async fn revoke_others(&mut self, actor: usize, valid: bool) {
        let requester = &self.sessions[actor];
        let permitted = requester.live && valid;
        let count = self
            .sessions
            .iter()
            .enumerate()
            .filter(|(index, session)| *index != actor && session.live)
            .count();
        let proof = if valid { self.hash.as_str() } else { STALE };
        let actual = self
            .accounts
            .revoke_other_owned_sessions(self.owner, &requester.digest, proof)
            .await
            .unwrap();
        assert_eq!(actual, permitted.then_some(u64::try_from(count).unwrap()));
        if permitted {
            for (index, session) in self.sessions.iter_mut().enumerate() {
                if index != actor {
                    session.live = false;
                }
            }
        }
    }

    async fn issue(&mut self, valid: bool) {
        let digest = self.next_digest("reset");
        let proof = if valid { self.hash.as_str() } else { STALE };
        assert_eq!(
            self.accounts
                .issue_password_reset(self.owner, proof, &digest)
                .await
                .unwrap(),
            valid,
        );
        if valid {
            for reset in &mut self.resets {
                reset.live = false;
            }
        }
        self.resets.push(Reset {
            digest,
            live: valid,
        });
    }

    async fn expire_reset(&mut self, index: usize) {
        let reset = &mut self.resets[index];
        if reset.live {
            let changed = sqlx::query(
                "UPDATE password_reset_tokens SET created_at=now()-INTERVAL '2 hours',
                 expires_at=now()-INTERVAL '1 hour' WHERE user_id=$1 AND token_hash=$2",
            )
            .bind(self.owner)
            .bind(reset.digest.as_slice())
            .execute(self.accounts.pool())
            .await
            .unwrap();
            assert_eq!(changed.rows_affected(), 1);
            reset.live = false;
        }
    }

    async fn consume(&mut self, index: usize) {
        self.serial += 1;
        let next = format!("$argon2id$synthetic-{}", self.serial);
        let accepted = self
            .accounts
            .consume_password_reset(&self.resets[index].digest, &next)
            .await
            .unwrap();
        assert_eq!(accepted, self.resets[index].live);
        if accepted {
            self.hash = next;
            for session in &mut self.sessions {
                session.live = false;
            }
            for reset in &mut self.resets {
                reset.live = false;
            }
        }
    }

    async fn verify(&self) {
        assert_eq!(
            self.accounts
                .password_hash_for_user(self.owner)
                .await
                .unwrap()
                .as_deref(),
            Some(self.hash.as_str()),
        );
        for session in &self.sessions {
            assert_eq!(
                self.accounts
                    .active_session_user(&session.digest)
                    .await
                    .unwrap(),
                session.live.then_some(self.owner),
            );
        }
        let mut actual: Vec<_> = self
            .accounts
            .list_active_sessions(self.owner, &self.sessions[0].digest)
            .await
            .unwrap()
            .into_iter()
            .map(|session| session.id)
            .collect();
        let mut expected: Vec<_> = self
            .sessions
            .iter()
            .filter(|session| session.live)
            .map(|session| session.id.clone())
            .collect();
        actual.sort_unstable();
        expected.sort_unstable();
        assert_eq!(actual, expected);
        for reset in &self.resets {
            assert_eq!(
                self.accounts
                    .live_reset_password_hash(&reset.digest)
                    .await
                    .unwrap()
                    .as_deref(),
                reset.live.then_some(self.hash.as_str()),
            );
        }
        assert_eq!(
            self.accounts
                .active_session_user(&self.foreign_session.digest)
                .await
                .unwrap(),
            Some(self.foreign),
        );
        assert_eq!(
            self.accounts
                .password_hash_for_user(self.foreign)
                .await
                .unwrap()
                .as_deref(),
            Some(ORIGINAL),
        );
    }

    async fn prelude(&mut self) {
        self.login(true).await;
        self.verify().await;
        self.renew(0).await;
        self.verify().await;
        self.revoke(0, 1, true, true).await;
        self.verify().await;
        self.revoke(0, 1, false, false).await;
        self.verify().await;
        self.revoke(0, 1, true, false).await;
        self.verify().await;
        self.renew(1).await;
        self.verify().await;
        self.issue(true).await;
        self.verify().await;
        self.issue(true).await;
        self.verify().await;
        self.consume(0).await;
        self.verify().await;
        self.consume(1).await;
        self.verify().await;
        self.consume(1).await;
        self.verify().await;
        self.login(false).await;
        self.verify().await;
        self.login(true).await;
        self.verify().await;
        self.login(true).await;
        self.verify().await;
        self.revoke_others(2, false).await;
        self.verify().await;
        self.revoke_others(2, true).await;
        self.verify().await;
        self.expire_session(2).await;
        self.verify().await;
        self.renew(2).await;
        self.verify().await;
        self.issue(true).await;
        self.verify().await;
        self.expire_reset(2).await;
        self.verify().await;
        self.consume(2).await;
        self.verify().await;
        self.issue(false).await;
        self.verify().await;
        self.login(true).await;
        self.verify().await;
        self.revoke(4, 4, true, false).await;
        self.verify().await;
    }

    async fn generated(&mut self, mut seed: u64) {
        for step in 0..24 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let byte = seed.to_le_bytes();
            let actor = usize::from(byte[1]) % self.sessions.len();
            let target = usize::from(byte[2]) % self.sessions.len();
            let reset = usize::from(byte[3]) % self.resets.len();
            let valid = byte[4] & 1 == 0;
            let foreign = byte[5] & 1 == 0;
            let command = byte[0] % 8;
            eprintln!("FUZZ-10C step={step} command={command}");
            match command {
                0 => self.login(valid).await,
                1 => self.renew(actor).await,
                2 => self.expire_session(target).await,
                3 => self.revoke(actor, target, valid, foreign).await,
                4 => self.revoke_others(actor, valid).await,
                5 => self.issue(valid).await,
                6 => self.expire_reset(reset).await,
                _ => self.consume(reset).await,
            }
            self.verify().await;
        }
    }
}

#[tokio::test]
#[ignore = "requires exact disposable tor_ci PostgreSQL"]
async fn fuzz_10c_session_reset_state_sequences_pg() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated database URL");
    assert!(url == CI_URL, "refuse every non-fixture database");
    tokio::time::timeout(Duration::from_secs(60), async {
        let pool = sqlx::PgPool::connect(&url).await.unwrap();
        let accounts = PgAccounts::from_pool(pool.clone());
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        for (index, seed) in SEEDS.into_iter().enumerate() {
            eprintln!("FUZZ-10C seed={seed:016x}");
            let mut scenario =
                Scenario::create(accounts.clone(), format!("fuzz10c-{nonce}-{index}")).await;
            scenario.verify().await;
            scenario.prelude().await;
            scenario.generated(seed).await;
        }
        pool.close().await;
    })
    .await
    .expect("bounded synthetic state campaign");
    println!("FUZZ-10C_OK sequences=2 generated_commands=48 prelude_commands=48");
}
