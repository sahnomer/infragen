//! infragen core: the intent spec, the decision engine, the price table and the renderers
//! (terminal report, ADRs, Mermaid diagram, cost breakdown).
//!
//! ```no_run
//! use infragen_core::{engine::Engine, spec::InfraSpec};
//!
//! let loaded = InfraSpec::load("infra.yaml".as_ref())?;
//! let plan = Engine::default().plan(&loaded.spec)?;
//! println!("{}", infragen_core::render::report::render(&plan));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

pub mod engine;
pub mod layer;
pub mod pricing;
pub mod render;
pub mod spec;

pub use engine::{Engine, Plan};
pub use layer::Layer;
pub use pricing::PriceTable;
pub use spec::InfraSpec;
