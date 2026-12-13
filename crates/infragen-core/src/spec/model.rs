//! Typed model of `infra.yaml`, the infrastructure intent spec.
//!
//! The spec describes *what* the system needs (workloads, data, non-functional requirements,
//! budget, organisational constraints), never *how* to build it. Every field documented here
//! ends up in the JSON Schema printed by `infragen schema`.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};

/// The spec format version this build understands.
pub const SCHEMA_VERSION: u32 = 1;

/// Infrastructure intent for one project.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InfraSpec {
    /// Spec format version. This build understands `1`.
    pub schema_version: u32,
    /// Project slug (kebab-case). Used in resource names, tags and SSM paths.
    pub project: String,
    /// The plain-language request this spec captures, e.g. "a public web API with a Postgres database".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    /// Primary AWS region, e.g. `eu-west-1`.
    pub region: String,
    /// Things that run code.
    pub workloads: Vec<Workload>,
    /// Things that hold state.
    #[serde(default)]
    pub data_stores: Vec<DataStore>,
    /// Non-functional requirements of the primary environment.
    pub nfr: Nfr,
    /// Monthly budget of the primary environment.
    pub budget: Budget,
    /// Deployment environments, each with optional overrides. Exactly one is primary.
    pub environments: Vec<Environment>,
    /// Organisational constraints: naming, tags, accounts, CI.
    pub org: Org,
    /// What the team operating the system already knows.
    #[serde(default)]
    pub team: Team,
}

/// A unit of compute.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Workload {
    /// Workload name (kebab-case), unique within the spec.
    pub name: String,
    /// What kind of workload this is.
    #[serde(rename = "type")]
    pub kind: WorkloadKind,
    /// vCPU hint per instance/task (Fargate sizes: 0.25, 0.5, 1, 2, 4, 8, 16).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<f64>,
    /// Memory hint per instance/task, in MiB.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mb: Option<u32>,
    /// Whether the workload is reachable from the internet.
    #[serde(default)]
    pub exposure: Exposure,
    /// Expected load.
    #[serde(default)]
    pub traffic: Traffic,
    /// Whether the workload calls the public internet (third-party APIs). AWS APIs can be
    /// reached through VPC endpoints instead.
    #[serde(default = "default_true")]
    pub internet_egress: bool,
    /// Longest single unit of work (request or job), in seconds. Matters for Lambda (15 min cap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_duration_seconds: Option<u32>,
    /// Container port for HTTP workloads. Defaults to 8080.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

fn default_true() -> bool {
    true
}

impl Workload {
    /// Long-running request/response workloads (they get a load balancer or an API).
    pub fn is_http(&self) -> bool {
        matches!(
            self.kind,
            WorkloadKind::ContainerService | WorkloadKind::ServerlessApi
        )
    }

    /// Asynchronous workloads fed by a queue or a schedule.
    pub fn is_async(&self) -> bool {
        matches!(self.kind, WorkloadKind::Worker | WorkloadKind::Batch)
    }

    /// Workloads that need a compute platform (everything but static sites).
    pub fn needs_compute(&self) -> bool {
        self.kind != WorkloadKind::StaticSite
    }

    pub fn port(&self) -> u16 {
        self.port.unwrap_or(8080)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum WorkloadKind {
    /// Long-running HTTP service packaged as a container. Portable across Lambda, ECS and EKS.
    ContainerService,
    /// HTTP API written for a serverless runtime (prefers Lambda when feasible).
    ServerlessApi,
    /// Queue consumer (background jobs).
    Worker,
    /// Scheduled or triggered batch job.
    Batch,
    /// Static assets (SPA, docs) served from object storage.
    StaticSite,
}

impl fmt::Display for WorkloadKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ContainerService => "container-service",
            Self::ServerlessApi => "serverless-api",
            Self::Worker => "worker",
            Self::Batch => "batch",
            Self::StaticSite => "static-site",
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Exposure {
    /// Reachable from the internet.
    Public,
    /// Only reachable from inside the VPC / organisation.
    #[default]
    Internal,
}

/// Expected load of a workload. For workers, `rps` means jobs per second.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Traffic {
    /// How load varies over time.
    #[serde(default)]
    pub shape: TrafficShape,
    /// Typical (baseline) requests per second.
    #[serde(default)]
    pub rps: f64,
    /// Peak requests per second. Required for `spiky`; defaults to `rps`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peak_rps: Option<f64>,
}

impl Default for Traffic {
    fn default() -> Self {
        Self {
            shape: TrafficShape::Steady,
            rps: 0.0,
            peak_rps: None,
        }
    }
}

impl Traffic {
    pub fn peak(&self) -> f64 {
        self.peak_rps.unwrap_or(self.rps).max(self.rps)
    }

    /// Peak divided by baseline (1.0 for flat traffic). A zero baseline counts as 0.1 rps.
    pub fn burst_factor(&self) -> f64 {
        self.peak() / self.rps.max(0.1)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TrafficShape {
    /// Roughly flat, or a gentle diurnal curve.
    #[default]
    Steady,
    /// Long quiet periods with sudden bursts (events, launches, webhooks).
    Spiky,
    /// Predictable windows (nightly jobs, business hours).
    Scheduled,
}

impl fmt::Display for TrafficShape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Steady => "steady",
            Self::Spiky => "spiky",
            Self::Scheduled => "scheduled",
        })
    }
}

/// A place where state lives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DataStore {
    /// Store name (kebab-case), unique within the spec.
    pub name: String,
    /// Engine the application is written against.
    pub engine: StoreEngine,
    /// Expected data size after one year, in GB.
    #[serde(default)]
    pub size_gb: f64,
    /// Fraction of operations that are reads (0.0-1.0). Defaults to 0.8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_ratio: Option<f64>,
}

impl DataStore {
    pub fn read_ratio(&self) -> f64 {
        self.read_ratio.unwrap_or(0.8)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum StoreEngine {
    Postgres,
    Mysql,
    Redis,
    Dynamodb,
    S3,
}

impl StoreEngine {
    pub fn is_relational(self) -> bool {
        matches!(self, Self::Postgres | Self::Mysql)
    }
}

impl fmt::Display for StoreEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Postgres => "postgres",
            Self::Mysql => "mysql",
            Self::Redis => "redis",
            Self::Dynamodb => "dynamodb",
            Self::S3 => "s3",
        })
    }
}

/// Non-functional requirements.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Nfr {
    /// Monthly availability target of the user-facing path, in percent.
    pub availability: Availability,
    /// Recovery time objective for an in-region failure (instance, AZ, bad deploy), in minutes.
    pub rto_minutes: u32,
    /// Recovery point objective (maximum tolerated data loss), in minutes. `0` means no loss.
    pub rpo_minutes: u32,
    /// Compliance profile the environment must satisfy.
    #[serde(default)]
    pub compliance: Compliance,
    /// Regions where data may be stored. Empty means unrestricted. Must include `region`.
    #[serde(default)]
    pub data_residency: Vec<String>,
    /// Objectives for losing the whole primary region. Omit when a regional outage may be
    /// handled by restoring from backups.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regional_dr: Option<RegionalDr>,
}

/// Recovery objectives for a full-region outage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RegionalDr {
    pub rto_minutes: u32,
    pub rpo_minutes: u32,
}

/// Supported availability targets (monthly, percent).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub enum Availability {
    /// 99.5% (~3.6 h downtime/month).
    P995,
    /// 99.9% (~43 min/month).
    P999,
    /// 99.95% (~22 min/month).
    P9995,
    /// 99.99% (~4.4 min/month).
    P9999,
}

impl Availability {
    pub const ALL: [Self; 4] = [Self::P995, Self::P999, Self::P9995, Self::P9999];

    pub fn percent(self) -> f64 {
        match self {
            Self::P995 => 99.5,
            Self::P999 => 99.9,
            Self::P9995 => 99.95,
            Self::P9999 => 99.99,
        }
    }

    /// Allowed downtime per 730-hour month, in minutes.
    pub fn downtime_minutes_per_month(self) -> f64 {
        (100.0 - self.percent()) / 100.0 * 730.0 * 60.0
    }

    /// The next lower target, if any.
    pub fn step_down(self) -> Option<Self> {
        match self {
            Self::P995 => None,
            Self::P999 => Some(Self::P995),
            Self::P9995 => Some(Self::P999),
            Self::P9999 => Some(Self::P9995),
        }
    }
}

impl TryFrom<f64> for Availability {
    type Error = String;
    fn try_from(v: f64) -> Result<Self, Self::Error> {
        Self::ALL
            .into_iter()
            .find(|a| (a.percent() - v).abs() < 1e-9)
            .ok_or_else(|| {
                format!("unsupported availability {v}; use one of 99.5, 99.9, 99.95, 99.99")
            })
    }
}

impl From<Availability> for f64 {
    fn from(a: Availability) -> f64 {
        a.percent()
    }
}

impl fmt::Display for Availability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}%", self.percent())
    }
}

impl JsonSchema for Availability {
    fn schema_name() -> Cow<'static, str> {
        "Availability".into()
    }
    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Monthly availability target in percent.",
            "type": "number",
            "enum": [99.5, 99.9, 99.95, 99.99]
        })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Compliance {
    #[default]
    None,
    /// SOC 2: audit trail, change evidence, backups, threat detection.
    Soc2,
    /// PCI DSS: segmentation, CMK encryption, WAF, 12-month logs, continuous config audit.
    Pci,
    /// HIPAA-like: PHI handling (CMK, audit, backups); treated like PCI minus the WAF mandate.
    HipaaLike,
}

impl Compliance {
    /// Profiles with a regulator behind them (cardholder data / health data).
    pub fn is_regulated(self) -> bool {
        matches!(self, Self::Pci | Self::HipaaLike)
    }

    pub fn any(self) -> bool {
        self != Self::None
    }
}

impl fmt::Display for Compliance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::None => "none",
            Self::Soc2 => "soc2",
            Self::Pci => "pci",
            Self::HipaaLike => "hipaa-like",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    /// Monthly budget in USD for the primary environment (other environments may override).
    pub monthly_usd: f64,
}

/// One deployment environment. Unset overrides inherit the top-level values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Environment {
    /// Environment name (kebab-case), e.g. `dev`, `staging`, `prod`.
    pub name: String,
    /// The environment the top-level NFRs and budget describe. Defaults to the one named `prod`.
    #[serde(default)]
    pub primary: bool,
    /// VPC CIDR allocated to this environment (RFC 1918, /16 to /22).
    pub cidr: String,
    /// AWS account id for this environment (multi-account setups). Placeholder if omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub availability: Option<Availability>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rto_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpo_minutes: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compliance: Option<Compliance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monthly_budget_usd: Option<f64>,
    /// Multiplier applied to every workload's traffic (e.g. 0.05 for dev).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traffic_scale: Option<f64>,
    /// Pin the number of availability zones (cost control for non-production).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub az_count: Option<u8>,
}

/// Organisational constraints.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Org {
    /// Organisation slug (kebab-case), first token of most names.
    pub name: String,
    /// Naming pattern. Tokens: `{org}`, `{project}`, `{env}`, `{component}`. Must end with `-{component}`.
    #[serde(default = "default_naming")]
    pub naming: String,
    /// Tags every resource must carry (in addition to Project/Environment/ManagedBy).
    #[serde(default)]
    pub mandatory_tags: BTreeMap<String, String>,
    /// One AWS account for all environments, or one account per environment.
    #[serde(default)]
    pub accounts: AccountStrategy,
    /// GitHub repository (`owner/name`) allowed to assume the CI roles through OIDC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub github_repository: Option<String>,
}

pub fn default_naming() -> String {
    "{org}-{project}-{env}-{component}".to_owned()
}

impl Org {
    pub fn github_repository(&self) -> &str {
        self.github_repository
            .as_deref()
            .unwrap_or("example-org/infrastructure")
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum AccountStrategy {
    #[default]
    Single,
    /// One AWS account per environment (recommended for regulated workloads).
    Multi,
}

impl fmt::Display for AccountStrategy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Single => "single",
            Self::Multi => "multi",
        })
    }
}

/// What the operating team already knows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Team {
    /// The team already operates Kubernetes in production.
    #[serde(default)]
    pub runs_kubernetes: bool,
    /// Engineers who will operate the platform.
    #[serde(default = "default_team_size")]
    pub size: u32,
}

fn default_team_size() -> u32 {
    3
}

impl Default for Team {
    fn default() -> Self {
        Self {
            runs_kubernetes: false,
            size: default_team_size(),
        }
    }
}
