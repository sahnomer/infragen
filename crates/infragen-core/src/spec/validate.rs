//! Semantic validation of an [`InfraSpec`].
//!
//! Serde already rejects unknown fields and wrong types. This module catches what a type
//! system cannot: contradictory requirements, impossible sizes, overlapping CIDRs, names
//! that would break AWS limits. Every issue carries a path into the YAML and, where it
//! helps, a hint that says how to fix it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use ipnet::Ipv4Net;
use serde::Serialize;

use super::model::{
    AccountStrategy, Availability, Exposure, InfraSpec, SCHEMA_VERSION, TrafficShape, WorkloadKind,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
}

/// One validation finding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Issue {
    pub severity: Severity,
    /// Dotted path into the spec, e.g. `environments[1].cidr`.
    pub path: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl fmt::Display for Issue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let level = match self.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        write!(f, "{level}: {}: {}", self.path, self.message)?;
        if let Some(h) = &self.hint {
            write!(f, "\n  hint: {h}")?;
        }
        Ok(())
    }
}

/// All findings for one spec.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ValidationReport {
    pub issues: Vec<Issue>,
}

impl ValidationReport {
    pub fn errors(&self) -> impl Iterator<Item = &Issue> {
        self.issues.iter().filter(|i| i.severity == Severity::Error)
    }

    pub fn warnings(&self) -> impl Iterator<Item = &Issue> {
        self.issues
            .iter()
            .filter(|i| i.severity == Severity::Warning)
    }

    pub fn has_errors(&self) -> bool {
        self.errors().next().is_some()
    }

    fn error(&mut self, path: impl Into<String>, message: impl Into<String>) -> &mut Issue {
        self.push(Severity::Error, path, message)
    }

    fn warn(&mut self, path: impl Into<String>, message: impl Into<String>) -> &mut Issue {
        self.push(Severity::Warning, path, message)
    }

    fn push(
        &mut self,
        severity: Severity,
        path: impl Into<String>,
        message: impl Into<String>,
    ) -> &mut Issue {
        self.issues.push(Issue {
            severity,
            path: path.into(),
            message: message.into(),
            hint: None,
        });
        self.issues.last_mut().expect("just pushed")
    }
}

impl fmt::Display for ValidationReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for issue in &self.issues {
            writeln!(f, "{issue}")?;
        }
        Ok(())
    }
}

impl Issue {
    fn hint(&mut self, hint: impl Into<String>) {
        self.hint = Some(hint.into());
    }
}

/// Valid Fargate vCPU sizes; other platforms accept any of these too.
pub const CPU_SIZES: [f64; 7] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0];

/// ALB and target group names are capped at 32 characters.
const ELB_NAME_MAX: usize = 32;

/// Lambda's hard limit on a single invocation.
pub const LAMBDA_MAX_SECONDS: u32 = 900;

/// True for `lower-kebab-case` identifiers.
pub fn is_kebab_case(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && !s.ends_with('-')
        && !s.contains("--")
        && s.starts_with(|c: char| c.is_ascii_lowercase())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn is_region(s: &str) -> bool {
    // e.g. us-east-1, eu-central-2, ap-southeast-4, us-gov-west-1
    let parts: Vec<&str> = s.split('-').collect();
    (3..=4).contains(&parts.len())
        && parts[0].len() == 2
        && parts[0].chars().all(|c| c.is_ascii_lowercase())
        && parts[parts.len() - 1].parse::<u8>().is_ok()
        && parts[1..parts.len() - 1]
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_lowercase()))
}

/// Validates `spec`. Errors make the spec unusable; warnings are advice.
pub fn validate(spec: &InfraSpec) -> ValidationReport {
    let mut r = ValidationReport::default();
    check_header(spec, &mut r);
    check_workloads(spec, &mut r);
    check_data_stores(spec, &mut r);
    check_nfr(spec, &mut r);
    check_environments(spec, &mut r);
    check_org(spec, &mut r);
    r
}

fn check_header(spec: &InfraSpec, r: &mut ValidationReport) {
    if spec.schema_version != SCHEMA_VERSION {
        r.error(
            "schema_version",
            format!(
                "unsupported schema_version {}; this build understands {SCHEMA_VERSION}",
                spec.schema_version
            ),
        );
    }
    if !is_kebab_case(&spec.project) {
        r.error("project", format!("`{}` is not kebab-case", spec.project));
    }
    if !is_region(&spec.region) {
        r.error(
            "region",
            format!("`{}` does not look like an AWS region", spec.region),
        )
        .hint("use a region code such as eu-west-1 or us-east-1");
    }
    if spec.budget.monthly_usd.is_nan() || spec.budget.monthly_usd <= 0.0 {
        r.error("budget.monthly_usd", "budget must be greater than 0");
    }
}

fn check_workloads(spec: &InfraSpec, r: &mut ValidationReport) {
    if spec.workloads.is_empty() {
        r.error("workloads", "at least one workload is required");
    }
    let mut seen = BTreeSet::new();
    for (i, w) in spec.workloads.iter().enumerate() {
        let p = format!("workloads[{i}]");
        if !is_kebab_case(&w.name) {
            r.error(
                format!("{p}.name"),
                format!("`{}` is not kebab-case", w.name),
            );
        }
        if !seen.insert(w.name.as_str()) {
            r.error(
                format!("{p}.name"),
                format!("duplicate workload name `{}`", w.name),
            );
        }
        if let Some(cpu) = w.cpu
            && !CPU_SIZES.iter().any(|s| (s - cpu).abs() < 1e-9)
        {
            r.error(format!("{p}.cpu"), format!("unsupported vCPU size {cpu}"))
                .hint("use one of 0.25, 0.5, 1, 2, 4, 8, 16 (the Fargate task sizes)");
        }
        if let Some(mem) = w.memory_mb
            && !(128..=122_880).contains(&mem)
        {
            r.error(
                format!("{p}.memory_mb"),
                format!("{mem} MiB is outside 128..=122880"),
            );
        }
        let t = &w.traffic;
        if t.rps < 0.0 || t.peak_rps.is_some_and(|p| p < 0.0) {
            r.error(format!("{p}.traffic"), "rps values must be >= 0");
        }
        if t.peak_rps.is_some_and(|p| p < t.rps) {
            r.error(
                format!("{p}.traffic.peak_rps"),
                format!(
                    "peak_rps {} is below the baseline rps {}",
                    t.peak_rps.unwrap_or_default(),
                    t.rps
                ),
            );
        }
        if t.shape == TrafficShape::Spiky && t.peak_rps.is_none() {
            r.error(
                format!("{p}.traffic.peak_rps"),
                "spiky traffic needs peak_rps",
            )
            .hint("the burst size decides between scale-to-zero and pre-provisioned capacity");
        }
        match w.kind {
            WorkloadKind::Worker | WorkloadKind::Batch if w.exposure == Exposure::Public => {
                r.error(
                    format!("{p}.exposure"),
                    format!("a {} has no inbound endpoint and cannot be public", w.kind),
                )
                .hint("expose an HTTP workload that enqueues jobs instead");
            }
            WorkloadKind::StaticSite if w.exposure == Exposure::Internal => {
                r.warn(
                    format!("{p}.exposure"),
                    "internal static sites are served from S3 through a VPC endpoint only",
                );
            }
            WorkloadKind::ContainerService | WorkloadKind::ServerlessApi if t.rps == 0.0 => {
                r.warn(
                    format!("{p}.traffic.rps"),
                    "no traffic estimate; sizing and cost assume a minimal footprint",
                );
            }
            _ => {}
        }
    }
    let compute = spec.workloads.iter().filter(|w| w.needs_compute()).count();
    if !spec.workloads.is_empty() && compute == 0 {
        r.warn(
            "workloads",
            "only static sites: the platform layer will be empty",
        );
    }
}

fn check_data_stores(spec: &InfraSpec, r: &mut ValidationReport) {
    let mut seen = BTreeSet::new();
    for (i, d) in spec.data_stores.iter().enumerate() {
        let p = format!("data_stores[{i}]");
        if !is_kebab_case(&d.name) {
            r.error(
                format!("{p}.name"),
                format!("`{}` is not kebab-case", d.name),
            );
        }
        if !seen.insert(d.name.as_str()) {
            r.error(
                format!("{p}.name"),
                format!("duplicate data store name `{}`", d.name),
            );
        }
        if d.size_gb < 0.0 {
            r.error(format!("{p}.size_gb"), "size must be >= 0");
        }
        if d.engine.is_relational() && d.size_gb > 65_536.0 {
            r.error(
                format!("{p}.size_gb"),
                "relational stores above 64 TiB exceed RDS limits",
            )
            .hint("Aurora scales to 128 TiB; beyond that, shard or move cold data to S3");
        }
        if let Some(rr) = d.read_ratio
            && !(0.0..=1.0).contains(&rr)
        {
            r.error(
                format!("{p}.read_ratio"),
                format!("{rr} is not a fraction between 0 and 1"),
            );
        }
    }
}

fn check_nfr(spec: &InfraSpec, r: &mut ValidationReport) {
    let nfr = &spec.nfr;
    if nfr.rto_minutes == 0 {
        r.error("nfr.rto_minutes", "an RTO of 0 is not achievable")
            .hint("even active-active designs need ~1 minute to shift traffic; use 1 or more");
    }
    if nfr.availability >= Availability::P9999 && nfr.rto_minutes > 5 {
        r.warn(
            "nfr.rto_minutes",
            format!(
                "{} allows ~{:.0} min of downtime a month, but the RTO is {} min: one incident burns the whole budget",
                nfr.availability,
                nfr.availability.downtime_minutes_per_month(),
                nfr.rto_minutes
            ),
        );
    }
    for (i, region) in nfr.data_residency.iter().enumerate() {
        if !is_region(region) {
            r.error(
                format!("nfr.data_residency[{i}]"),
                format!("`{region}` does not look like an AWS region"),
            );
        }
    }
    if !nfr.data_residency.is_empty() && !nfr.data_residency.contains(&spec.region) {
        r.error(
            "nfr.data_residency",
            format!(
                "primary region {} is not in the allowed regions {:?}",
                spec.region, nfr.data_residency
            ),
        );
    }
    if let Some(dr) = nfr.regional_dr {
        if nfr.data_residency.len() == 1 {
            r.error(
                "nfr.regional_dr",
                format!(
                    "regional DR needs a second region, but data_residency only allows {}",
                    nfr.data_residency[0]
                ),
            )
            .hint("add a second allowed region, or drop regional_dr and rely on multi-AZ");
        }
        if dr.rto_minutes == 0 {
            r.error(
                "nfr.regional_dr.rto_minutes",
                "an RTO of 0 is not achievable",
            );
        }
    }
}

fn check_environments(spec: &InfraSpec, r: &mut ValidationReport) {
    if spec.environments.is_empty() {
        r.error("environments", "at least one environment is required");
        return;
    }
    let mut names = BTreeSet::new();
    let mut nets: Vec<(usize, Ipv4Net)> = Vec::new();
    for (i, e) in spec.environments.iter().enumerate() {
        let p = format!("environments[{i}]");
        if !is_kebab_case(&e.name) {
            r.error(
                format!("{p}.name"),
                format!("`{}` is not kebab-case", e.name),
            );
        }
        if !names.insert(e.name.as_str()) {
            r.error(
                format!("{p}.name"),
                format!("duplicate environment `{}`", e.name),
            );
        }
        match e.cidr.parse::<Ipv4Net>() {
            Ok(net) => {
                if net != net.trunc() {
                    r.error(
                        format!("{p}.cidr"),
                        format!(
                            "{} has host bits set; did you mean {}?",
                            e.cidr,
                            net.trunc()
                        ),
                    );
                }
                if !net.addr().is_private() {
                    r.error(
                        format!("{p}.cidr"),
                        format!("{} is not an RFC 1918 range", e.cidr),
                    );
                }
                if !(16..=22).contains(&net.prefix_len()) {
                    r.error(
                        format!("{p}.cidr"),
                        format!("/{} is outside /16../22", net.prefix_len()),
                    )
                    .hint("the subnet plan carves 3 tiers x 3 AZs; /22 is the smallest that fits");
                }
                for (j, other) in &nets {
                    if net.contains(&other.network()) || other.contains(&net.network()) {
                        r.error(
                            format!("{p}.cidr"),
                            format!(
                                "{} overlaps environments[{j}] ({other}); overlapping VPCs cannot be peered or attached to a Transit Gateway",
                                e.cidr
                            ),
                        );
                    }
                }
                nets.push((i, net));
            }
            Err(_) => {
                r.error(
                    format!("{p}.cidr"),
                    format!("`{}` is not an IPv4 CIDR", e.cidr),
                );
            }
        }
        if let Some(b) = e.monthly_budget_usd
            && (b.is_nan() || b <= 0.0)
        {
            r.error(
                format!("{p}.monthly_budget_usd"),
                "budget must be greater than 0",
            );
        }
        if let Some(s) = e.traffic_scale
            && (s.is_nan() || s <= 0.0 || s > 10.0)
        {
            r.error(
                format!("{p}.traffic_scale"),
                format!("{s} is outside (0, 10]"),
            );
        }
        if let Some(az) = e.az_count {
            if !(1..=3).contains(&az) {
                r.error(
                    format!("{p}.az_count"),
                    format!("{az} AZs is outside 1..=3"),
                );
            }
            let availability = e.availability.unwrap_or(spec.nfr.availability);
            let rpo = e.rpo_minutes.unwrap_or(spec.nfr.rpo_minutes);
            if az == 1 && rpo == 0 {
                r.error(
                    format!("{p}.az_count"),
                    "RPO 0 needs synchronous replication to a second AZ, but az_count is 1",
                )
                .hint(
                    "raise az_count to 2, or accept an RPO of 5 minutes (point-in-time recovery)",
                );
            }
            if az == 1 && availability > Availability::P995 {
                r.error(
                    format!("{p}.az_count"),
                    format!(
                        "{availability} cannot be met in a single AZ (single-AZ services are covered at 99.5%)"
                    ),
                )
                .hint("raise az_count to 2, or lower this environment's availability to 99.5");
            }
            if az == 1 {
                r.warn(
                    format!("{p}.az_count"),
                    "load balancers and RDS subnet groups still need subnets in 2 AZs; only compute and NAT are pinned to one",
                );
            }
        }
        if let Some(acct) = &e.account_id
            && (acct.len() != 12 || !acct.chars().all(|c| c.is_ascii_digit()))
        {
            r.error(
                format!("{p}.account_id"),
                format!("`{acct}` is not a 12-digit AWS account id"),
            );
        }
        if spec.org.accounts == AccountStrategy::Multi && e.account_id.is_none() {
            r.warn(
                format!("{p}.account_id"),
                "multi-account strategy without an account id; a placeholder is used",
            );
        }
    }
    let primaries: Vec<&str> = spec
        .environments
        .iter()
        .filter(|e| e.primary)
        .map(|e| e.name.as_str())
        .collect();
    match primaries.len() {
        0 if !spec.environments.iter().any(|e| e.name == "prod") => {
            r.error(
                "environments",
                "no primary environment: mark one with `primary: true` or name it `prod`",
            );
        }
        0 | 1 => {}
        _ => {
            r.error(
                "environments",
                format!("more than one primary environment: {primaries:?}"),
            );
        }
    }
    if spec.org.accounts == AccountStrategy::Multi {
        let mut by_account: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for e in &spec.environments {
            if let Some(a) = &e.account_id {
                by_account.entry(a).or_default().push(&e.name);
            }
        }
        for (acct, envs) in by_account.into_iter().filter(|(_, v)| v.len() > 1) {
            r.error(
                "environments",
                format!("multi-account strategy, but {envs:?} share account {acct}"),
            );
        }
    }
}

fn check_org(spec: &InfraSpec, r: &mut ValidationReport) {
    let org = &spec.org;
    if !is_kebab_case(&org.name) {
        r.error("org.name", format!("`{}` is not kebab-case", org.name));
    }
    let known = ["{org}", "{project}", "{env}", "{component}"];
    let mut rest = org.naming.clone();
    for k in known {
        rest = rest.replace(k, "");
    }
    if rest.contains('{') || rest.contains('}') {
        r.error("org.naming", format!("unknown token in `{}`", org.naming))
            .hint("allowed tokens: {org}, {project}, {env}, {component}");
    }
    if !org.naming.ends_with("-{component}") {
        r.error(
            "org.naming",
            format!("`{}` must end with `-{{component}}`", org.naming),
        )
        .hint("resources are named <prefix>-<component>; e.g. {org}-{env}-{project}-{component}");
    }
    if !org.naming.contains("{env}") {
        r.error(
            "org.naming",
            "the pattern must contain {env}; otherwise environments collide in one account",
        );
    }
    for env in &spec.environments {
        let prefix = super::name_prefix(spec, &env.name);
        let longest = spec
            .workloads
            .iter()
            .filter(|w| w.is_http())
            .map(|w| w.name.len())
            .max()
            .unwrap_or(3);
        // "<prefix>-<workload>" must fit a target group name.
        if prefix.len() + 1 + longest > ELB_NAME_MAX {
            r.error(
                "org.naming",
                format!(
                    "`{prefix}-<workload>` can reach {} characters; target group names are limited to {ELB_NAME_MAX}",
                    prefix.len() + 1 + longest
                ),
            )
            .hint("shorten the org/project slug or the workload names");
        }
    }
    for key in org.mandatory_tags.keys() {
        if key.is_empty() || key.len() > 128 || key.to_ascii_lowercase().starts_with("aws:") {
            r.error(
                format!("org.mandatory_tags.{key}"),
                "tag keys must be 1-128 characters and must not start with `aws:`",
            );
        }
    }
    if let Some(repo) = &org.github_repository {
        let parts: Vec<&str> = repo.split('/').collect();
        if parts.len() != 2 || parts.iter().any(|p| p.is_empty()) {
            r.error(
                "org.github_repository",
                format!("`{repo}` is not `owner/name`"),
            );
        }
    }
}
