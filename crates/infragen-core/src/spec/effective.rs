//! Per-environment resolution: top-level requirements merged with environment overrides.

use serde::Serialize;

use super::model::{
    AccountStrategy, Availability, Compliance, DataStore, Environment, InfraSpec, Org, RegionalDr,
    Team, Workload,
};

/// Placeholder used when no account id is configured (AWS documentation account).
pub const PLACEHOLDER_ACCOUNT_ID: &str = "123456789012";

/// Everything the decision engine may read for one environment.
///
/// Rules never see the raw spec: overrides are already applied and traffic is scaled, so a
/// rule written for "prod" automatically does the right thing for "dev".
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EnvRequirements {
    pub project: String,
    pub env: String,
    pub primary: bool,
    pub region: String,
    /// Workloads with `traffic_scale` applied.
    pub workloads: Vec<Workload>,
    pub data_stores: Vec<DataStore>,
    pub availability: Availability,
    pub rto_minutes: u32,
    pub rpo_minutes: u32,
    pub compliance: Compliance,
    pub data_residency: Vec<String>,
    /// Only set for the primary environment.
    pub regional_dr: Option<RegionalDr>,
    pub budget_usd: f64,
    pub az_pin: Option<u8>,
    pub cidr: String,
    pub account_id: String,
    pub traffic_scale: f64,
    pub team: Team,
    pub org: Org,
    pub accounts: AccountStrategy,
    /// Names of all environments, in declaration order.
    pub environments: Vec<String>,
    /// Name of the primary environment.
    pub primary_env: String,
    /// `org.naming` resolved for this environment, without the component.
    pub name_prefix: String,
}

impl EnvRequirements {
    pub(crate) fn resolve(spec: &InfraSpec, env: &Environment) -> Self {
        let primary_env = spec.primary_env().name.clone();
        let primary = env.name == primary_env;
        let scale = env.traffic_scale.unwrap_or(1.0);
        let workloads = spec
            .workloads
            .iter()
            .cloned()
            .map(|mut w| {
                w.traffic.rps *= scale;
                w.traffic.peak_rps = w.traffic.peak_rps.map(|p| p * scale);
                w
            })
            .collect();
        Self {
            project: spec.project.clone(),
            env: env.name.clone(),
            primary,
            region: spec.region.clone(),
            workloads,
            data_stores: spec.data_stores.clone(),
            availability: env.availability.unwrap_or(spec.nfr.availability),
            rto_minutes: env.rto_minutes.unwrap_or(spec.nfr.rto_minutes),
            rpo_minutes: env.rpo_minutes.unwrap_or(spec.nfr.rpo_minutes),
            compliance: env.compliance.unwrap_or(spec.nfr.compliance),
            data_residency: spec.nfr.data_residency.clone(),
            regional_dr: if primary { spec.nfr.regional_dr } else { None },
            budget_usd: env.monthly_budget_usd.unwrap_or(spec.budget.monthly_usd),
            az_pin: env.az_count,
            cidr: env.cidr.clone(),
            account_id: env
                .account_id
                .clone()
                .unwrap_or_else(|| PLACEHOLDER_ACCOUNT_ID.to_owned()),
            traffic_scale: scale,
            team: spec.team.clone(),
            org: spec.org.clone(),
            accounts: spec.org.accounts,
            environments: spec.environments.iter().map(|e| e.name.clone()).collect(),
            primary_env,
            name_prefix: super::name_prefix(spec, &env.name),
        }
    }

    /// Workloads that need a compute platform.
    pub fn compute_workloads(&self) -> impl Iterator<Item = &Workload> {
        self.workloads.iter().filter(|w| w.needs_compute())
    }

    pub fn http_workloads(&self) -> impl Iterator<Item = &Workload> {
        self.workloads.iter().filter(|w| w.is_http())
    }

    pub fn async_workloads(&self) -> impl Iterator<Item = &Workload> {
        self.workloads.iter().filter(|w| w.is_async())
    }

    pub fn relational_stores(&self) -> impl Iterator<Item = &DataStore> {
        self.data_stores.iter().filter(|d| d.engine.is_relational())
    }

    pub fn has_public_workload(&self) -> bool {
        self.workloads
            .iter()
            .any(|w| w.exposure == super::Exposure::Public)
    }

    pub fn needs_internet_egress(&self) -> bool {
        self.compute_workloads().any(|w| w.internet_egress)
    }

    /// Total baseline requests per second across HTTP workloads.
    pub fn total_http_rps(&self) -> f64 {
        self.http_workloads().map(|w| w.traffic.rps).sum()
    }

    /// Total peak requests per second across HTTP workloads.
    pub fn total_http_peak_rps(&self) -> f64 {
        self.http_workloads().map(|w| w.traffic.peak()).sum()
    }

    /// A second region where data may live, for backup copies and DR.
    pub fn dr_region(&self) -> Option<String> {
        if self.data_residency.is_empty() {
            return Some(default_pair(&self.region).to_owned());
        }
        self.data_residency
            .iter()
            .find(|r| **r != self.region)
            .cloned()
    }

    /// Whether data residency rules are restricting where data may go.
    pub fn residency_restricted(&self) -> bool {
        !self.data_residency.is_empty()
    }
}

/// Conventional DR partner region (same geography/jurisdiction).
pub fn default_pair(region: &str) -> &'static str {
    match region {
        "us-east-1" => "us-west-2",
        "us-east-2" => "us-west-2",
        "us-west-1" => "us-east-1",
        "us-west-2" => "us-east-1",
        "ca-central-1" => "ca-west-1",
        "eu-west-1" => "eu-central-1",
        "eu-west-2" => "eu-west-1",
        "eu-west-3" => "eu-central-1",
        "eu-central-1" => "eu-west-1",
        "eu-north-1" => "eu-central-1",
        "eu-south-1" => "eu-central-1",
        "ap-southeast-1" => "ap-southeast-2",
        "ap-southeast-2" => "ap-southeast-1",
        "ap-northeast-1" => "ap-northeast-3",
        "ap-northeast-2" => "ap-northeast-1",
        "ap-south-1" => "ap-south-2",
        "sa-east-1" => "us-east-1",
        _ => "us-east-1",
    }
}
