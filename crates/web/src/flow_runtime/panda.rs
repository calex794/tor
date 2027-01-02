//! Opt-in private Unix listener on the existing bounded PostgreSQL pool.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use std::{
    os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt},
    path::PathBuf,
};
use tokio::{net::UnixListener, task::JoinHandle};
use tor_accounts::repositories::PgAccounts;
use tor_ingest::{
    repositories::panda_inbox::PgPandaInbox,
    services::panda_inbox::{EnvelopeKey, PandaInbox},
};
use zeroize::Zeroizing;

struct SocketGuard {
    path: PathBuf,
    dev: u64,
    ino: u64,
}

impl Drop for SocketGuard {
    fn drop(&mut self) {
        if let Ok(meta) = std::fs::symlink_metadata(&self.path)
            && meta.file_type().is_socket()
            && meta.dev() == self.dev
            && meta.ino() == self.ino
        {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

pub(super) fn from_env(accounts: Option<&PgAccounts>) -> Option<JoinHandle<()>> {
    match prepare(accounts) {
        Ok(task) => task,
        Err(reason) => {
            // A disabled or broken private integration must not take down TOR.
            tracing::warn!(reason, "Panda private inbox disabled");
            None
        }
    }
}

fn prepare(accounts: Option<&PgAccounts>) -> Result<Option<JoinHandle<()>>, &'static str> {
    match std::env::var("TOR_PANDA_INBOX_ENABLED").as_deref() {
        Ok("0") | Err(std::env::VarError::NotPresent) => return Ok(None),
        Ok("1") => {}
        _ => return Err("invalid enable flag"),
    }
    if std::env::var("TOR_AUTH_ENABLED").as_deref() != Ok("1") {
        return Err("authenticated TOR required");
    }
    let accounts = accounts.ok_or("PostgreSQL required")?;
    let encoded = Zeroizing::new(
        std::env::var("TOR_PANDA_INBOX_KEY_V1").map_err(|_| "missing envelope key")?,
    );
    let decoded = Zeroizing::new(
        URL_SAFE_NO_PAD
            .decode(encoded.as_bytes())
            .map_err(|_| "invalid envelope key")?,
    );
    let key = EnvelopeKey::new(
        decoded
            .as_slice()
            .try_into()
            .map_err(|_| "invalid envelope key")?,
    )
    .map_err(|_| "invalid envelope key")?;
    let path = PathBuf::from(
        std::env::var_os("TOR_PANDA_INBOX_SOCKET").ok_or("missing private socket path")?,
    );
    if !path.is_absolute()
        || path.file_name().and_then(|name| name.to_str()) != Some("panda-inbox.sock")
    {
        return Err("invalid private socket path");
    }
    // A trusted operator owns the directory. Group may traverse, not write;
    // other users have no access. Never unlink an existing socket on startup.
    let parent = path.parent().ok_or("invalid socket directory")?;
    let meta = std::fs::symlink_metadata(parent).map_err(|_| "missing socket directory")?;
    if !meta.is_dir() || meta.permissions().mode() & 0o027 != 0 {
        return Err("socket directory must be private and not group-writable");
    }
    let listener = UnixListener::bind(&path).map_err(|_| "private socket bind failed")?;
    let meta = std::fs::symlink_metadata(&path).map_err(|_| "private socket metadata failed")?;
    let guard = SocketGuard {
        path,
        dev: meta.dev(),
        ino: meta.ino(),
    };
    std::fs::set_permissions(&guard.path, std::fs::Permissions::from_mode(0o660))
        .map_err(|_| "private socket permissions failed")?;
    let service = PandaInbox::new(PgPandaInbox::new(accounts.pool().clone()), key);
    let app = crate::panda_inbox_http::private_router(service);
    Ok(Some(tokio::spawn(async move {
        let _guard = guard;
        if axum::serve(listener, app).await.is_err() {
            tracing::warn!("Panda private inbox listener stopped");
        }
    })))
}
