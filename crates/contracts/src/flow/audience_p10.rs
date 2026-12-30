//! Explicit p10 comparison adapter over the resource-first shared HLL.
//! Legacy v2 sketches are not interoperable; no production sketches were stored.
use super::reach_sketch::ReachSketch;

const P: u8 = 10;
const DOMAIN_PREFIX: u64 = 0x4155_4400_0000_0000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scope {
    namespace: u8,
    epoch: u32,
}

impl Scope {
    pub fn new(namespace: u8, epoch: u32) -> Option<Self> {
        (matches!(namespace, 1 | 2) && epoch != 0).then_some(Self { namespace, epoch })
    }

    /// Namespace-specific domain for the shared low-bit register format.
    pub fn domain(self) -> u64 {
        DOMAIN_PREFIX | (u64::from(self.namespace) << 32) | u64::from(self.epoch)
    }
}

#[derive(Clone, Debug)]
pub struct AudienceSketch {
    sketch: ReachSketch,
}

impl AudienceSketch {
    pub fn new(scope: Scope) -> Self {
        Self {
            sketch: ReachSketch::new(P, scope.domain()).expect("valid p10 precision"),
        }
    }

    pub fn insert(&mut self, hash: u64) {
        self.sketch.insert_hash(hash);
    }

    /// Return compatibility, not whether a register changed.
    pub fn merge(&mut self, rhs: &Self) -> bool {
        self.sketch.merge(&rhs.sketch).is_ok()
    }

    pub fn from_dense_ranks(scope: Scope, ranks: &[i32]) -> Option<Self> {
        Some(Self {
            sketch: ReachSketch::from_ranks(P, scope.domain(), ranks).ok()?,
        })
    }

    /// NaN indicates an unavailable saturated estimate, never zero audience.
    pub fn estimate(&self) -> f64 {
        self.sketch.estimate().unwrap_or(f64::NAN)
    }

    pub fn encode(&self) -> Vec<u8> {
        self.sketch.encode()
    }

    pub fn decode(encoded: &[u8]) -> Option<Self> {
        let sketch = ReachSketch::decode(encoded).ok()?;
        let domain = sketch.domain();
        let scope = Scope::new((domain >> 32) as u8, domain as u32)?;
        if sketch.precision() != P || domain != scope.domain() {
            return None;
        }
        Some(Self { sketch })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p10_adapter_uses_shared_format_and_rejects_other_domains() {
        let scope = Scope::new(1, 7).unwrap();
        let mut adapter = AudienceSketch::new(scope);
        let mut direct = ReachSketch::new(P, scope.domain()).unwrap();
        for index in 0..1_024u64 {
            let hash = (1 << 63) | index;
            adapter.insert(hash);
            direct.insert_hash(hash);
        }
        assert_eq!(adapter.encode(), direct.encode());
        assert_eq!(adapter.encode().len(), 781);
        assert_eq!(
            AudienceSketch::decode(&adapter.encode()).unwrap().encode(),
            adapter.encode()
        );
        assert!(!adapter.merge(&AudienceSketch::new(Scope::new(2, 7).unwrap())));
        assert!(adapter.merge(&AudienceSketch::new(scope)));
        assert!(AudienceSketch::decode(&[2, 10, 1, 0, 0, 0, 0, 7]).is_none());
        let wrong_precision = ReachSketch::new(8, scope.domain()).unwrap().encode();
        assert!(AudienceSketch::decode(&wrong_precision).is_none());
        assert!(AudienceSketch::decode(&ReachSketch::new(P, 42).unwrap().encode()).is_none());
    }
}
