use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Network {
    Isp,
    Hosting,
    Mixed,
    Organization,
    #[default]
    Unknown,
}

/// Local operator estimates. IPinfo Lite does not supply these labels.
pub struct Networks(BTreeMap<u32, Network>);

impl Networks {
    pub fn parse(json: &str) -> serde_json::Result<Self> {
        serde_json::from_str(json).map(Self)
    }
    pub fn classify(&self, asn: Option<u32>) -> Network {
        asn.and_then(|number| self.0.get(&number))
            .copied()
            .unwrap_or_default()
    }
}
impl Default for Networks {
    fn default() -> Self {
        Self::parse(include_str!(
            "../../../../ops/security/asn-classification.json"
        ))
        .expect("bundled network map must be valid")
    }
}
