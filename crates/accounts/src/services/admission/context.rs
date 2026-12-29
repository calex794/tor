//! One task-scoped callback for existing, authoritative PostgreSQL lookups.
//! Spawned jobs, other requests and ordinary DB callers cannot inherit it.
use super::{Admission, Digest};
use std::{future::Future, net::IpAddr};

struct Context {
    gate: Admission,
    network: Option<IpAddr>,
}

tokio::task_local! {
    static CURRENT: Context;
}

impl Admission {
    pub async fn scope<F: Future>(&self, network: Option<IpAddr>, work: F) -> F::Output {
        let context = Context {
            gate: self.clone(),
            network,
        };
        CURRENT.scope(context, work).await
    }
}

pub fn verified(digest: Digest, account: Option<i64>) {
    let _ = CURRENT.try_with(|ctx| ctx.gate.verified(digest, account, ctx.network));
}

pub fn forget_account(id: i64) {
    let _ = CURRENT.try_with(|ctx| ctx.gate.forget_account(id));
}
