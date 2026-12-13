//! Snapshot -> `import {}` blocks, resource skeletons per environment/layer, and findings.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};

use infragen_core::layer::Layer;
use infragen_core::render::table::Table;
use serde::Serialize;

use super::model::*;
use crate::hcl::{Body, Value};
use crate::{GeneratedFile, Output};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    High,
    Medium,
    Low,
    Info,
}

impl fmt::Display for Severity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Critical => "critical",
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
            Self::Info => "info",
        })
    }
}

/// `Unsafe`: a security or resilience problem to fix after adoption.
/// `DriftProne`: a setting that will fight Terraform unless handled at import time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FindingKind {
    Unsafe,
    DriftProne,
}

impl fmt::Display for FindingKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unsafe => "unsafe",
            Self::DriftProne => "drift-prone",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Finding {
    pub severity: Severity,
    pub kind: FindingKind,
    /// Terraform address (or `account`).
    pub resource: String,
    pub message: String,
    pub remediation: String,
}

/// One resource to adopt.
#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    pub env: String,
    pub layer: Layer,
    pub tf_type: &'static str,
    pub name: String,
    pub id: String,
    pub body: Body,
}

impl Imported {
    pub fn address(&self) -> String {
        format!("{}.{}", self.tf_type, self.name)
    }
}

#[derive(Debug, Clone, Default)]
pub struct ImportPlan {
    pub account_id: String,
    pub region: String,
    pub resources: Vec<Imported>,
    pub findings: Vec<Finding>,
}

impl ImportPlan {
    pub fn count(&self, layer: Layer) -> usize {
        self.resources.iter().filter(|r| r.layer == layer).count()
    }
}

/// Deprecated or soon-deprecated Lambda runtimes.
const DEPRECATED_RUNTIMES: [&str; 9] = [
    "python3.7",
    "python3.8",
    "nodejs12.x",
    "nodejs14.x",
    "nodejs16.x",
    "java8",
    "go1.x",
    "ruby2.7",
    "dotnet6",
];
const ADMIN_PORTS: [i64; 7] = [22, 3389, 3306, 5432, 6379, 27017, 9200];

#[derive(Default)]
struct Builder {
    plan: ImportPlan,
    names: BTreeSet<String>,
    /// Resource id -> (env, layer, address), for references between skeletons.
    addresses: BTreeMap<String, (String, Layer, String)>,
}

impl Builder {
    fn add(
        &mut self,
        env: &str,
        layer: Layer,
        tf_type: &'static str,
        label: &str,
        id: &str,
        body: Body,
    ) -> String {
        let base = sanitize(label);
        let mut name = base.clone();
        let mut n = 2;
        while !self.names.insert(format!("{env}/{tf_type}.{name}")) {
            name = format!("{base}_{n}");
            n += 1;
        }
        let address = format!("{tf_type}.{name}");
        self.addresses
            .insert(id.to_owned(), (env.to_owned(), layer, address.clone()));
        self.plan.resources.push(Imported {
            env: env.to_owned(),
            layer,
            tf_type,
            name,
            id: id.to_owned(),
            body,
        });
        address
    }

    fn finding(
        &mut self,
        severity: Severity,
        kind: FindingKind,
        resource: &str,
        message: String,
        remediation: &str,
    ) {
        self.plan.findings.push(Finding {
            severity,
            kind,
            resource: resource.to_owned(),
            message,
            remediation: remediation.to_owned(),
        });
    }

    /// A reference to an adopted resource's attribute, or the literal id when that resource
    /// lives in another environment/layer (or was not discovered).
    fn reference(&self, id: &str, attr: &str, env: &str, layer: Layer) -> Value {
        match self.addresses.get(id) {
            Some((e, l, addr)) if e == env && *l == layer => Value::raw(format!("{addr}.{attr}")),
            _ => Value::str(id),
        }
    }
}

/// Builds the import plan. Environment comes from the `Environment` (or `env`) tag;
/// untagged resources go to `unassigned` and are flagged.
pub fn plan(s: &Snapshot) -> ImportPlan {
    let mut b = Builder::default();
    b.plan.account_id = s.account_id.clone();
    b.plan.region = s.region.clone();
    let mut untagged: Vec<String> = Vec::new();
    let mut env_of = |tags: &BTreeMap<String, String>, what: &str| -> String {
        let env = tags
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("environment") || k.eq_ignore_ascii_case("env"))
            .map(|(_, v)| sanitize(&v.to_lowercase()).replace('_', "-"));
        env.unwrap_or_else(|| {
            untagged.push(what.to_owned());
            "unassigned".to_owned()
        })
    };

    // ---- network --------------------------------------------------------------------------
    let mut vpc_env: BTreeMap<String, String> = BTreeMap::new();
    for v in &s.vpcs {
        let tags = tag_map(&v.tags);
        if v.is_default && v.tags.is_empty() {
            b.finding(
                Severity::Low,
                FindingKind::Unsafe,
                &v.vpc_id,
                format!("default VPC {} exists; workloads launched without a subnet land here with public IPs", v.vpc_id),
                "Delete the default VPC in every region you do not use, or leave it unmanaged on purpose (not imported).",
            );
            continue;
        }
        let env = env_of(&tags, &v.vpc_id);
        vpc_env.insert(v.vpc_id.clone(), env.clone());
        let body = Body::new()
            .attr("cidr_block", v.cidr_block.as_str())
            .attr("enable_dns_support", true)
            .attr("enable_dns_hostnames", true)
            .attr("tags", tags_value(&tags));
        b.add(
            &env,
            Layer::Network,
            "aws_vpc",
            &name_or(&tags, &v.vpc_id),
            &v.vpc_id,
            body,
        );
    }
    for sn in &s.subnets {
        let tags = tag_map(&sn.tags);
        let Some(env) = vpc_env.get(&sn.vpc_id).cloned() else {
            continue;
        };
        let vpc = b.reference(&sn.vpc_id, "id", &env, Layer::Network);
        let body = Body::new()
            .attr("vpc_id", vpc)
            .attr("cidr_block", sn.cidr_block.as_str())
            .attr("availability_zone", sn.availability_zone.as_str())
            .attr("map_public_ip_on_launch", sn.map_public_ip_on_launch)
            .attr("tags", tags_value(&tags));
        let addr = b.add(
            &env,
            Layer::Network,
            "aws_subnet",
            &name_or(&tags, &sn.subnet_id),
            &sn.subnet_id,
            body,
        );
        if sn.map_public_ip_on_launch && !name_or(&tags, "").contains("public") {
            b.finding(
                Severity::Low,
                FindingKind::Unsafe,
                &addr,
                format!("subnet {} assigns public IPs on launch but is not named as a public subnet", sn.subnet_id),
                "Set map_public_ip_on_launch = false; only load balancers and NAT gateways belong in public subnets.",
            );
        }
    }
    for n in s.nat_gateways.iter().filter(|n| n.state != "deleted") {
        let tags = tag_map(&n.tags);
        let Some(env) = vpc_env.get(&n.vpc_id).cloned() else {
            continue;
        };
        let subnet = b.reference(&n.subnet_id, "id", &env, Layer::Network);
        let body = Body::new()
            .attr("subnet_id", subnet)
            .attr(
                "connectivity_type",
                if n.connectivity_type.is_empty() {
                    "public"
                } else {
                    n.connectivity_type.as_str()
                },
            )
            .attr("tags", tags_value(&tags));
        b.add(
            &env,
            Layer::Network,
            "aws_nat_gateway",
            &name_or(&tags, &n.nat_gateway_id),
            &n.nat_gateway_id,
            body,
        );
    }
    let mut sg_env: BTreeMap<String, String> = BTreeMap::new();
    for g in &s.security_groups {
        if g.group_name == "default" {
            continue;
        }
        let tags = tag_map(&g.tags);
        let env = vpc_env
            .get(&g.vpc_id)
            .cloned()
            .unwrap_or_else(|| env_of(&tags, &g.group_id));
        sg_env.insert(g.group_id.clone(), env.clone());
        let vpc = b.reference(&g.vpc_id, "id", &env, Layer::Network);
        let body = Body::new()
            .attr("name", g.group_name.as_str())
            .attr("description", g.description.as_str())
            .attr("vpc_id", vpc)
            .attr("tags", tags_value(&tags))
            .blank()
            .comment("Rules are adopted as separate aws_vpc_security_group_*_rule resources below;")
            .comment(
                "never add inline ingress/egress blocks here or the two will fight on every plan.",
            );
        b.add(
            &env,
            Layer::Network,
            "aws_security_group",
            &g.group_name,
            &g.group_id,
            body,
        );
    }
    for r in &s.security_group_rules {
        let Some(env) = sg_env.get(&r.group_id).cloned() else {
            continue;
        };
        let tf_type = if r.is_egress {
            "aws_vpc_security_group_egress_rule"
        } else {
            "aws_vpc_security_group_ingress_rule"
        };
        let sg = b.reference(&r.group_id, "id", &env, Layer::Network);
        let mut body = Body::new()
            .attr("security_group_id", sg)
            .attr("ip_protocol", r.ip_protocol.as_str());
        if r.ip_protocol != "-1" {
            if let Some(p) = r.from_port {
                body.push_attr("from_port", Value::Number(p as f64));
            }
            if let Some(p) = r.to_port {
                body.push_attr("to_port", Value::Number(p as f64));
            }
        }
        if let Some(c) = &r.cidr_ipv4 {
            body.push_attr("cidr_ipv4", c.as_str());
        }
        if let Some(c) = &r.cidr_ipv6 {
            body.push_attr("cidr_ipv6", c.as_str());
        }
        if let Some(g) = &r.referenced_group_info {
            let reference = b.reference(&g.group_id, "id", &env, Layer::Network);
            body.push_attr("referenced_security_group_id", reference);
        }
        if let Some(d) = &r.description {
            body.push_attr("description", d.as_str());
        }
        let group_name = b
            .addresses
            .get(&r.group_id)
            .and_then(|(_, _, a)| a.split('.').nth(1))
            .unwrap_or("sg")
            .to_owned();
        let label = format!(
            "{group_name}_{}_{}",
            if r.is_egress { "egress" } else { "ingress" },
            r.from_port.unwrap_or(0)
        );
        let addr = b.add(
            &env,
            Layer::Network,
            tf_type,
            &label,
            &r.security_group_rule_id,
            body,
        );
        let open =
            r.cidr_ipv4.as_deref() == Some("0.0.0.0/0") || r.cidr_ipv6.as_deref() == Some("::/0");
        if open && !r.is_egress {
            let (from, to) = (r.from_port.unwrap_or(0), r.to_port.unwrap_or(65535));
            let web_only =
                from >= 80 && to <= 443 && (from == 80 || from == 443) && (to == 80 || to == 443);
            if r.ip_protocol == "-1" || !web_only {
                let admin =
                    r.ip_protocol == "-1" || ADMIN_PORTS.iter().any(|p| (from..=to).contains(p));
                b.finding(
                    if admin { Severity::Critical } else { Severity::High },
                    FindingKind::Unsafe,
                    &addr,
                    format!("{} open to the internet on ports {from}-{to} ({})", r.group_id, r.ip_protocol),
                    "Remove the rule; use SSM Session Manager instead of SSH/RDP and security-group references instead of CIDRs for databases.",
                );
            }
        }
    }

    // ---- data -----------------------------------------------------------------------------
    for db in s
        .db_instances
        .iter()
        .filter(|d| d.db_cluster_identifier.is_none())
    {
        let tags = tag_map(&db.tag_list);
        let env = env_of(&tags, &db.db_instance_identifier);
        let managed_secret = db.master_user_secret.is_some();
        let mut ignore = vec!["password"];
        if !managed_secret {
            ignore.push("manage_master_user_password");
        }
        let body = Body::new()
            .attr("identifier", db.db_instance_identifier.as_str())
            .attr("engine", db.engine.as_str())
            .attr("engine_version", db.engine_version.as_str())
            .attr("instance_class", db.db_instance_class.as_str())
            .attr("allocated_storage", db.allocated_storage)
            .attr("multi_az", db.multi_az)
            .attr("publicly_accessible", db.publicly_accessible)
            .attr("storage_encrypted", db.storage_encrypted)
            .attr("backup_retention_period", db.backup_retention_period)
            .attr("deletion_protection", db.deletion_protection)
            .attr(
                "manage_master_user_password",
                if managed_secret {
                    Value::Bool(true)
                } else {
                    Value::Null
                },
            )
            .attr("tags", tags_value(&tags))
            .blank()
            .block(
                "lifecycle",
                &[],
                Body::new().attr(
                    "ignore_changes",
                    Value::raw(format!("[{}]", ignore.join(", "))),
                ),
            );
        let addr = b.add(
            &env,
            Layer::Data,
            "aws_db_instance",
            &db.db_instance_identifier,
            &db.db_instance_identifier,
            body,
        );
        db_findings(
            &mut b,
            &addr,
            &db.db_instance_identifier,
            db.publicly_accessible,
            db.storage_encrypted,
            db.backup_retention_period,
            db.deletion_protection,
            managed_secret,
        );
        if !db.multi_az && env.contains("prod") {
            b.finding(
                Severity::Medium,
                FindingKind::Unsafe,
                &addr,
                format!("{} is single-AZ in a production environment", db.db_instance_identifier),
                "Enable Multi-AZ (a short failover during the change) if the availability target is 99.9% or higher.",
            );
        }
    }
    for c in &s.db_clusters {
        let tags = tag_map(&c.tag_list);
        let env = env_of(&tags, &c.db_cluster_identifier);
        let managed_secret = c.master_user_secret.is_some();
        let body = Body::new()
            .attr("cluster_identifier", c.db_cluster_identifier.as_str())
            .attr("engine", c.engine.as_str())
            .attr("engine_version", c.engine_version.as_str())
            .attr("storage_encrypted", c.storage_encrypted)
            .attr("backup_retention_period", c.backup_retention_period)
            .attr("deletion_protection", c.deletion_protection)
            .attr("tags", tags_value(&tags))
            .blank()
            .block(
                "lifecycle",
                &[],
                Body::new().attr("ignore_changes", Value::raw("[master_password]")),
            );
        let addr = b.add(
            &env,
            Layer::Data,
            "aws_rds_cluster",
            &c.db_cluster_identifier,
            &c.db_cluster_identifier,
            body,
        );
        db_findings(
            &mut b,
            &addr,
            &c.db_cluster_identifier,
            false,
            c.storage_encrypted,
            c.backup_retention_period,
            c.deletion_protection,
            managed_secret,
        );
    }
    for bk in &s.buckets {
        let tags = tag_map(&bk.tags);
        let env = env_of(&tags, &bk.name);
        let addr = b.add(
            &env,
            Layer::Data,
            "aws_s3_bucket",
            &bk.name,
            &bk.name,
            Body::new()
                .attr("bucket", bk.name.as_str())
                .attr("tags", tags_value(&tags)),
        );
        let bucket_ref = Value::raw(format!("{addr}.id"));
        let pab = bk.public_access_block.clone().unwrap_or_default();
        b.add(
            &env,
            Layer::Data,
            "aws_s3_bucket_public_access_block",
            &bk.name,
            &bk.name,
            Body::new()
                .attr("bucket", bucket_ref)
                .attr("block_public_acls", pab.block_public_acls)
                .attr("block_public_policy", pab.block_public_policy)
                .attr("ignore_public_acls", pab.ignore_public_acls)
                .attr("restrict_public_buckets", pab.restrict_public_buckets),
        );
        if !pab.all_blocked() {
            b.finding(
                Severity::High,
                FindingKind::Unsafe,
                &addr,
                format!("bucket {} does not block all public access", bk.name),
                "Set all four public access block flags to true (and enable the account-level block); serve public content through CloudFront with OAC.",
            );
        }
        if bk.versioning.as_deref() != Some("Enabled") {
            b.finding(
                Severity::Low,
                FindingKind::Unsafe,
                &addr,
                format!("bucket {} has versioning {}", bk.name, bk.versioning.as_deref().unwrap_or("never enabled")),
                "Enable versioning (aws_s3_bucket_versioning) with a noncurrent-version expiry rule.",
            );
        }
    }
    for t in &s.tables {
        let tags = tag_map(&t.tags);
        let env = env_of(&tags, &t.table_name);
        let hash = t
            .key_schema
            .iter()
            .find(|k| k.key_type == "HASH")
            .map(|k| k.attribute_name.clone());
        let range = t
            .key_schema
            .iter()
            .find(|k| k.key_type == "RANGE")
            .map(|k| k.attribute_name.clone());
        let mut body = Body::new()
            .attr("name", t.table_name.as_str())
            .attr(
                "billing_mode",
                t.billing_mode_summary
                    .as_ref()
                    .map_or("PROVISIONED", |m| m.billing_mode.as_str()),
            )
            .attr("hash_key", Value::opt_str(hash))
            .attr("range_key", Value::opt_str(range))
            .attr("deletion_protection_enabled", t.deletion_protection_enabled)
            .attr("tags", tags_value(&tags));
        for a in &t.attribute_definitions {
            body.push_blank();
            body.push_block(
                "attribute",
                &[],
                Body::new()
                    .attr("name", a.attribute_name.as_str())
                    .attr("type", a.attribute_type.as_str()),
            );
        }
        body.push_blank();
        body.push_block(
            "point_in_time_recovery",
            &[],
            Body::new().attr("enabled", t.pitr_enabled),
        );
        let provisioned = t
            .billing_mode_summary
            .as_ref()
            .is_none_or(|m| m.billing_mode != "PAY_PER_REQUEST");
        if provisioned {
            body.push_blank();
            body.push_block(
                "lifecycle",
                &[],
                Body::new().attr(
                    "ignore_changes",
                    Value::raw("[read_capacity, write_capacity]"),
                ),
            );
        }
        let addr = b.add(
            &env,
            Layer::Data,
            "aws_dynamodb_table",
            &t.table_name,
            &t.table_name,
            body,
        );
        if !t.pitr_enabled {
            b.finding(
                Severity::Medium,
                FindingKind::Unsafe,
                &addr,
                format!("table {} has point-in-time recovery disabled", t.table_name),
                "Enable PITR (35 days of continuous backups).",
            );
        }
        if provisioned {
            b.finding(
                Severity::Info,
                FindingKind::DriftProne,
                &addr,
                format!("table {} uses provisioned capacity; auto scaling changes read/write capacity outside Terraform", t.table_name),
                "The skeleton ignores read_capacity/write_capacity; manage scaling with aws_appautoscaling_* resources.",
            );
        }
    }
    for q in &s.queues {
        let env = env_of(&q.tags, &q.name);
        let attr = |k: &str| q.attributes.get(k).cloned();
        let mut body = Body::new().attr("name", q.name.as_str());
        if let Some(v) = attr("VisibilityTimeout").and_then(|v| v.parse::<u32>().ok()) {
            body.push_attr("visibility_timeout_seconds", v);
        }
        let sse = attr("SqsManagedSseEnabled").as_deref() == Some("true")
            || attr("KmsMasterKeyId").is_some();
        if let Some(k) = attr("KmsMasterKeyId") {
            body.push_attr("kms_master_key_id", k);
        } else {
            body.push_attr("sqs_managed_sse_enabled", sse);
        }
        if let Some(r) = attr("RedrivePolicy") {
            body.push_attr("redrive_policy", r);
        }
        body.push_attr("tags", tags_value(&q.tags));
        let addr = b.add(&env, Layer::Data, "aws_sqs_queue", &q.name, &q.url, body);
        if !sse {
            b.finding(
                Severity::Medium,
                FindingKind::Unsafe,
                &addr,
                format!("queue {} is not encrypted at rest", q.name),
                "Enable SQS managed SSE (free) or a KMS key.",
            );
        }
        if attr("RedrivePolicy").is_none() && !q.name.ends_with("dlq") {
            b.finding(
                Severity::Low,
                FindingKind::Unsafe,
                &addr,
                format!(
                    "queue {} has no dead-letter queue: poison messages retry until they expire",
                    q.name
                ),
                "Add a DLQ with maxReceiveCount 5 and alarm on its depth.",
            );
        }
    }

    // ---- edge -----------------------------------------------------------------------------
    for lb in &s.load_balancers {
        let tags = tag_map(&lb.tags);
        let env = vpc_env
            .get(&lb.vpc_id)
            .cloned()
            .unwrap_or_else(|| env_of(&tags, &lb.load_balancer_name));
        let body = Body::new()
            .attr("name", lb.load_balancer_name.as_str())
            .attr(
                "load_balancer_type",
                if lb.kind.is_empty() {
                    "application"
                } else {
                    lb.kind.as_str()
                },
            )
            .attr("internal", lb.scheme == "internal")
            .attr(
                "subnets",
                Value::strs(lb.availability_zones.iter().map(|a| a.subnet_id.clone())),
            )
            .attr("security_groups", Value::strs(lb.security_groups.clone()))
            .attr("drop_invalid_header_fields", true)
            .attr("tags", tags_value(&tags));
        let addr = b.add(
            &env,
            Layer::Edge,
            "aws_lb",
            &lb.load_balancer_name,
            &lb.load_balancer_arn,
            body,
        );
        b.finding(
            Severity::Info,
            FindingKind::DriftProne,
            &addr,
            format!("{}: the skeleton sets drop_invalid_header_fields = true, which the first plan will change if it is off today", lb.load_balancer_name),
            "Review the first plan; this is an intentional hardening change, apply it separately from the adoption.",
        );
        for l in &lb.listeners {
            let forwards_plain_http =
                l.protocol == "HTTP" && !l.default_actions.iter().any(|a| a.kind == "redirect");
            if forwards_plain_http && lb.scheme != "internal" {
                b.finding(
                    Severity::Medium,
                    FindingKind::Unsafe,
                    &addr,
                    format!(
                        "{} serves plain HTTP on port {} instead of redirecting to HTTPS",
                        lb.load_balancer_name, l.port
                    ),
                    "Change the port-80 listener's default action to a 301 redirect to HTTPS.",
                );
            }
        }
    }

    // ---- platform -------------------------------------------------------------------------
    for i in &s.instances {
        let tags = tag_map(&i.tags);
        let env = env_of(&tags, &i.instance_id);
        let body = Body::new()
            .attr("ami", i.image_id.as_str())
            .attr("instance_type", i.instance_type.as_str())
            .attr("subnet_id", i.subnet_id.as_str())
            .attr("tags", tags_value(&tags))
            .blank()
            .block(
                "metadata_options",
                &[],
                Body::new().attr(
                    "http_tokens",
                    if i.metadata_options.http_tokens.is_empty() {
                        "optional"
                    } else {
                        i.metadata_options.http_tokens.as_str()
                    },
                ),
            )
            .blank()
            .block(
                "lifecycle",
                &[],
                Body::new().attr("ignore_changes", Value::raw("[ami, user_data]")),
            );
        let addr = b.add(
            &env,
            Layer::Platform,
            "aws_instance",
            &name_or(&tags, &i.instance_id),
            &i.instance_id,
            body,
        );
        if i.metadata_options.http_tokens != "required" {
            b.finding(
                Severity::High,
                FindingKind::Unsafe,
                &addr,
                format!("{} allows IMDSv1: an SSRF bug can read the instance role's credentials", i.instance_id),
                "Set metadata_options.http_tokens = \"required\" (and hop limit 1) after checking the SDKs on the box support IMDSv2.",
            );
        }
        if i.public_ip_address.is_some() {
            b.finding(Severity::Medium, FindingKind::Unsafe, &addr, format!("{} has a public IP address", i.instance_id), "Move it to a private subnet behind a load balancer; use SSM Session Manager for access.");
        }
    }
    for c in &s.ecs_clusters {
        let tags = tag_map(&c.tags);
        let env = env_of(&tags, &c.cluster_name);
        let mut body = Body::new()
            .attr("name", c.cluster_name.as_str())
            .attr("tags", tags_value(&tags));
        for st in &c.settings {
            body.push_blank();
            body.push_block(
                "setting",
                &[],
                Body::new()
                    .attr("name", st.name.as_str())
                    .attr("value", st.value.as_str()),
            );
        }
        b.add(
            &env,
            Layer::Platform,
            "aws_ecs_cluster",
            &c.cluster_name,
            &c.cluster_name,
            body,
        );
    }
    for svc in &s.ecs_services {
        let tags = tag_map(&svc.tags);
        let env = env_of(&tags, &svc.service_name);
        let cluster = b.reference(&svc.cluster_name, "id", &env, Layer::Platform);
        let body = Body::new()
            .attr("name", svc.service_name.as_str())
            .attr("cluster", cluster)
            .attr("task_definition", svc.task_definition.as_str())
            .attr("desired_count", svc.desired_count)
            .attr(
                "launch_type",
                Value::opt_str((!svc.launch_type.is_empty()).then(|| svc.launch_type.clone())),
            )
            .attr("tags", tags_value(&tags))
            .blank()
            .block(
                "lifecycle",
                &[],
                Body::new()
                    .comment(
                        "Autoscaling owns the count; the deploy pipeline owns the task definition.",
                    )
                    .attr(
                        "ignore_changes",
                        Value::raw("[desired_count, task_definition]"),
                    ),
            );
        let addr = b.add(
            &env,
            Layer::Platform,
            "aws_ecs_service",
            &svc.service_name,
            &format!("{}/{}", svc.cluster_name, svc.service_name),
            body,
        );
        b.finding(
            Severity::Info,
            FindingKind::DriftProne,
            &addr,
            format!("{}: desired_count and task_definition change outside Terraform (autoscaling, deployments)", svc.service_name),
            "Kept in ignore_changes; network_configuration and load_balancer blocks still need to be filled from `terraform plan -generate-config-out`.",
        );
        if svc
            .network_configuration
            .as_ref()
            .is_some_and(|n| n.awsvpc_configuration.assign_public_ip == "ENABLED")
        {
            b.finding(Severity::Medium, FindingKind::Unsafe, &addr, format!("{} tasks get public IPs", svc.service_name), "Run tasks in private subnets with assign_public_ip = false; reach AWS APIs through VPC endpoints or NAT.");
        }
    }
    for f in &s.functions {
        let env = env_of(&f.tags, &f.function_name);
        let image = f.package_type == "Image";
        let mut body = Body::new()
            .attr("function_name", f.function_name.as_str())
            .attr("role", f.role.as_str());
        if image {
            body.push_attr("package_type", "Image");
            body.push_attr("image_uri", "REPLACE-WITH-CURRENT-IMAGE-URI");
        } else {
            body.push_attr("runtime", f.runtime.as_str());
            body.push_attr("handler", f.handler.as_str());
            body.push_attr("filename", "placeholder.zip");
        }
        body.push_attr("memory_size", f.memory_size.max(128));
        body.push_attr("timeout", f.timeout.max(1));
        body.push_attr("tags", tags_value(&f.tags));
        body.push_blank();
        body.push_block(
            "lifecycle",
            &[],
            Body::new()
                .comment("Code is deployed by the application pipeline, not Terraform.")
                .attr(
                    "ignore_changes",
                    Value::raw("[filename, source_code_hash, image_uri, s3_bucket, s3_key]"),
                ),
        );
        let addr = b.add(
            &env,
            Layer::Platform,
            "aws_lambda_function",
            &f.function_name,
            &f.function_name,
            body,
        );
        if DEPRECATED_RUNTIMES.contains(&f.runtime.as_str()) {
            b.finding(
                Severity::Medium,
                FindingKind::Unsafe,
                &addr,
                format!("{} runs on deprecated runtime {}: no security patches, updates will be blocked", f.function_name, f.runtime),
                "Upgrade to a supported runtime (e.g. python3.13, nodejs22.x).",
            );
        }
    }
    for c in &s.eks_clusters {
        let env = env_of(&c.tags, &c.name);
        let vpc = &c.resources_vpc_config;
        let body = Body::new()
            .attr("name", c.name.as_str())
            .attr("role_arn", c.role_arn.as_str())
            .attr("version", c.version.as_str())
            .attr("tags", tags_value(&c.tags))
            .blank()
            .block(
                "vpc_config",
                &[],
                Body::new()
                    .attr("subnet_ids", Value::strs(vpc.subnet_ids.clone()))
                    .attr("endpoint_public_access", vpc.endpoint_public_access)
                    .attr("endpoint_private_access", vpc.endpoint_private_access)
                    .attr(
                        "public_access_cidrs",
                        Value::strs(vpc.public_access_cidrs.clone()),
                    ),
            );
        let addr = b.add(
            &env,
            Layer::Platform,
            "aws_eks_cluster",
            &c.name,
            &c.name,
            body,
        );
        if vpc.endpoint_public_access && vpc.public_access_cidrs.iter().any(|c| c == "0.0.0.0/0") {
            b.finding(
                Severity::High,
                FindingKind::Unsafe,
                &addr,
                format!(
                    "{} API endpoint is reachable from the whole internet",
                    c.name
                ),
                "Restrict public_access_cidrs to office/VPN ranges or disable the public endpoint.",
            );
        }
        if c.encryption_config.is_empty() {
            b.finding(Severity::Medium, FindingKind::Unsafe, &addr, format!("{} does not envelope-encrypt Kubernetes secrets with KMS", c.name), "Add encryption_config with a KMS key (can be enabled on an existing cluster, not disabled).");
        }
        if c.access_config
            .as_ref()
            .is_some_and(|a| a.authentication_mode == "CONFIG_MAP")
        {
            b.finding(
                Severity::Low,
                FindingKind::DriftProne,
                &addr,
                format!("{} authenticates through the aws-auth ConfigMap, which is edited by hand and invisible to Terraform", c.name),
                "Switch authentication_mode to API_AND_CONFIG_MAP, migrate to access entries, then API.",
            );
        }
    }

    // ---- security baseline (account level) -----------------------------------------------
    let account_env = "account".to_owned();
    if s.trails.is_empty() {
        b.finding(Severity::High, FindingKind::Unsafe, "account", "no CloudTrail trail: API activity is not recorded beyond 90 days of event history".into(), "Create a multi-region trail with log file validation (generated security-baseline layer).");
    }
    for t in &s.trails {
        let body = Body::new()
            .attr("name", t.name.as_str())
            .attr("s3_bucket_name", t.s3_bucket_name.as_str())
            .attr("is_multi_region_trail", t.is_multi_region_trail)
            .attr("enable_log_file_validation", t.log_file_validation_enabled)
            .attr("kms_key_id", Value::opt_str(t.kms_key_id.clone()));
        let addr = b.add(
            &account_env,
            Layer::SecurityBaseline,
            "aws_cloudtrail",
            &t.name,
            &t.name,
            body,
        );
        if !t.is_multi_region_trail || !t.log_file_validation_enabled {
            b.finding(
                Severity::Medium,
                FindingKind::Unsafe,
                &addr,
                format!(
                    "trail {} is not multi-region with log file validation",
                    t.name
                ),
                "Enable is_multi_region_trail and enable_log_file_validation.",
            );
        }
    }
    if s.guardduty_detectors.is_empty() {
        b.finding(
            Severity::Medium,
            FindingKind::Unsafe,
            "account",
            "GuardDuty is not enabled".into(),
            "Enable GuardDuty (generated security-baseline layer).",
        );
    }
    for d in &s.guardduty_detectors {
        b.add(
            &account_env,
            Layer::SecurityBaseline,
            "aws_guardduty_detector",
            "main",
            d,
            Body::new().attr("enable", true),
        );
    }

    // ---- observability ----------------------------------------------------------------------
    for g in &s.log_groups {
        let mut body = Body::new().attr("name", g.log_group_name.as_str()).attr(
            "retention_in_days",
            g.retention_in_days.map_or(Value::Null, Value::from),
        );
        if let Some(k) = &g.kms_key_id {
            body.push_attr("kms_key_id", k.as_str());
        }
        let addr = b.add(
            &account_env,
            Layer::Observability,
            "aws_cloudwatch_log_group",
            &g.log_group_name,
            &g.log_group_name,
            body,
        );
        if g.retention_in_days.is_none() {
            b.finding(Severity::Low, FindingKind::Unsafe, &addr, format!("log group {} never expires (cost grows forever)", g.log_group_name), "Set retention_in_days (30-90 for application logs, longer only where compliance requires).");
        }
    }

    if !untagged.is_empty() {
        let count = untagged.len();
        b.finding(
            Severity::Low,
            FindingKind::DriftProne,
            "unassigned",
            format!("{count} resource(s) have no Environment tag and were grouped under `unassigned`: {}", untagged.join(", ")),
            "Tag them (Environment, Owner) before adoption so they land in the right live/<env>/<layer> state.",
        );
    }
    b.plan.findings.push(Finding {
        severity: Severity::Info,
        kind: FindingKind::DriftProne,
        resource: "all".into(),
        message: "provider default_tags (Project, Environment, ManagedBy...) will add tags to every adopted resource on the first apply".into(),
        remediation: "Expected: review that first plan, it should contain only tag additions and the intentional hardening changes listed here.".into(),
    });
    b.plan.findings.sort_by(|a, b| {
        a.severity
            .cmp(&b.severity)
            .then(a.resource.cmp(&b.resource))
    });
    b.plan
}

#[allow(clippy::too_many_arguments)]
fn db_findings(
    b: &mut Builder,
    addr: &str,
    id: &str,
    public: bool,
    encrypted: bool,
    retention: u32,
    protected: bool,
    managed_secret: bool,
) {
    if public {
        b.finding(Severity::Critical, FindingKind::Unsafe, addr, format!("{id} is publicly accessible"), "Set publicly_accessible = false and move it to isolated subnets; reach it only from application security groups.");
    }
    if !encrypted {
        b.finding(
            Severity::High,
            FindingKind::Unsafe,
            addr,
            format!("{id} storage is not encrypted"),
            "Encryption cannot be enabled in place: snapshot, copy the snapshot with a KMS key, restore, and cut over (plan a maintenance window).",
        );
    }
    if retention < 7 {
        b.finding(
            Severity::High,
            FindingKind::Unsafe,
            addr,
            format!("{id} keeps automated backups for {retention} day(s)"),
            "Set backup_retention_period to at least 7 (35 for PITR-heavy recovery objectives).",
        );
    }
    if !protected {
        b.finding(
            Severity::Medium,
            FindingKind::Unsafe,
            addr,
            format!("{id} has deletion protection off"),
            "Set deletion_protection = true.",
        );
    }
    if !managed_secret {
        b.finding(
            Severity::Medium,
            FindingKind::DriftProne,
            addr,
            format!("{id} master password is not managed by Secrets Manager; it cannot be read back, so Terraform would try to reset it"),
            "The skeleton ignores the password; afterwards switch to manage_master_user_password = true (rotates it into Secrets Manager).",
        );
    }
}

fn name_or(tags: &BTreeMap<String, String>, fallback: &str) -> String {
    tags.get("Name")
        .cloned()
        .unwrap_or_else(|| fallback.to_owned())
}

fn tags_value(tags: &BTreeMap<String, String>) -> Value {
    Value::Object(
        tags.iter()
            .map(|(k, v)| (k.clone(), Value::str(v)))
            .collect(),
    )
}

/// A valid Terraform resource name.
pub fn sanitize(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    while out.contains("__") {
        out = out.replace("__", "_");
    }
    let out = out.trim_matches('_').to_owned();
    if out.is_empty() {
        "resource".into()
    } else if out.starts_with(|c: char| c.is_ascii_digit()) {
        format!("r_{out}")
    } else {
        out
    }
}

/// Renders the import plan as root modules under `import/<env>/<layer>/`.
pub fn render(plan: &ImportPlan, source: &str) -> Output {
    let mut out = Output::default();
    let mut scopes: BTreeMap<(String, Layer), Vec<&Imported>> = BTreeMap::new();
    for r in &plan.resources {
        scopes.entry((r.env.clone(), r.layer)).or_default().push(r);
    }
    for ((env, layer), resources) in &scopes {
        let dir = format!("import/{env}/{layer}");
        let mut imports = Body::new()
            .comment(&format!(
                "Adopt existing resources discovered from {source}."
            ))
            .comment("`terraform plan` previews the import; nothing is created or destroyed.")
            .blank();
        let mut main = Body::new()
            .comment("Skeletons: the attributes that matter, values as discovered. Fill the rest with")
            .comment("`terraform plan -generate-config-out=generated.tf`, then iterate to a zero-diff plan.")
            .blank();
        for (i, r) in resources.iter().enumerate() {
            if i > 0 {
                imports.push_blank();
                main.push_blank();
            }
            imports.push_block(
                "import",
                &[],
                Body::new()
                    .attr("to", Value::raw(r.address()))
                    .attr("id", r.id.as_str()),
            );
            main.push_block("resource", &[r.tf_type, &r.name], r.body.clone());
        }
        out.files.push(GeneratedFile {
            path: format!("{dir}/imports.tf").into(),
            content: imports.to_file(),
        });
        out.files.push(GeneratedFile {
            path: format!("{dir}/main.tf").into(),
            content: main.to_file(),
        });
        out.files.push(GeneratedFile {
            path: format!("{dir}/versions.tf").into(),
            content: import_versions(plan),
        });
    }
    out.files.push(GeneratedFile {
        path: "import/findings.md".into(),
        content: findings_markdown(plan),
    });
    out.files.push(GeneratedFile {
        path: "import/README.md".into(),
        content: readme(plan, &scopes.keys().cloned().collect::<Vec<_>>()),
    });
    out
}

fn import_versions(plan: &ImportPlan) -> String {
    Body::new()
        .block(
            "terraform",
            &[],
            Body::new()
                .attr("required_version", ">= 1.10, < 2.0")
                .blank()
                .block(
                    "required_providers",
                    &[],
                    Body::new().attr(
                        "aws",
                        Value::object([
                            ("source", Value::str("hashicorp/aws")),
                            ("version", Value::str("~> 6.0")),
                        ]),
                    ),
                ),
        )
        .blank()
        .block(
            "provider",
            &["aws"],
            Body::new().attr("region", plan.region.as_str()).attr(
                "allowed_account_ids",
                Value::strs([plan.account_id.clone()]),
            ),
        )
        .to_file()
}

pub fn findings_markdown(plan: &ImportPlan) -> String {
    let mut s = String::from(
        "# Import findings\n\n`unsafe`: fix after adoption, as its own reviewed change. `drift-prone`: handled (or to be handled) at import time so Terraform and reality stop fighting.\n\n",
    );
    let mut t = Table::new(["Severity", "Kind", "Resource", "Finding", "Remediation"]);
    for f in &plan.findings {
        t.row([
            f.severity.to_string(),
            f.kind.to_string(),
            format!("`{}`", f.resource),
            f.message.clone(),
            f.remediation.clone(),
        ]);
    }
    s.push_str(&t.markdown());
    s
}

fn readme(plan: &ImportPlan, scopes: &[(String, Layer)]) -> String {
    let mut s = format!(
        "# Brownfield import: account {} / {}\n\n{} resources grouped into the same `<env>/<layer>` layout as `live/`, so each import lands in the state that will own it.\n\n| Environment | Layer | Resources |\n|---|---|---|\n",
        plan.account_id,
        plan.region,
        plan.resources.len()
    );
    for (env, layer) in scopes {
        let n = plan
            .resources
            .iter()
            .filter(|r| &r.env == env && r.layer == *layer)
            .count();
        let _ = writeln!(s, "| `{env}` | `{layer}` | {n} |");
    }
    s.push_str(
        "\n## Process\n\n1. Read `findings.md`. Tag `unassigned` resources first.\n2. Per directory: `terraform init`, then `terraform plan -generate-config-out=generated.tf` to fill attributes the skeletons leave out; merge them into `main.tf`.\n3. Iterate until `terraform plan` shows only the imports (and default tag additions). That zero-diff plan is the proof Terraform now describes reality; `terraform apply` records the imports in state.\n4. Only then fix `unsafe` findings, one reviewed change at a time. Never mix adoption and modification in one apply.\n5. Restrict console write access (SCPs / permission sets) and add nightly drift detection (`plan -detailed-exitcode`).\n",
    );
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_produces_valid_names() {
        assert_eq!(sanitize("orders-prod"), "orders_prod");
        assert_eq!(sanitize("/ecs/api"), "ecs_api");
        assert_eq!(sanitize("123abc"), "r_123abc");
        assert_eq!(sanitize("--"), "resource");
    }

    #[test]
    fn public_unencrypted_database_is_critical_and_password_is_ignored() {
        let s = Snapshot {
            db_instances: vec![DbInstance {
                db_instance_identifier: "orders".into(),
                engine: "postgres".into(),
                db_instance_class: "db.t3.medium".into(),
                publicly_accessible: true,
                tag_list: vec![Tag {
                    key: "Environment".into(),
                    value: "prod".into(),
                }],
                ..DbInstance::default()
            }],
            ..Snapshot::default()
        };
        let p = plan(&s);
        assert_eq!(p.resources[0].address(), "aws_db_instance.orders");
        assert_eq!(p.resources[0].env, "prod");
        assert_eq!(p.findings[0].severity, Severity::Critical);
        assert!(
            p.findings
                .iter()
                .any(|f| f.kind == FindingKind::DriftProne && f.message.contains("password"))
        );
    }
}
