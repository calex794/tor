//! One explicit selected reader assembly for current, saved, purchased and Layer editions.
use super::{
    with_encrypted_layer_asset_source, with_encrypted_layer_source, with_selected_reader_and_assets,
};
use axum::Router;
use std::sync::Arc;
use tor_accounts::repositories::PgAccounts;
use tor_contracts::paid_delivery::{VerifiedAssetSourcePort, VerifiedChapterSourcePort};

#[derive(Clone)]
pub struct VerifiedReaderRuntime {
    text: Arc<dyn VerifiedChapterSourcePort>,
    assets: Arc<dyn VerifiedAssetSourcePort>,
}

impl VerifiedReaderRuntime {
    pub fn new(
        (text, assets): (
            Arc<dyn VerifiedChapterSourcePort>,
            Arc<dyn VerifiedAssetSourcePort>,
        ),
    ) -> Self {
        Self { text, assets }
    }

    /// Attach to the authorized PAID and FREE routes without enabling
    /// tariff work or the independent archive capability. Selected mode
    /// never mounts a direct encrypted SINGLE bearer grant.
    pub fn attach(
        self,
        app: Router,
        accounts: PgAccounts,
        (secure, origin): (bool, String),
    ) -> Router {
        let app = crate::with_paid_verified_source(app, self.text.clone());
        let app = crate::with_paid_verified_asset_source(app, self.assets.clone());
        let app = with_encrypted_layer_source(app, self.text.clone());
        let app = with_encrypted_layer_asset_source(app, self.assets.clone());
        with_selected_reader_and_assets(app, accounts, secure, origin, (self.text, self.assets))
    }
}
