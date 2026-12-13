//! The typed blueprint rules fill in. Renderers (report, diagram, Terraform) read only this,
//! never the raw requirements, so whatever the report says is what gets generated.

use std::fmt;

use serde::Serialize;

use crate::spec::{StoreEngine, WorkloadKind};

macro_rules! slug_enum {
    ($(#[$m:meta])* $name:ident { $($(#[$vm:meta])* $variant:ident => $slug:literal),+ $(,)? }) => {
        $(#[$m])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
        #[serde(into = "&'static str")]
        pub enum $name { $($(#[$vm])* $variant),+ }

        impl $name {
            pub fn slug(self) -> &'static str {
                match self { $(Self::$variant => $slug),+ }
            }
        }

        impl From<$name> for &'static str {
            fn from(v: $name) -> Self { v.slug() }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.slug())
            }
        }
    };
}

slug_enum!(
    /// Where application code runs.
    ComputePlatform {
        Lambda => "lambda",
        EcsFargate => "ecs-fargate",
        Eks => "eks",
    }
);

slug_enum!(
    /// How private subnets reach the internet.
    NatStrategy {
        None => "none",
        Single => "single",
        PerAz => "per-az",
    }
);

slug_enum!(
    /// Relational database deployment.
    DbTier {
        RdsSingleAz => "rds-single-az",
        RdsMultiAz => "rds-multi-az",
        AuroraSingleInstance => "aurora-single-instance",
        AuroraMultiAz => "aurora-multi-az",
        AuroraServerlessV2 => "aurora-serverless-v2",
    }
);

impl DbTier {
    pub fn is_aurora(self) -> bool {
        matches!(
            self,
            Self::AuroraSingleInstance | Self::AuroraMultiAz | Self::AuroraServerlessV2
        )
    }
}

slug_enum!(
    Ingress {
        None => "none",
        Alb => "alb",
        ApiGatewayHttp => "api-gateway-http",
        ApiGatewayRest => "api-gateway-rest",
    }
);

slug_enum!(
    KeyStrategy {
        AwsManaged => "aws-managed",
        CustomerManaged => "cmk",
    }
);

slug_enum!(
    BackupStrategy {
        NativePitr => "native-pitr",
        AwsBackup => "aws-backup",
        AwsBackupCrossRegion => "aws-backup-cross-region",
        WarmStandby => "warm-standby",
    }
);

slug_enum!(
    ObservabilityTier {
        Baseline => "cloudwatch-baseline",
        Enhanced => "cloudwatch-enhanced",
        ManagedPrometheus => "managed-prometheus",
    }
);

slug_enum!(
    SecurityTier {
        Foundational => "foundational",
        Standard => "standard",
        Compliance => "compliance",
    }
);

/// One deployable unit on the compute platform.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ServicePlan {
    pub name: String,
    pub kind: WorkloadKind,
    pub cpu: f64,
    pub memory_mb: u32,
    /// Minimum tasks/pods (or reserved concurrency floor for Lambda: 0).
    pub min: u32,
    pub max: u32,
    pub public: bool,
    pub port: u16,
    /// Queue this service consumes, for workers.
    pub queue: Option<String>,
    /// Schedule expression, for scheduled batch jobs.
    pub schedule: Option<String>,
    pub timeout_seconds: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DatabasePlan {
    pub name: String,
    pub engine: StoreEngine,
    pub tier: DbTier,
    /// Instance class for provisioned tiers.
    pub instance_class: Option<String>,
    /// Instances in the cluster (Aurora) or 1/2 for RDS single/Multi-AZ.
    pub instances: u32,
    pub acu_min: f64,
    pub acu_max: f64,
    pub storage_gb: u32,
    pub engine_version: String,
    pub deletion_protection: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CachePlan {
    pub name: String,
    pub serverless: bool,
    pub node_type: String,
    pub replicas: u32,
    pub multi_az: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TablePlan {
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BucketPlan {
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct EdgePlan {
    pub ingress: Option<Ingress>,
    pub internet_facing: bool,
    pub waf: bool,
    pub cloudfront: bool,
    pub static_sites: Vec<String>,
}

impl EdgePlan {
    pub fn slug(&self) -> String {
        let ingress = self.ingress.unwrap_or(Ingress::None);
        let mut parts: Vec<&str> = Vec::new();
        if self.cloudfront {
            parts.push("cloudfront");
        }
        match ingress {
            Ingress::Alb if !self.internet_facing => parts.push("internal-alb"),
            Ingress::None => {}
            other => parts.push(other.slug()),
        }
        if self.waf {
            parts.push("waf");
        }
        if parts.is_empty() {
            "none".to_owned()
        } else {
            parts.join("-")
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct EndpointPlan {
    pub gateway: Vec<String>,
    pub interface: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BackupPlan {
    pub strategy: BackupStrategy,
    pub retention_days: u32,
    pub monthly_retention_days: u32,
    pub dr_region: Option<String>,
    pub vault_lock: bool,
}

impl Default for BackupPlan {
    fn default() -> Self {
        Self {
            strategy: BackupStrategy::NativePitr,
            retention_days: 7,
            monthly_retention_days: 0,
            dr_region: None,
            vault_lock: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ObservabilityPlan {
    pub tier: ObservabilityTier,
    pub log_retention_days: u32,
    pub tracing: bool,
    pub container_insights: bool,
    /// 5xx ratio (percent) that triggers the fast-burn SLO alarm.
    pub error_rate_alarm_pct: f64,
    /// p99 latency alarm threshold.
    pub latency_p99_ms: u32,
}

impl Default for ObservabilityPlan {
    fn default() -> Self {
        Self {
            tier: ObservabilityTier::Baseline,
            log_retention_days: 30,
            tracing: false,
            container_insights: false,
            error_rate_alarm_pct: 5.0,
            latency_p99_ms: 1000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SecurityPlan {
    pub tier: SecurityTier,
    /// Whether this environment's layer owns account-wide controls (single-account setups
    /// manage them once, in the primary environment).
    pub manage_account_controls: bool,
    pub guardduty: bool,
    pub config: bool,
    pub security_hub: bool,
    pub standards: Vec<String>,
}

impl Default for SecurityPlan {
    fn default() -> Self {
        Self {
            tier: SecurityTier::Foundational,
            manage_account_controls: true,
            guardduty: false,
            config: false,
            security_hub: false,
            standards: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct QueuePlan {
    pub name: String,
    pub consumer: String,
    pub visibility_timeout_seconds: u32,
    pub max_receive_count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SchedulePlan {
    pub name: String,
    pub target: String,
    pub expression: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct StatePlan {
    pub bucket: String,
    pub key_pattern: String,
    pub wiring: String,
}

/// Everything the rules decided for one environment.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Architecture {
    pub az_count: u8,
    pub compute: Option<ComputePlatform>,
    pub services: Vec<ServicePlan>,
    pub nat: Option<NatStrategy>,
    pub databases: Vec<DatabasePlan>,
    pub rds_proxy: bool,
    pub tables: Vec<TablePlan>,
    pub buckets: Vec<BucketPlan>,
    pub cache: Option<CachePlan>,
    pub edge: EdgePlan,
    pub keys: Option<KeyStrategy>,
    pub cmk_purposes: Vec<String>,
    pub endpoints: EndpointPlan,
    pub backup: BackupPlan,
    pub observability: ObservabilityPlan,
    pub security: SecurityPlan,
    pub queues: Vec<QueuePlan>,
    pub schedules: Vec<SchedulePlan>,
    pub state: StatePlan,
}

impl Architecture {
    pub fn compute(&self) -> ComputePlatform {
        self.compute.unwrap_or(ComputePlatform::EcsFargate)
    }

    pub fn nat(&self) -> NatStrategy {
        self.nat.unwrap_or(NatStrategy::None)
    }

    pub fn keys(&self) -> KeyStrategy {
        self.keys.unwrap_or(KeyStrategy::AwsManaged)
    }

    pub fn db_tier(&self) -> Option<DbTier> {
        self.databases.first().map(|d| d.tier)
    }

    pub fn http_services(&self) -> impl Iterator<Item = &ServicePlan> {
        self.services.iter().filter(|s| {
            matches!(
                s.kind,
                WorkloadKind::ContainerService | WorkloadKind::ServerlessApi
            )
        })
    }
}
