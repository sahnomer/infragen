//! The standard rule set. Each module groups rules by concern; [`standard`] registers them.
//!
//! Adding a rule: implement [`Rule`](super::Rule), declare the inputs it reads and the
//! decisions it depends on, and register it here. The engine orders rules by dependency and
//! rejects decisions that cite undeclared inputs or undeclared options.

mod compute;
mod data;
mod delivery;
mod edge;
mod network;
mod observability;
mod resilience;
mod security;

use super::registry::RuleRegistry;
use crate::pricing::usd;

pub use compute::{AsyncJobs, ComputePlatformRule};
pub use data::{Cache, Database};
pub use delivery::{CrossLayerWiring, StateLayout};
pub use edge::Edge;
pub use network::{AzLayout, NatEgress, VpcEndpoints};
pub use observability::Observability;
pub use resilience::BackupDr;
pub use security::{Encryption, SecurityBaseline};

/// Every built-in rule.
pub fn standard() -> RuleRegistry {
    let mut r = RuleRegistry::new();
    r.register(AzLayout)
        .register(ComputePlatformRule)
        .register(AsyncJobs)
        .register(NatEgress)
        .register(Database)
        .register(Cache)
        .register(Edge)
        .register(Encryption)
        .register(VpcEndpoints)
        .register(BackupDr)
        .register(Observability)
        .register(SecurityBaseline)
        .register(StateLayout)
        .register(CrossLayerWiring);
    r
}

/// `a, b and c`.
fn list<S: AsRef<str>>(items: &[S]) -> String {
    match items {
        [] => "none".to_owned(),
        [one] => one.as_ref().to_owned(),
        [init @ .., last] => format!(
            "{} and {}",
            init.iter()
                .map(AsRef::as_ref)
                .collect::<Vec<_>>()
                .join(", "),
            last.as_ref()
        ),
    }
}

/// `$12/month`.
fn per_month(v: f64) -> String {
    format!("{}/month", usd(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_registry_orders_cleanly() {
        let r = standard();
        let ordered = r.ordered().unwrap();
        assert_eq!(ordered.len(), r.len());
        let pos = |id: &str| ordered.iter().position(|r| r.id() == id).unwrap();
        assert!(pos("az-layout") < pos("nat-egress"));
        assert!(pos("compute-platform") < pos("database"));
        assert!(pos("database") < pos("backup-dr"));
        assert!(pos("encryption") < pos("vpc-endpoints"));
    }

    #[test]
    fn every_rule_documents_itself() {
        for rule in standard().iter() {
            assert!(!rule.title().is_empty(), "{}", rule.id());
            assert!(rule.question().ends_with('?'), "{}", rule.id());
            assert!(!rule.options().is_empty(), "{}", rule.id());
            assert!(!rule.reads().is_empty(), "{}", rule.id());
        }
    }

    #[test]
    fn list_formatting() {
        assert_eq!(list::<&str>(&[]), "none");
        assert_eq!(list(&["a"]), "a");
        assert_eq!(list(&["a", "b", "c"]), "a, b and c");
    }
}
