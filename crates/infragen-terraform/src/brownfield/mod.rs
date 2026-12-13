//! Brownfield import: adopt console-built resources into the same layered layout.
//!
//! An [`Inventory`] discovers what exists (offline from an `aws.json` fixture, or, on the
//! roadmap, live through the AWS SDK with a read-only role). [`import::plan`] turns the
//! snapshot into Terraform 1.5+ `import {}` blocks plus resource skeletons grouped by
//! environment and layer, and flags settings that are unsafe or will fight Terraform.

pub mod fixture;
pub mod import;
pub mod model;

pub use fixture::FixtureInventory;
pub use import::{Finding, FindingKind, ImportPlan, Severity};
pub use model::Snapshot;

/// Inventory failures.
#[derive(Debug, thiserror::Error)]
pub enum InventoryError {
    #[error("cannot read fixture {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("fixture {path}: {message}")]
    Format { path: String, message: String },
    #[error(
        "live discovery is not implemented yet: use `--fixture aws.json` (live mode will use the AWS SDK with a read-only role)"
    )]
    LiveNotImplemented,
}

/// A source of discovered resources.
pub trait Inventory {
    /// Human-readable origin (fixture path, account/region).
    fn source(&self) -> String;
    fn snapshot(&self) -> Result<Snapshot, InventoryError>;
}

/// Live discovery through the AWS SDK. Deliberately a stub: this project never calls AWS.
#[derive(Debug, Clone, Default)]
pub struct LiveInventory {
    pub profile: Option<String>,
    pub region: Option<String>,
}

impl Inventory for LiveInventory {
    fn source(&self) -> String {
        format!(
            "live AWS (profile {}, region {})",
            self.profile.as_deref().unwrap_or("default"),
            self.region.as_deref().unwrap_or("default")
        )
    }

    fn snapshot(&self) -> Result<Snapshot, InventoryError> {
        Err(InventoryError::LiveNotImplemented)
    }
}
