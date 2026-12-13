//! Terraform layers: each one is its own root module with its own state.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Layers in apply order.
///
/// `edge` comes before `platform` on purpose: an ECS service cannot register with a target
/// group that is not yet attached to a load balancer listener, so the ALB, listeners and
/// target groups must exist first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Layer {
    SecurityBaseline,
    Network,
    Data,
    Edge,
    Platform,
    Observability,
}

impl Layer {
    pub const ALL: [Self; 6] = [
        Self::SecurityBaseline,
        Self::Network,
        Self::Data,
        Self::Edge,
        Self::Platform,
        Self::Observability,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::SecurityBaseline => "security-baseline",
            Self::Network => "network",
            Self::Data => "data",
            Self::Edge => "edge",
            Self::Platform => "platform",
            Self::Observability => "observability",
        }
    }

    /// One-line purpose, used in READMEs and reports.
    pub fn purpose(self) -> &'static str {
        match self {
            Self::SecurityBaseline => {
                "KMS keys and account guardrails (CloudTrail, GuardDuty, Config, Security Hub, Access Analyzer)"
            }
            Self::Network => {
                "VPC, subnets per tier and AZ, NAT, VPC endpoints, flow logs, shared security groups"
            }
            Self::Data => "Databases, caches, tables, buckets and AWS Backup",
            Self::Edge => "Public entry points: ALB, target groups, WAF, CloudFront",
            Self::Platform => "Compute (Lambda / ECS Fargate / EKS), queues, IAM roles, ECR",
            Self::Observability => "Alarm topic, SLO alarms, dashboards, managed Prometheus",
        }
    }
}

impl fmt::Display for Layer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
