//! Durable file-import job state returned by the G-owned repository.
#[derive(Debug, Clone)]
pub struct ChapterImportClaim {
    pub job_id: i64,
    /// Opaque server-created HTTP trace; not a job, user, or content identifier.
    pub parent_trace_id: Option<u128>,
    pub book_id: i64,
    pub actor_id: i64,
    pub command_key: String,
    pub source_key: String,
    pub source_filename: String,
    pub source_sha256: Vec<u8>,
    pub source_bytes: i64,
    pub approved_fingerprint: Vec<u8>,
    pub expected_chapter_count: i32,
    pub attempts: i32,
    pub epoch: i64,
}

/// Private source metadata returned only after a fenced terminal transition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalImportSource {
    pub key: String,
    pub filename: String,
    pub sha256: Vec<u8>,
    pub bytes: i64,
}

impl From<&ChapterImportClaim> for TerminalImportSource {
    fn from(claim: &ChapterImportClaim) -> Self {
        Self {
            key: claim.source_key.clone(),
            filename: claim.source_filename.clone(),
            sha256: claim.source_sha256.clone(),
            bytes: claim.source_bytes,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterImportStatus {
    pub status: String,
    pub attempts: i32,
    pub saved_count: i32,
    pub error_code: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportJobsError {
    Invalid,
    Conflict,
    Missing,
    Unavailable,
}

/// Result of a nonblocking, same-epoch heartbeat. Busy is not renewal:
/// an exclusive job lock may belong to the atomic final writer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportLease {
    Renewed,
    Busy,
    Succeeded,
    Failed,
    Retried,
    Lost,
}
