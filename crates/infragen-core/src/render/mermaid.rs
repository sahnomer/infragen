//! Mermaid architecture diagram for one environment.

use std::fmt::Write as _;

use crate::engine::EnvPlan;
use crate::engine::architecture::{BackupStrategy, ComputePlatform, DbTier, Ingress, NatStrategy};
use crate::spec::WorkloadKind;

fn id(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

fn db_label(tier: DbTier) -> &'static str {
    match tier {
        DbTier::RdsSingleAz => "RDS single-AZ",
        DbTier::RdsMultiAz => "RDS Multi-AZ",
        DbTier::AuroraSingleInstance => "Aurora (1 instance)",
        DbTier::AuroraMultiAz => "Aurora Multi-AZ",
        DbTier::AuroraServerlessV2 => "Aurora Serverless v2",
    }
}

/// A `flowchart LR` diagram of the environment's architecture.
pub fn render(env: &EnvPlan) -> String {
    let a = &env.architecture;
    let r = &env.requirements;
    let mut s = String::from("flowchart LR\n");
    let users = if a.edge.internet_facing {
        "Internet users"
    } else {
        "Internal clients"
    };
    let _ = writeln!(s, "    users((\"{users}\"))");

    // Edge
    let _ = writeln!(s, "    subgraph edge[\"Edge\"]");
    if a.edge.cloudfront {
        let _ = writeln!(s, "        cf[\"CloudFront + OAC\"]");
    }
    if a.edge.waf {
        let _ = writeln!(s, "        waf[\"AWS WAF<br/>managed rules + rate limit\"]");
    }
    let front = match a.edge.ingress {
        Some(Ingress::Alb) => {
            let _ = writeln!(
                s,
                "        alb[\"ALB {}<br/>TLS 1.3, HTTPS only\"]",
                if a.edge.internet_facing {
                    "internet-facing"
                } else {
                    "internal"
                }
            );
            Some("alb")
        }
        Some(Ingress::ApiGatewayHttp) => {
            let _ = writeln!(s, "        apigw[\"API Gateway HTTP API\"]");
            Some("apigw")
        }
        Some(Ingress::ApiGatewayRest) => {
            let _ = writeln!(s, "        apigw[\"API Gateway REST API\"]");
            Some("apigw")
        }
        _ => None,
    };
    let _ = writeln!(s, "    end");
    for site in &a.edge.static_sites {
        let _ = writeln!(s, "    site_{}[(\"S3: {site}\")]", id(site));
    }

    // VPC
    let nat_label = match a.nat() {
        NatStrategy::None => None,
        NatStrategy::Single => Some("NAT gateway x1".to_owned()),
        NatStrategy::PerAz => Some(format!("NAT gateway x{}", a.az_count)),
    };
    let _ = writeln!(
        s,
        "    subgraph vpc[\"VPC {} / {} AZ(s)\"]",
        r.cidr, a.az_count
    );
    if let Some(n) = &nat_label {
        let _ = writeln!(
            s,
            "        subgraph public[\"Public subnets\"]\n            nat[\"{n}\"]\n        end"
        );
    }
    let platform_label = match a.compute() {
        ComputePlatform::Lambda => "Lambda (in VPC)".to_owned(),
        ComputePlatform::EcsFargate => "ECS on Fargate (Graviton)".to_owned(),
        ComputePlatform::Eks => "EKS (managed node group, Graviton)".to_owned(),
    };
    let _ = writeln!(
        s,
        "        subgraph private[\"Private subnets: {platform_label}\"]"
    );
    for svc in &a.services {
        let scale = if a.compute() == ComputePlatform::Lambda {
            format!("max concurrency {}", svc.max)
        } else {
            format!("{}..{} tasks", svc.min, svc.max)
        };
        let _ = writeln!(
            s,
            "            svc_{}[\"{}<br/>{} / {}\"]",
            id(&svc.name),
            svc.name,
            svc.kind,
            scale
        );
    }
    if a.rds_proxy {
        let _ = writeln!(s, "            proxy[\"RDS Proxy\"]");
    }
    let _ = writeln!(s, "        end");
    let _ = writeln!(
        s,
        "        subgraph isolated[\"Isolated data subnets (no internet route)\"]"
    );
    for db in &a.databases {
        let _ = writeln!(
            s,
            "            db_{}[(\"{}<br/>{} {}\")]",
            id(&db.name),
            db.name,
            db_label(db.tier),
            db.engine
        );
    }
    if let Some(c) = &a.cache {
        let _ = writeln!(
            s,
            "            cache[(\"ElastiCache Valkey{}\")]",
            if c.serverless { " Serverless" } else { "" }
        );
    }
    let _ = writeln!(s, "        end");
    let mut endpoints = a.endpoints.gateway.clone();
    endpoints.extend(a.endpoints.interface.iter().cloned());
    let _ = writeln!(
        s,
        "        vpce[\"VPC endpoints<br/>{}\"]",
        endpoints.join(", ")
    );
    let _ = writeln!(s, "    end");

    for q in &a.queues {
        let _ = writeln!(s, "    q_{}[[\"SQS {} + DLQ\"]]", id(&q.name), q.name);
    }
    for sch in &a.schedules {
        let _ = writeln!(
            s,
            "    sch_{}[\"EventBridge Scheduler<br/>{}\"]",
            id(&sch.name),
            sch.expression
        );
    }
    for t in &a.tables {
        let _ = writeln!(s, "    tbl_{}[(\"DynamoDB {}\")]", id(&t.name), t.name);
    }
    for b in &a.buckets {
        let _ = writeln!(s, "    bkt_{}[(\"S3 {}\")]", id(&b.name), b.name);
    }
    if nat_label.is_some() {
        let _ = writeln!(s, "    ext((\"Third-party APIs\"))");
    }

    // Flows
    let mut chain = vec!["users".to_owned()];
    if a.edge.waf && a.edge.cloudfront && front.is_none() {
        chain.push("cf".into());
    }
    if a.edge.waf {
        chain.push("waf".into());
    }
    if let Some(f) = front {
        chain.push(f.into());
    }
    let _ = writeln!(s, "    {}", chain.join(" --> "));
    if a.edge.cloudfront {
        let _ = writeln!(s, "    users --> cf");
        for site in &a.edge.static_sites {
            let _ = writeln!(s, "    cf --> site_{}", id(site));
        }
    }
    let last = chain.last().cloned().unwrap_or_default();
    for svc in a.services.iter().filter(|s| {
        matches!(
            s.kind,
            WorkloadKind::ContainerService | WorkloadKind::ServerlessApi
        )
    }) {
        if front.is_some() && svc.public {
            let _ = writeln!(s, "    {last} --> svc_{}", id(&svc.name));
        }
        for q in &a.queues {
            let _ = writeln!(
                s,
                "    svc_{} -- enqueue --> q_{}",
                id(&svc.name),
                id(&q.name)
            );
        }
    }
    for q in &a.queues {
        let _ = writeln!(s, "    q_{} --> svc_{}", id(&q.name), id(&q.consumer));
    }
    for sch in &a.schedules {
        let _ = writeln!(s, "    sch_{} --> svc_{}", id(&sch.name), id(&sch.target));
    }
    for svc in &a.services {
        for db in &a.databases {
            if a.rds_proxy {
                let _ = writeln!(s, "    svc_{} --> proxy", id(&svc.name));
            } else {
                let _ = writeln!(s, "    svc_{} --> db_{}", id(&svc.name), id(&db.name));
            }
        }
    }
    if a.rds_proxy {
        for db in &a.databases {
            let _ = writeln!(s, "    proxy --> db_{}", id(&db.name));
        }
    }
    if a.cache.is_some() {
        let _ = writeln!(s, "    private --> cache");
    }
    let _ = writeln!(s, "    private -. AWS APIs .-> vpce");
    if nat_label.is_some() {
        let _ = writeln!(s, "    private --> nat --> ext");
    }

    // Account baseline and backups
    let mut controls = vec!["CloudTrail", "Access Analyzer"];
    if a.security.guardduty {
        controls.push("GuardDuty");
    }
    if a.security.config {
        controls.push("AWS Config");
    }
    if a.security.security_hub {
        controls.push("Security Hub");
    }
    let _ = writeln!(s, "    subgraph account[\"Account baseline\"]");
    let _ = writeln!(s, "        controls[\"{}\"]", controls.join(", "));
    let _ = writeln!(
        s,
        "        kms[\"KMS: {}\"]",
        if a.cmk_purposes.is_empty() {
            "AWS managed keys".to_owned()
        } else {
            format!("CMKs {}", a.cmk_purposes.join(", "))
        }
    );
    let _ = writeln!(
        s,
        "        obs[\"{}<br/>SLO alarms -> SNS\"]",
        a.observability.tier
    );
    let _ = writeln!(s, "    end");
    match a.backup.strategy {
        BackupStrategy::NativePitr => {
            let _ = writeln!(
                s,
                "    pitr[(\"Automated backups + PITR<br/>{} days\")]",
                a.backup.retention_days
            );
            for db in &a.databases {
                let _ = writeln!(s, "    db_{} -.-> pitr", id(&db.name));
            }
        }
        strategy => {
            let _ = writeln!(
                s,
                "    vault[(\"AWS Backup vault<br/>{} days\")]",
                a.backup.retention_days
            );
            for db in &a.databases {
                let _ = writeln!(s, "    db_{} -.-> vault", id(&db.name));
            }
            if let Some(dr) = &a.backup.dr_region {
                let _ = writeln!(s, "    drvault[(\"DR vault {dr}\")]");
                let _ = writeln!(s, "    vault -. copy .-> drvault");
                if strategy == BackupStrategy::WarmStandby {
                    let _ = writeln!(s, "    replica[(\"Standby replica {dr}\")]");
                    for db in &a.databases {
                        let _ = writeln!(s, "    db_{} -. replication .-> replica", id(&db.name));
                    }
                }
            }
        }
    }
    s
}

/// The diagram wrapped in a Markdown document.
pub fn markdown(env: &EnvPlan, project: &str) -> String {
    format!(
        "# Architecture: {project} ({})\n\nGenerated by infragen from the decisions in `adr/`.\n\n```mermaid\n{}```\n",
        env.env,
        render(env)
    )
}
