//! Exact disposable service resource sources, not host-wide estimates.
use super::{resources, PgCatalog};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

pub(super) struct Probe {
    pg_cgroup: PathBuf,
    minio_pid: u32,
}

#[derive(Clone, Copy)]
struct Sample {
    pg_cpu_us: u64,
    pg_memory_bytes: u64,
    minio_cpu_ticks: u64,
    minio_rss_kib: u64,
}

fn counter(text: &str, key: &str) -> u64 {
    text.lines()
        .find_map(|line| {
            let (name, value) = line.split_once(' ')?;
            (name == key).then(|| value.trim().parse::<u64>().unwrap())
        })
        .unwrap()
}

impl Probe {
    pub(super) fn discover() -> Self {
        assert_eq!(env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
        assert_eq!(
            env::var("TOR_TEST_S3_ENDPOINT").as_deref(),
            Ok("http://127.0.0.1:9000")
        );
        let id = env::var("TOR_CI_PG_CONTAINER_ID").unwrap();
        assert_eq!(id.len(), 64);
        assert!(id.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let inspected = Command::new("docker")
            .args(["inspect", "--format", "{{.State.Pid}}", &id])
            .output()
            .unwrap();
        assert!(
            inspected.status.success(),
            "cannot inspect disposable PostgreSQL service"
        );
        let pid: u32 = String::from_utf8(inspected.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(pid > 1);
        let membership = fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap();
        let relative = membership
            .lines()
            .find_map(|line| line.strip_prefix("0::/"))
            .unwrap();
        assert!(!relative.is_empty(), "refusing host-wide cgroup");
        let root = Path::new("/sys/fs/cgroup");
        let pg_cgroup = root.join(relative).canonicalize().unwrap();
        assert!(pg_cgroup.starts_with(root) && pg_cgroup != root);
        let runner = PathBuf::from(env::var_os("RUNNER_TEMP").unwrap())
            .canonicalize()
            .unwrap();
        let minio_pid: u32 = fs::read_to_string(runner.join("tor-paid-minio.pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(minio_pid > 1);
        let executable = fs::read_link(format!("/proc/{minio_pid}/exe")).unwrap();
        assert_eq!(executable.parent(), Some(runner.as_path()));
        assert!(executable
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("minio.linux-amd64.RELEASE."));
        let probe = Self {
            pg_cgroup,
            minio_pid,
        };
        let initial = probe.sample();
        assert!(initial.pg_memory_bytes > 0 && initial.minio_rss_kib > 0);
        probe
    }

    fn sample(&self) -> Sample {
        let cpu = fs::read_to_string(self.pg_cgroup.join("cpu.stat")).unwrap();
        let memory = fs::read_to_string(self.pg_cgroup.join("memory.current")).unwrap();
        let minio = resources(self.minio_pid);
        Sample {
            pg_cpu_us: counter(&cpu, "usage_usec"),
            pg_memory_bytes: memory.trim().parse().unwrap(),
            minio_cpu_ticks: minio.cpu_ticks,
            minio_rss_kib: minio.rss_kib,
        }
    }
}

type Stats = (i64, i64, i64, i64, i64, i64, i64, String);

async fn stats(catalog: &PgCatalog) -> Stats {
    sqlx::query_as(
        "SELECT xact_commit,xact_rollback,blks_read,blks_hit,temp_bytes,tup_updated,
                deadlocks,pg_current_wal_insert_lsn()::text
         FROM pg_stat_database WHERE datname=current_database()",
    )
    .fetch_one(&catalog.pool())
    .await
    .unwrap()
}

fn delta(before: i64, after: i64) -> i64 {
    assert!(after >= before, "database statistic reset during witness");
    after - before
}

pub(super) struct Window {
    initial: Sample,
    pg_peak_bytes: u64,
    minio_peak_rss_kib: u64,
    stats: Stats,
}

impl Window {
    pub(super) async fn start(probe: &Probe, catalog: &PgCatalog) -> Self {
        let stats = stats(catalog).await;
        let initial = probe.sample();
        Self {
            initial,
            pg_peak_bytes: initial.pg_memory_bytes,
            minio_peak_rss_kib: initial.minio_rss_kib,
            stats,
        }
    }

    fn observe(&mut self, sample: Sample) {
        self.pg_peak_bytes = self.pg_peak_bytes.max(sample.pg_memory_bytes);
        self.minio_peak_rss_kib = self.minio_peak_rss_kib.max(sample.minio_rss_kib);
    }

    pub(super) fn sample(&mut self, probe: &Probe) {
        self.observe(probe.sample());
    }

    pub(super) async fn finish(mut self, probe: &Probe, catalog: &PgCatalog) -> Report {
        let end = probe.sample();
        self.observe(end);
        let after = stats(catalog).await;
        let wal_bytes: i64 =
            sqlx::query_scalar("SELECT pg_wal_lsn_diff($2::text::pg_lsn,$1::text::pg_lsn)::bigint")
                .bind(&self.stats.7)
                .bind(&after.7)
                .fetch_one(&catalog.pool())
                .await
                .unwrap();
        assert!(wal_bytes >= 0);
        Report {
            pg_cpu_us: end.pg_cpu_us.checked_sub(self.initial.pg_cpu_us).unwrap(),
            pg_peak_bytes: self.pg_peak_bytes,
            minio_cpu_ticks: end
                .minio_cpu_ticks
                .checked_sub(self.initial.minio_cpu_ticks)
                .unwrap(),
            minio_peak_rss_kib: self.minio_peak_rss_kib,
            commits: delta(self.stats.0, after.0),
            rollbacks: delta(self.stats.1, after.1),
            blocks_read: delta(self.stats.2, after.2),
            blocks_hit: delta(self.stats.3, after.3),
            temp_bytes: delta(self.stats.4, after.4),
            tuples_updated: delta(self.stats.5, after.5),
            deadlocks: delta(self.stats.6, after.6),
            wal_bytes,
        }
    }
}

pub(super) struct Report {
    pg_cpu_us: u64,
    pg_peak_bytes: u64,
    minio_cpu_ticks: u64,
    minio_peak_rss_kib: u64,
    commits: i64,
    rollbacks: i64,
    blocks_read: i64,
    blocks_hit: i64,
    temp_bytes: i64,
    tuples_updated: i64,
    deadlocks: i64,
    wal_bytes: i64,
}

impl Report {
    pub(super) fn print(&self, phase: &str) {
        println!(
            "DROP_U_TARIFF_READER_RESOURCES_OK phase={phase} pg_cpu_us={} pg_peak_cgroup_bytes={} minio_cpu_ticks={} minio_peak_rss_kib={} commits={} rollbacks={} blocks_read={} blocks_hit={} temp_bytes={} tuples_updated={} deadlocks={} wal_bytes={}",
            self.pg_cpu_us,
            self.pg_peak_bytes,
            self.minio_cpu_ticks,
            self.minio_peak_rss_kib,
            self.commits,
            self.rollbacks,
            self.blocks_read,
            self.blocks_hit,
            self.temp_bytes,
            self.tuples_updated,
            self.deadlocks,
            self.wal_bytes,
        );
    }
}

#[test]
fn exact_cgroup_cpu_counter() {
    assert_eq!(
        counter("usage_usec 123\nuser_usec 100\nsystem_usec 23\n", "usage_usec"),
        123
    );
}
