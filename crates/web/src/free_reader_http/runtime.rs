//! One explicit reader assembly for current, saved, purchased and Layer editions.
use super::{
    with_encrypted_layer_asset_source, with_encrypted_layer_source,
    with_encrypted_single_reader_and_assets,
};
use axum::Router;
use std::sync::Arc;
use tor_accounts::repositories::PgAccounts;
use tor_contracts::paid_delivery::{
    PrivateObjectDeliveryPort, VerifiedAssetSourcePort, VerifiedChapterSourcePort,
};

#[derive(Clone)]
pub struct VerifiedReaderRuntime {
    signer: Arc<dyn PrivateObjectDeliveryPort>,
    s3_origin: String,
    text: Arc<dyn VerifiedChapterSourcePort>,
    assets: Arc<dyn VerifiedAssetSourcePort>,
}

impl VerifiedReaderRuntime {
    pub fn new(
        signer: Arc<dyn PrivateObjectDeliveryPort>,
        s3_origin: String,
        (text, assets): (
            Arc<dyn VerifiedChapterSourcePort>,
            Arc<dyn VerifiedAssetSourcePort>,
        ),
    ) -> Self {
        Self {
            signer,
            s3_origin,
            text,
            assets,
        }
    }

    /// The base app must already contain the authenticated PAID and FREE
    /// routes. Existing rights and optional archive configuration stay intact.
    /// No tariff mutation or background work is enabled by this assembly.
    pub fn attach(
        self,
        app: Router,
        accounts: PgAccounts,
        (secure, origin): (bool, String),
    ) -> Result<Router, &'static str> {
        let app = with_encrypted_single_reader_and_assets(
            app,
            accounts,
            secure,
            origin,
            self.signer,
            self.s3_origin,
            (self.text.clone(), self.assets.clone()),
        )?;
        let app = crate::with_paid_verified_source(app, self.text.clone());
        let app = crate::with_paid_verified_asset_source(app, self.assets.clone());
        let app = with_encrypted_layer_source(app, self.text);
        Ok(with_encrypted_layer_asset_source(app, self.assets))
    }
}
