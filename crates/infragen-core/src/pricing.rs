//! Versioned, dated, approximate on-disk price table.
//!
//! The embedded table (`data/price-table.json`) holds us-east-1 list prices plus a per-region
//! multiplier. It is deliberately approximate: infragen uses it to compare architectures and
//! to tell you when a budget cannot pay for the NFRs, not to forecast an invoice. A custom
//! table can be passed with `--prices`; it is checked for every key the engine uses.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context as _, bail};
use serde::{Deserialize, Serialize};

use crate::layer::Layer;

const EMBEDDED_TABLE: &str = include_str!("../data/price-table.json");

/// Price keys the engine reads. Load fails if a table lacks any of them.
pub mod keys {
    pub const FARGATE_VCPU_HOUR: &str = "fargate.arm.vcpu_hour";
    pub const FARGATE_GB_HOUR: &str = "fargate.arm.gb_hour";
    pub const LAMBDA_REQUESTS: &str = "lambda.requests_per_million";
    pub const LAMBDA_GB_SECOND: &str = "lambda.arm.gb_second";
    pub const APIGW_HTTP_REQUESTS: &str = "apigw.http.requests_per_million";
    pub const APIGW_REST_REQUESTS: &str = "apigw.rest.requests_per_million";
    pub const EKS_CLUSTER_HOUR: &str = "eks.cluster_hour";
    pub const EBS_GP3_GB_MONTH: &str = "ec2.gp3_gb_month";
    pub const ALB_HOUR: &str = "alb.hour";
    pub const ALB_LCU_HOUR: &str = "alb.lcu_hour";
    pub const NAT_HOUR: &str = "nat.hour";
    pub const NAT_GB: &str = "nat.gb";
    pub const VPCE_INTERFACE_HOUR: &str = "vpce.interface_hour";
    pub const VPCE_GB: &str = "vpce.gb";
    pub const PUBLIC_IPV4_HOUR: &str = "public_ipv4.hour";
    pub const RDS_GP3_GB_MONTH: &str = "rds.gp3_gb_month";
    pub const RDS_BACKUP_GB_MONTH: &str = "rds.backup_gb_month";
    pub const AURORA_ACU_HOUR: &str = "aurora.acu_hour";
    pub const AURORA_STORAGE_GB_MONTH: &str = "aurora.storage_gb_month";
    pub const AURORA_IO_PER_MILLION: &str = "aurora.io_per_million";
    pub const RDS_PROXY_VCPU_HOUR: &str = "rds_proxy.vcpu_hour";
    pub const CACHE_SERVERLESS_GB_HOUR: &str = "elasticache.serverless.gb_hour";
    pub const CACHE_SERVERLESS_ECPU: &str = "elasticache.serverless.ecpu_per_million";
    pub const DYNAMODB_WRU: &str = "dynamodb.wru_per_million";
    pub const DYNAMODB_RRU: &str = "dynamodb.rru_per_million";
    pub const DYNAMODB_GB_MONTH: &str = "dynamodb.gb_month";
    pub const DYNAMODB_PITR_GB_MONTH: &str = "dynamodb.pitr_gb_month";
    pub const S3_GB_MONTH: &str = "s3.standard_gb_month";
    pub const CLOUDFRONT_GB: &str = "cloudfront.gb";
    pub const CLOUDFRONT_REQUESTS: &str = "cloudfront.https_per_10k";
    pub const WAF_ACL_MONTH: &str = "waf.web_acl_month";
    pub const WAF_RULE_MONTH: &str = "waf.rule_month";
    pub const WAF_REQUESTS: &str = "waf.requests_per_million";
    pub const KMS_KEY_MONTH: &str = "kms.key_month";
    pub const KMS_REQUESTS: &str = "kms.requests_per_10k";
    pub const SECRET_MONTH: &str = "secrets.secret_month";
    pub const SQS_REQUESTS: &str = "sqs.requests_per_million";
    pub const ECR_GB_MONTH: &str = "ecr.gb_month";
    pub const LOGS_INGEST_GB: &str = "logs.ingest_gb";
    pub const LOGS_STORAGE_GB_MONTH: &str = "logs.storage_gb_month";
    pub const METRIC_MONTH: &str = "cloudwatch.metric_month";
    pub const ALARM_MONTH: &str = "cloudwatch.alarm_month";
    pub const DASHBOARD_MONTH: &str = "cloudwatch.dashboard_month";
    pub const CONTAINER_INSIGHTS_TASK_MONTH: &str = "container_insights.task_month";
    pub const XRAY_TRACES: &str = "xray.traces_per_million";
    pub const AMP_SAMPLES: &str = "amp.samples_per_10m";
    pub const BACKUP_WARM_GB_MONTH: &str = "backup.warm_gb_month";
    pub const BACKUP_RDS_GB_MONTH: &str = "backup.rds_snapshot_gb_month";
    pub const INTER_REGION_GB: &str = "transfer.inter_region_gb";
    pub const GUARDDUTY_EVENTS: &str = "guardduty.events_per_million";
    pub const GUARDDUTY_FLOW_GB: &str = "guardduty.flow_dns_gb";
    pub const CONFIG_ITEM: &str = "config.item";
    pub const CONFIG_EVALUATION: &str = "config.rule_evaluation";
    pub const SECURITYHUB_CHECK: &str = "securityhub.check";
    pub const CLOUDTRAIL_S3_GB_MONTH: &str = "cloudtrail.s3_gb_month";

    pub const ALL: &[&str] = &[
        FARGATE_VCPU_HOUR,
        FARGATE_GB_HOUR,
        LAMBDA_REQUESTS,
        LAMBDA_GB_SECOND,
        APIGW_HTTP_REQUESTS,
        APIGW_REST_REQUESTS,
        EKS_CLUSTER_HOUR,
        EBS_GP3_GB_MONTH,
        ALB_HOUR,
        ALB_LCU_HOUR,
        NAT_HOUR,
        NAT_GB,
        VPCE_INTERFACE_HOUR,
        VPCE_GB,
        PUBLIC_IPV4_HOUR,
        RDS_GP3_GB_MONTH,
        RDS_BACKUP_GB_MONTH,
        AURORA_ACU_HOUR,
        AURORA_STORAGE_GB_MONTH,
        AURORA_IO_PER_MILLION,
        RDS_PROXY_VCPU_HOUR,
        CACHE_SERVERLESS_GB_HOUR,
        CACHE_SERVERLESS_ECPU,
        DYNAMODB_WRU,
        DYNAMODB_RRU,
        DYNAMODB_GB_MONTH,
        DYNAMODB_PITR_GB_MONTH,
        S3_GB_MONTH,
        CLOUDFRONT_GB,
        CLOUDFRONT_REQUESTS,
        WAF_ACL_MONTH,
        WAF_RULE_MONTH,
        WAF_REQUESTS,
        KMS_KEY_MONTH,
        KMS_REQUESTS,
        SECRET_MONTH,
        SQS_REQUESTS,
        ECR_GB_MONTH,
        LOGS_INGEST_GB,
        LOGS_STORAGE_GB_MONTH,
        METRIC_MONTH,
        ALARM_MONTH,
        DASHBOARD_MONTH,
        CONTAINER_INSIGHTS_TASK_MONTH,
        XRAY_TRACES,
        AMP_SAMPLES,
        BACKUP_WARM_GB_MONTH,
        BACKUP_RDS_GB_MONTH,
        INTER_REGION_GB,
        GUARDDUTY_EVENTS,
        GUARDDUTY_FLOW_GB,
        CONFIG_ITEM,
        CONFIG_EVALUATION,
        SECURITYHUB_CHECK,
        CLOUDTRAIL_S3_GB_MONTH,
    ];

    /// Instance classes the sizing code can pick, smallest first. Each needs a
    /// `<family>.<class>.hour` entry.
    pub const RDS_CLASSES: &[&str] = &[
        "db.t4g.micro",
        "db.t4g.small",
        "db.t4g.medium",
        "db.m7g.large",
        "db.m7g.xlarge",
        "db.m7g.2xlarge",
    ];
    pub const AURORA_CLASSES: &[&str] = &[
        "db.t4g.medium",
        "db.r7g.large",
        "db.r7g.xlarge",
        "db.r7g.2xlarge",
    ];
    pub const CACHE_CLASSES: &[&str] = &["cache.t4g.small", "cache.m7g.large"];
    pub const EC2_NODE_CLASSES: &[&str] = &["m7g.large", "m7g.xlarge"];

    pub fn rds_class(class: &str) -> String {
        format!("rds.{class}.hour")
    }
    pub fn aurora_class(class: &str) -> String {
        format!("aurora.{class}.hour")
    }
    pub fn cache_class(class: &str) -> String {
        format!("elasticache.{class}.hour")
    }
    pub fn ec2_class(class: &str) -> String {
        format!("ec2.{class}.hour")
    }

    /// Every key, static and per-class.
    pub fn required() -> Vec<String> {
        let mut v: Vec<String> = ALL.iter().map(|k| (*k).to_owned()).collect();
        v.extend(RDS_CLASSES.iter().map(|c| rds_class(c)));
        v.extend(AURORA_CLASSES.iter().map(|c| aurora_class(c)));
        v.extend(CACHE_CLASSES.iter().map(|c| cache_class(c)));
        v.extend(EC2_NODE_CLASSES.iter().map(|c| ec2_class(c)));
        v
    }
}

/// One unit price.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Price {
    pub usd: f64,
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// The on-disk price table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PriceTable {
    pub schema: u32,
    pub version: String,
    pub as_of: String,
    pub currency: String,
    pub approximate: bool,
    pub source: String,
    pub disclaimer: String,
    pub hours_per_month: f64,
    pub default_region_multiplier: f64,
    pub region_multipliers: BTreeMap<String, f64>,
    pub prices: BTreeMap<String, Price>,
}

/// Provenance shown next to every cost figure.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PriceInfo {
    pub version: String,
    pub as_of: String,
    pub currency: String,
    pub approximate: bool,
    pub disclaimer: String,
}

impl PriceTable {
    /// The table compiled into the binary.
    pub fn embedded() -> Self {
        Self::from_json(EMBEDDED_TABLE).expect("embedded price table is valid")
    }

    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let json = std::fs::read_to_string(path)
            .with_context(|| format!("reading price table {}", path.display()))?;
        Self::from_json(&json).with_context(|| format!("price table {}", path.display()))
    }

    pub fn from_json(json: &str) -> anyhow::Result<Self> {
        let table: Self = serde_json::from_str(json).context("invalid price table JSON")?;
        if table.schema != 1 {
            bail!("unsupported price table schema {}", table.schema);
        }
        let missing: Vec<String> = keys::required()
            .into_iter()
            .filter(|k| !table.prices.contains_key(k))
            .collect();
        if !missing.is_empty() {
            bail!("price table is missing keys: {}", missing.join(", "));
        }
        if let Some((k, _)) = table.prices.iter().find(|(_, p)| p.usd < 0.0) {
            bail!("negative price for {k}");
        }
        Ok(table)
    }

    pub fn info(&self) -> PriceInfo {
        PriceInfo {
            version: self.version.clone(),
            as_of: self.as_of.clone(),
            currency: self.currency.clone(),
            approximate: self.approximate,
            disclaimer: self.disclaimer.clone(),
        }
    }

    /// Regional multiplier, and whether the region is actually listed.
    pub fn multiplier(&self, region: &str) -> (f64, bool) {
        match self.region_multipliers.get(region) {
            Some(m) => (*m, true),
            None => (self.default_region_multiplier, false),
        }
    }

    /// A view of the table for one region.
    pub fn for_region<'a>(&'a self, region: &str) -> Pricer<'a> {
        Pricer {
            table: self,
            multiplier: self.multiplier(region).0,
        }
    }
}

/// Unit prices for one region, plus helpers that produce explained [`CostLine`]s.
#[derive(Debug, Clone, Copy)]
pub struct Pricer<'a> {
    table: &'a PriceTable,
    multiplier: f64,
}

impl Pricer<'_> {
    /// Regional unit price. Keys are validated when the table is loaded, so a missing key
    /// here is a programming error.
    pub fn unit(&self, key: &str) -> f64 {
        let p = self
            .table
            .prices
            .get(key)
            .unwrap_or_else(|| panic!("price key `{key}` missing; add it to pricing::keys"));
        p.usd * self.multiplier
    }

    pub fn hours(&self) -> f64 {
        self.table.hours_per_month
    }

    /// `count` things billed per hour, all month.
    pub fn hourly(
        &self,
        layer: Layer,
        component: &str,
        item: &str,
        count: f64,
        key: &str,
    ) -> CostLine {
        let unit = self.unit(key);
        CostLine {
            layer,
            component: component.to_owned(),
            item: item.to_owned(),
            monthly_usd: count * unit * self.hours(),
            basis: format!(
                "{} x ${} per {} x {} h",
                fmt_qty(count),
                fmt_price(unit),
                self.unit_name(key),
                self.hours()
            ),
        }
    }

    /// A metered quantity per month (`qty` in the key's unit).
    pub fn usage(
        &self,
        layer: Layer,
        component: &str,
        item: &str,
        qty: f64,
        key: &str,
    ) -> CostLine {
        let unit = self.unit(key);
        CostLine {
            layer,
            component: component.to_owned(),
            item: item.to_owned(),
            monthly_usd: qty * unit,
            basis: format!(
                "{} x ${} per {}",
                fmt_qty(qty),
                fmt_price(unit),
                self.unit_name(key)
            ),
        }
    }

    fn unit_name(&self, key: &str) -> &str {
        self.table
            .prices
            .get(key)
            .map(|p| p.unit.as_str())
            .unwrap_or("unit")
    }
}

/// One explained line of a cost estimate.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CostLine {
    pub layer: Layer,
    /// Logical component, e.g. `nat-gateway`, `database:main`.
    pub component: String,
    pub item: String,
    pub monthly_usd: f64,
    /// Human-readable formula, so every number can be checked by hand.
    pub basis: String,
}

pub fn total(lines: &[CostLine]) -> f64 {
    lines.iter().map(|l| l.monthly_usd).sum()
}

fn fmt_qty(q: f64) -> String {
    if (q - q.round()).abs() < 1e-9 || q >= 100.0 {
        format!("{q:.0}")
    } else {
        format!("{q:.2}")
    }
}

fn fmt_price(p: f64) -> String {
    if p >= 1.0 {
        format!("{p:.2}")
    } else {
        let s = format!("{p:.7}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

/// `$1,234` style formatting for reports.
pub fn usd(v: f64) -> String {
    let rounded = v.round() as i64;
    let neg = rounded < 0;
    let digits = rounded.abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if neg {
        format!("-${out}")
    } else {
        format!("${out}")
    }
}

/// `+$12` / `-$3` / `$0` for deltas.
pub fn usd_delta(v: f64) -> String {
    if v.round() == 0.0 {
        "$0".to_owned()
    } else if v > 0.0 {
        format!("+{}", usd(v))
    } else {
        usd(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_table_has_every_key_and_metadata() {
        let t = PriceTable::embedded();
        assert!(t.approximate);
        assert_eq!(t.as_of, "2026-12-01");
        assert!(t.disclaimer.contains("APPROXIMATE"));
        for k in keys::required() {
            assert!(t.prices.contains_key(&k), "{k}");
        }
    }

    #[test]
    fn missing_keys_fail_to_load() {
        let mut t = PriceTable::embedded();
        t.prices.remove(keys::NAT_HOUR);
        let err = PriceTable::from_json(&serde_json::to_string(&t).unwrap()).unwrap_err();
        assert!(err.to_string().contains("nat.hour"));
    }

    #[test]
    fn regional_multiplier_applies() {
        let t = PriceTable::embedded();
        let us = t.for_region("us-east-1").unit(keys::NAT_HOUR);
        let eu = t.for_region("eu-central-1").unit(keys::NAT_HOUR);
        assert!(eu > us);
        assert_eq!(t.multiplier("mars-north-1"), (1.15, false));
    }

    #[test]
    fn nat_gateway_month_matches_list_price() {
        let t = PriceTable::embedded();
        let line = t.for_region("us-east-1").hourly(
            Layer::Network,
            "nat",
            "NAT gateway",
            1.0,
            keys::NAT_HOUR,
        );
        assert!((line.monthly_usd - 32.85).abs() < 0.01);
        assert!(line.basis.contains("730"));
    }

    #[test]
    fn money_formatting() {
        assert_eq!(usd(1234.4), "$1,234");
        assert_eq!(usd(12.0), "$12");
        assert_eq!(usd_delta(-3.2), "-$3");
        assert_eq!(usd_delta(0.2), "$0");
        assert_eq!(usd_delta(40.0), "+$40");
    }
}
