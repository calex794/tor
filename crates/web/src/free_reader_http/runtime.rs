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
    hybrid: Option<(Arc<dyn SelectedSingleDeliveryPort>, String)>,
}

impl VerifiedReaderRuntime {
    pub fn new(
        (text, assets): (
            Arc<dyn VerifiedChapterSourcePort>,
            Arc<dyn VerifiedAssetSourcePort>,
        ),
    ) -> Self {
        Self {
            text,
            assets,
            hybrid: None,
        }
    }

    /// The default selected runtime remains unchanged unless explicitly
    /// configured. A hybrid reader must share the same paid S3 origin.
    pub fn with_direct_single(
        mut self,
        direct: Arc<dyn SelectedSingleDeliveryPort>,
        s3_origin: String,
    ) -> Result<Self, &'static str> {
        if !super::valid_reader_s3_origin(&s3_origin) {
            return Err("Invalid encrypted FREE S3 public origin");
        }
        self.hybrid = Some((direct, s3_origin));
        Ok(self)
    }

    pub fn direct_single_enabled(&self) -> bool {
        self.hybrid.is_some()
    }

    pub fn attach_configured(
        mut self,
        app: Router,
        accounts: PgAccounts,
        context: (bool, String),
    ) -> Result<Router, &'static str> {
        match self.hybrid.take() {
            Some((direct, s3_origin)) => {
                self.attach_hybrid(app, accounts, context, direct, s3_origin)
            }
            None => Ok(self.attach(app, accounts, context)),
        }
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
