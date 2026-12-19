//! Disposable PostgreSQL fault injection; always release the lock on drop.
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
};

pub(super) enum LockTable {
    Campaigns,
    Policy,
}

pub(super) struct LockedStorage {
    child: Child,
    input: ChildStdin,
}
impl LockedStorage {
    pub(super) fn acquire(url: &str, table: LockTable) -> Self {
        assert!(url.starts_with("postgresql://tor_app:") && url.contains("@127.0.0.1:5432/tor_ci"));
        let statement = match table {
            LockTable::Campaigns => "BEGIN; LOCK TABLE editorial_campaigns IN ACCESS EXCLUSIVE MODE; SELECT 'editorial-locked';",
            LockTable::Policy => "BEGIN; LOCK TABLE home_policy_revisions IN ACCESS EXCLUSIVE MODE; SELECT 'editorial-locked';",
        };
        let mut child=Command::new("psql").env("PGOPTIONS","-c statement_timeout=5000 -c lock_timeout=2000 -c idle_in_transaction_session_timeout=10000")
            .args(["-XAtq","-v","ON_ERROR_STOP=1","--dbname",url]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut input = child.stdin.take().unwrap();
        writeln!(input, "{statement}").unwrap();
        input.flush().unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(line.trim(), "editorial-locked");
        Self { child, input }
    }
}
impl Drop for LockedStorage {
    fn drop(&mut self) {
        let _ = writeln!(self.input, "ROLLBACK;\n\\q");
        let _ = self.input.flush();
        let _ = self.child.wait();
    }
}
