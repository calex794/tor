//! One explicit selected reader assembly for current, saved, purchased and Layer editions.
use super::{
    with_encrypted_layer_asset_source, with_encrypted_layer_source, with_selected_reader_and_assets,
};
use axum::Router;
use std::sync::Arc;
use tor_accounts::repositories::PgAccounts;
use tor_contracts::paid_delivery::{
    SelectedSingleDeliveryPort, VerifiedAssetSourcePort, VerifiedChapterSourcePort,
};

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

    /// Opt-in hybrid transport. Internal selected sources, tariff/SEO users
    /// and existing archive authority remain independent of public delivery.
    /// The caller must pass the same configured private S3 origin as PAID.
    pub fn attach_hybrid(
        self,
        app: Router,
        accounts: PgAccounts,
        (secure, origin): (bool, String),
        direct: Arc<dyn SelectedSingleDeliveryPort>,
        s3_origin: String,
    ) -> Result<Router, &'static str> {
        let app = crate::paid_grants_http::with_paid_hybrid_source(
            app,
            self.text.clone(),
            direct.clone(),
        );
        let app = crate::with_paid_verified_asset_source(app, self.assets.clone());
        let app = with_encrypted_layer_source(app, self.text.clone());
        let app = with_encrypted_layer_asset_source(app, self.assets.clone());
        super::encrypted_single::with_hybrid_reader_and_assets(
            app,
            accounts,
            (secure, origin),
            (self.text, self.assets),
            direct,
            s3_origin,
        )
    }
}
