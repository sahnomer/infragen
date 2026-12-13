//! The intent spec (`infra.yaml`): model, loading, validation, per-environment resolution
//! and JSON Schema export.

mod effective;
mod model;
mod validate;

use std::path::Path;

pub use effective::EnvRequirements;
pub use model::*;
pub use validate::{
    CPU_SIZES, Issue, LAMBDA_MAX_SECONDS, Severity, ValidationReport, is_kebab_case, validate,
};

/// Why a spec could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum SpecError {
    #[error("reading {path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("{location}: {message}")]
    Parse { location: String, message: String },
    #[error("the spec has {} error(s):\n{report}", report.errors().count())]
    Invalid { report: ValidationReport },
}

/// A parsed, validated spec plus its non-fatal warnings.
#[derive(Debug, Clone)]
pub struct LoadedSpec {
    pub spec: InfraSpec,
    pub warnings: Vec<Issue>,
}

impl InfraSpec {
    /// Parses and validates YAML. `origin` labels error messages (usually the file path).
    pub fn parse(origin: &str, yaml: &str) -> Result<LoadedSpec, SpecError> {
        let spec: InfraSpec = serde_yaml_ng::from_str(yaml).map_err(|e| {
            let location = match e.location() {
                Some(l) => format!("{origin}:{}:{}", l.line(), l.column()),
                None => origin.to_owned(),
            };
            SpecError::Parse {
                location,
                message: e.to_string(),
            }
        })?;
        let report = validate(&spec);
        if report.has_errors() {
            return Err(SpecError::Invalid { report });
        }
        Ok(LoadedSpec {
            spec,
            warnings: report.warnings().cloned().collect(),
        })
    }

    pub fn load(path: &Path) -> Result<LoadedSpec, SpecError> {
        let yaml = std::fs::read_to_string(path).map_err(|source| SpecError::Io {
            path: path.display().to_string(),
            source,
        })?;
        Self::parse(&path.display().to_string(), &yaml)
    }

    /// The environment the top-level NFRs and budget describe.
    pub fn primary_env(&self) -> &Environment {
        self.environments
            .iter()
            .find(|e| e.primary)
            .or_else(|| self.environments.iter().find(|e| e.name == "prod"))
            .or_else(|| self.environments.last())
            .expect("validated specs have at least one environment")
    }

    /// Effective requirements for every environment, in declaration order.
    pub fn requirements(&self) -> Vec<EnvRequirements> {
        self.environments
            .iter()
            .map(|e| EnvRequirements::resolve(self, e))
            .collect()
    }

    /// Effective requirements for one environment.
    pub fn requirements_for(&self, env: &str) -> Option<EnvRequirements> {
        self.environments
            .iter()
            .find(|e| e.name == env)
            .map(|e| EnvRequirements::resolve(self, e))
    }
}

/// `org.naming` with `{component}` (and its separator) removed, e.g. `acme-shop-prod`.
pub fn name_prefix(spec: &InfraSpec, env: &str) -> String {
    spec.org
        .naming
        .trim_end_matches("-{component}")
        .replace("{org}", &spec.org.name)
        .replace("{project}", &spec.project)
        .replace("{env}", env)
}

/// JSON Schema (draft 2020-12) for `infra.yaml`.
pub fn json_schema() -> serde_json::Value {
    let schema = schemars::schema_for!(InfraSpec);
    serde_json::to_value(schema).expect("schema serialises")
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) const MINIMAL: &str = r#"
schema_version: 1
project: shop
region: eu-west-1
workloads:
  - name: api
    type: container-service
    exposure: public
    traffic: { rps: 20 }
data_stores:
  - { name: main, engine: postgres, size_gb: 20 }
nfr: { availability: 99.9, rto_minutes: 60, rpo_minutes: 5 }
budget: { monthly_usd: 500 }
environments:
  - { name: dev, cidr: 10.10.0.0/16, availability: 99.5, traffic_scale: 0.1 }
  - { name: prod, cidr: 10.20.0.0/16 }
org: { name: acme }
"#;

    fn parse(yaml: &str) -> Result<LoadedSpec, SpecError> {
        InfraSpec::parse("test.yaml", yaml)
    }

    fn errors_of(yaml: &str) -> Vec<Issue> {
        match parse(yaml) {
            Err(SpecError::Invalid { report }) => report.errors().cloned().collect(),
            Err(e) => panic!("unexpected error: {e}"),
            Ok(_) => vec![],
        }
    }

    #[test]
    fn minimal_spec_is_valid() {
        let loaded = parse(MINIMAL).unwrap();
        assert_eq!(loaded.spec.primary_env().name, "prod");
        assert_eq!(name_prefix(&loaded.spec, "prod"), "acme-shop-prod");
        let dev = loaded.spec.requirements_for("dev").unwrap();
        assert_eq!(dev.availability, Availability::P995);
        assert!((dev.workloads[0].traffic.rps - 2.0).abs() < 1e-9);
        let prod = loaded.spec.requirements_for("prod").unwrap();
        assert!(prod.primary);
        assert_eq!(prod.availability, Availability::P999);
    }

    #[test]
    fn unknown_fields_are_rejected_with_location() {
        let yaml = MINIMAL.replace("org: { name: acme }", "org: { name: acme, colour: red }");
        let err = parse(&yaml).unwrap_err();
        let SpecError::Parse { location, message } = err else {
            panic!("expected a parse error");
        };
        assert!(location.starts_with("test.yaml:"), "{location}");
        assert!(message.contains("colour"), "{message}");
    }

    #[test]
    fn unsupported_availability_is_a_parse_error() {
        let yaml = MINIMAL.replace("availability: 99.9,", "availability: 99.7,");
        let err = parse(&yaml).unwrap_err().to_string();
        assert!(err.contains("99.5, 99.9, 99.95, 99.99"), "{err}");
    }

    #[test]
    fn rpo_zero_in_single_az_is_contradictory() {
        let yaml = MINIMAL.replace("rpo_minutes: 5", "rpo_minutes: 0").replace(
            "{ name: prod, cidr: 10.20.0.0/16 }",
            "{ name: prod, cidr: 10.20.0.0/16, az_count: 1 }",
        );
        let errors = errors_of(&yaml);
        let e = errors
            .iter()
            .find(|e| e.message.contains("RPO 0"))
            .expect("RPO 0 + single AZ flagged");
        assert_eq!(e.path, "environments[1].az_count");
        assert!(e.hint.as_deref().unwrap().contains("az_count to 2"));
        // 99.9% in one AZ is contradictory as well.
        assert!(errors.iter().any(|e| e.message.contains("single AZ")));
    }

    #[test]
    fn overlapping_cidrs_and_bad_names() {
        let yaml = MINIMAL
            .replace("cidr: 10.20.0.0/16", "cidr: 10.10.128.0/17")
            .replace("project: shop", "project: Shop_App");
        let errors = errors_of(&yaml);
        assert!(errors.iter().any(|e| e.message.contains("overlaps")));
        assert!(errors.iter().any(|e| e.path == "project"));
    }

    #[test]
    fn spiky_traffic_requires_a_peak() {
        let yaml = MINIMAL.replace("traffic: { rps: 20 }", "traffic: { rps: 1, shape: spiky }");
        let errors = errors_of(&yaml);
        assert!(
            errors
                .iter()
                .any(|e| e.path == "workloads[0].traffic.peak_rps")
        );
    }

    #[test]
    fn residency_must_include_primary_region_and_allow_dr() {
        let yaml = MINIMAL.replace(
            "rpo_minutes: 5 }",
            "rpo_minutes: 5, data_residency: [eu-central-1], regional_dr: { rto_minutes: 60, rpo_minutes: 15 } }",
        );
        let errors = errors_of(&yaml);
        assert!(errors.iter().any(|e| e.path == "nfr.data_residency"));
        assert!(errors.iter().any(|e| e.path == "nfr.regional_dr"));
    }

    #[test]
    fn long_names_break_elb_limits() {
        let yaml = MINIMAL
            .replace(
                "org: { name: acme }",
                "org: { name: acme-international-holdings }",
            )
            .replace("project: shop", "project: storefront-platform");
        let errors = errors_of(&yaml);
        assert!(
            errors
                .iter()
                .any(|e| e.message.contains("target group names"))
        );
    }

    #[test]
    fn workers_cannot_be_public() {
        let yaml = MINIMAL.replace(
            "data_stores:",
            "  - { name: jobs, type: worker, exposure: public }\ndata_stores:",
        );
        let errors = errors_of(&yaml);
        assert!(errors.iter().any(|e| e.path == "workloads[1].exposure"));
    }

    #[test]
    fn schema_lists_enums() {
        let schema = json_schema().to_string();
        assert!(schema.contains("container-service"));
        assert!(schema.contains("hipaa-like"));
        assert!(schema.contains("99.95"));
    }
}
