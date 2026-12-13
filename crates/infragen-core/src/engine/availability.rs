//! Composite availability of the request path, from published AWS service SLAs.
//!
//! The product of SLAs is a *pessimistic* bound (it assumes failures never overlap), so the
//! result is reported as one of three states:
//! - `met`: the product is at or above the target;
//! - `tight`: every component meets the target on its own, but their product does not;
//!   real availability is usually higher, but there is no headroom;
//! - `unmet`: at least one component's SLA is below the target.

use serde::Serialize;

use super::architecture::{Architecture, ComputePlatform, DbTier, Ingress};
use crate::spec::Availability;

/// Monthly uptime commitments (percent) as published in AWS service SLAs.
pub mod sla {
    pub const ALB: f64 = 99.99;
    pub const API_GATEWAY: f64 = 99.95;
    pub const CLOUDFRONT: f64 = 99.9;
    pub const LAMBDA: f64 = 99.95;
    pub const ECS_FARGATE_MULTI_AZ: f64 = 99.99;
    /// EKS workloads run on EC2 across AZs (region-level EC2 SLA); the control plane (99.95%)
    /// is not on the request path.
    pub const EC2_MULTI_AZ: f64 = 99.99;
    pub const RDS_SINGLE_AZ: f64 = 99.5;
    pub const RDS_MULTI_AZ: f64 = 99.95;
    pub const AURORA_SINGLE: f64 = 99.9;
    pub const AURORA_MULTI_AZ: f64 = 99.99;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum AvailabilityStatus {
    Met,
    Tight,
    Unmet,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Component {
    pub name: String,
    pub sla_pct: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AvailabilityEstimate {
    pub target_pct: f64,
    pub composite_pct: f64,
    pub components: Vec<Component>,
    pub status: AvailabilityStatus,
}

impl AvailabilityEstimate {
    pub fn weakest(&self) -> Option<&Component> {
        self.components
            .iter()
            .min_by(|a, b| a.sla_pct.total_cmp(&b.sla_pct))
    }
}

pub fn estimate(arch: &Architecture, target: Availability) -> AvailabilityEstimate {
    let mut components = Vec::new();
    if arch.edge.cloudfront && arch.edge.ingress.is_none() {
        components.push(Component {
            name: "CloudFront".into(),
            sla_pct: sla::CLOUDFRONT,
        });
    }
    match arch.edge.ingress {
        Some(Ingress::Alb) => components.push(Component {
            name: "Application Load Balancer".into(),
            sla_pct: sla::ALB,
        }),
        Some(Ingress::ApiGatewayHttp | Ingress::ApiGatewayRest) => components.push(Component {
            name: "API Gateway".into(),
            sla_pct: sla::API_GATEWAY,
        }),
        _ => {}
    }
    if arch.http_services().next().is_some() {
        let (name, pct) = match arch.compute() {
            ComputePlatform::Lambda => ("Lambda", sla::LAMBDA),
            ComputePlatform::EcsFargate => ("ECS on Fargate (multi-AZ)", sla::ECS_FARGATE_MULTI_AZ),
            ComputePlatform::Eks => ("EKS worker nodes (EC2, multi-AZ)", sla::EC2_MULTI_AZ),
        };
        components.push(Component {
            name: name.into(),
            sla_pct: pct,
        });
    }
    if let Some(db) = arch.databases.first() {
        let pct = match db.tier {
            DbTier::RdsSingleAz => sla::RDS_SINGLE_AZ,
            DbTier::RdsMultiAz => sla::RDS_MULTI_AZ,
            DbTier::AuroraSingleInstance => sla::AURORA_SINGLE,
            DbTier::AuroraMultiAz => sla::AURORA_MULTI_AZ,
            DbTier::AuroraServerlessV2 if db.instances >= 2 => sla::AURORA_MULTI_AZ,
            DbTier::AuroraServerlessV2 => sla::AURORA_SINGLE,
        };
        components.push(Component {
            name: format!("{} ({})", db.tier, db.name),
            sla_pct: pct,
        });
    }
    let composite = components
        .iter()
        .fold(1.0, |acc, c| acc * c.sla_pct / 100.0)
        * 100.0;
    let target_pct = target.percent();
    let status = if components.iter().any(|c| c.sla_pct + 1e-9 < target_pct) {
        AvailabilityStatus::Unmet
    } else if composite + 1e-9 < target_pct {
        AvailabilityStatus::Tight
    } else {
        AvailabilityStatus::Met
    };
    AvailabilityEstimate {
        target_pct,
        composite_pct: composite,
        components,
        status,
    }
}
