//! Tunable thresholds and sizing heuristics.
//!
//! Rules encode *how* an architect decides; the numbers they decide with live here so they
//! can be reviewed, tested and overridden (`--policy policy.yaml`) without touching code.
//! Every default is a deliberate, documented judgement call.

use std::path::Path;

use anyhow::Context as _;
use serde::{Deserialize, Serialize};

use crate::spec::Availability;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    // --- compute -------------------------------------------------------------------------
    /// EKS only pays for its control plane and upgrade cadence with this many services.
    pub eks_min_services: usize,
    /// Peak/baseline ratio from which traffic counts as bursty enough for scale-to-zero.
    pub lambda_min_burst_factor: f64,
    /// Requests per second one vCPU of a typical web service handles.
    pub rps_per_vcpu: f64,
    /// CPU utilisation autoscaling targets (headroom for spikes and AZ loss).
    pub target_cpu_utilisation: f64,
    /// Share of the month spiky traffic spends at peak.
    pub burst_time_fraction: f64,
    /// Average Lambda invocation duration for HTTP handlers.
    pub lambda_avg_duration_ms: f64,
    /// Average response size, for load balancer capacity units and NAT/egress estimates.
    pub avg_response_kb: f64,

    // --- network -------------------------------------------------------------------------
    /// From this target, each AZ gets its own NAT gateway.
    pub per_az_nat_min_availability: Availability,
    /// Same threshold when the budget forces the lean posture.
    pub per_az_nat_min_availability_lean: Availability,
    /// From this target, spread over three AZs.
    pub three_az_min_availability: Availability,
    /// NAT data processed per compute workload per month at full scale (image pulls,
    /// third-party APIs, package mirrors).
    pub nat_gb_per_service: f64,

    // --- data ----------------------------------------------------------------------------
    /// Database queries issued per HTTP request.
    pub db_queries_per_request: f64,
    /// Requests per second one Aurora Capacity Unit (2 GiB) sustains.
    pub rps_per_acu: f64,
    /// Read queries per second above which a cache pays for itself.
    pub cache_min_read_qps: f64,
    /// Read ratio above which caching is worth the invalidation complexity.
    pub cache_min_read_ratio: f64,

    // --- observability -------------------------------------------------------------------
    pub logs_gb_per_million_requests: f64,
    pub logs_gb_base_per_service: f64,
    /// Fraction of requests traced when tracing is on.
    pub trace_sample_rate: f64,

    // --- account-level usage (security services) -----------------------------------------
    pub cloudtrail_million_events_per_month: f64,
    pub flow_dns_gb_per_month: f64,
    pub config_items_per_month: f64,
    pub config_evaluations_per_month: f64,
    pub securityhub_checks_per_month: f64,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            eks_min_services: 4,
            lambda_min_burst_factor: 10.0,
            rps_per_vcpu: 150.0,
            target_cpu_utilisation: 0.6,
            burst_time_fraction: 0.03,
            lambda_avg_duration_ms: 120.0,
            avg_response_kb: 16.0,
            per_az_nat_min_availability: Availability::P999,
            per_az_nat_min_availability_lean: Availability::P9995,
            three_az_min_availability: Availability::P9995,
            nat_gb_per_service: 25.0,
            db_queries_per_request: 3.0,
            rps_per_acu: 40.0,
            cache_min_read_qps: 1500.0,
            cache_min_read_ratio: 0.85,
            logs_gb_per_million_requests: 0.25,
            logs_gb_base_per_service: 2.0,
            trace_sample_rate: 0.01,
            cloudtrail_million_events_per_month: 2.0,
            flow_dns_gb_per_month: 15.0,
            config_items_per_month: 3_000.0,
            config_evaluations_per_month: 40_000.0,
            securityhub_checks_per_month: 20_000.0,
        }
    }
}

impl Policy {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading policy {}", path.display()))?;
        serde_yaml_ng::from_str(&text).with_context(|| format!("parsing policy {}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_override_keeps_defaults() {
        let p: Policy = serde_yaml_ng::from_str("eks_min_services: 6").unwrap();
        assert_eq!(p.eks_min_services, 6);
        assert_eq!(p.rps_per_vcpu, Policy::default().rps_per_vcpu);
    }

    #[test]
    fn unknown_knobs_are_rejected() {
        assert!(serde_yaml_ng::from_str::<Policy>("eks_min_service: 6").is_err());
    }
}
