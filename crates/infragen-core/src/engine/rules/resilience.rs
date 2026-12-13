//! Backup and disaster recovery.

use crate::engine::Context;
use crate::engine::architecture::{Architecture, BackupStrategy, DbTier};
use crate::engine::decision::{Decision, Input};
use crate::engine::registry::Rule;
use crate::layer::Layer;
use crate::pricing::{CostLine, keys, total};
use crate::spec::{Availability, Compliance};

#[derive(Debug)]
pub struct BackupDr;

impl Rule for BackupDr {
    fn id(&self) -> &'static str {
        "backup-dr"
    }
    fn title(&self) -> &'static str {
        "Backup and disaster recovery"
    }
    fn question(&self) -> &'static str {
        "How is data backed up, and how does the system recover from losing an AZ, an account or a region?"
    }
    fn options(&self) -> &'static [&'static str] {
        &[
            "none",
            "native-pitr",
            "aws-backup",
            "aws-backup-cross-region",
            "warm-standby",
        ]
    }
    fn reads(&self) -> &'static [Input] {
        &[
            Input::Availability,
            Input::Rto,
            Input::Rpo,
            Input::RegionalDr,
            Input::DataResidency,
            Input::Compliance,
            Input::StoreSize,
            Input::Environments,
        ]
    }
    fn depends_on(&self) -> &'static [&'static str] {
        &["database", "encryption"]
    }

    fn decide(&self, ctx: &Context<'_>, arch: &mut Architecture) -> Decision {
        let req = ctx.req;
        let p = ctx.prices;
        let target = req.availability;
        let d = Decision::new(self.id(), self.title());
        if arch.databases.is_empty() && arch.tables.is_empty() && arch.buckets.is_empty() {
            return d
                .choose("none", "Nothing stateful to back up")
                .driver(Input::StoreSize, "no data stores", "no state")
                .minor();
        }
        let (retention, monthly) = match req.compliance {
            c if c.is_regulated() => (35, 365),
            Compliance::Soc2 => (35, 90),
            _ if req.primary => (7, 0),
            _ => (1, 0),
        };
        let dr_region = req.dr_region();
        let wants_cross_region = req.regional_dr.is_some() || target >= Availability::P9995;
        let strategy = match req.regional_dr {
            Some(r) if (r.rto_minutes <= 60 || r.rpo_minutes <= 15) && dr_region.is_some() => {
                BackupStrategy::WarmStandby
            }
            _ if wants_cross_region && dr_region.is_some() => BackupStrategy::AwsBackupCrossRegion,
            _ if wants_cross_region || req.compliance.any() || target >= Availability::P999 => {
                BackupStrategy::AwsBackup
            }
            _ => BackupStrategy::NativePitr,
        };
        let size: f64 = req
            .data_stores
            .iter()
            .filter(|s| s.engine.is_relational() || s.engine == crate::spec::StoreEngine::Dynamodb)
            .map(|s| s.size_gb)
            .sum::<f64>()
            .max(1.0);
        // Daily incrementals (~3% change), retained for `retention` days, plus monthlies.
        let backup_gb =
            size * (1.0 + f64::from(retention) * 0.03) + size * f64::from(monthly) / 30.0 * 0.3;
        let native = vec![p.usage(
            Layer::Data,
            "backup",
            "Automated backups beyond the free allowance (GB)",
            (backup_gb - size).max(0.0),
            keys::RDS_BACKUP_GB_MONTH,
        )];
        let central = vec![p.usage(
            Layer::Data,
            "backup",
            "AWS Backup snapshots (GB)",
            backup_gb,
            keys::BACKUP_RDS_GB_MONTH,
        )];
        let copy = vec![
            p.usage(
                Layer::Data,
                "backup",
                "Cross-region backup copies (GB)",
                backup_gb,
                keys::BACKUP_RDS_GB_MONTH,
            ),
            p.usage(
                Layer::Data,
                "backup",
                "Inter-region copy transfer (GB)",
                size * 0.03 * 30.0,
                keys::INTER_REGION_GB,
            ),
        ];
        let standby: Vec<CostLine> = {
            let db = arch.databases.first();
            let mut v = Vec::new();
            if let Some(db) = db {
                match (db.tier, db.instance_class.as_deref()) {
                    (DbTier::AuroraServerlessV2, _) => v.push(p.hourly(
                        Layer::Data,
                        "dr",
                        "Secondary cluster (serverless v2, 1 instance at min ACU)",
                        db.acu_min.max(0.5),
                        keys::AURORA_ACU_HOUR,
                    )),
                    (t, Some(class)) if t.is_aurora() => v.push(p.hourly(
                        Layer::Data,
                        "dr",
                        &format!("Secondary region reader ({class})"),
                        1.0,
                        &keys::aurora_class(class),
                    )),
                    (_, Some(class)) => v.push(p.hourly(
                        Layer::Data,
                        "dr",
                        &format!("Cross-region read replica ({class})"),
                        1.0,
                        &keys::rds_class(class),
                    )),
                    _ => {}
                }
                v.push(p.usage(
                    Layer::Data,
                    "dr",
                    "Replicated storage in DR region (GB)",
                    size,
                    keys::AURORA_STORAGE_GB_MONTH,
                ));
                v.push(p.usage(
                    Layer::Data,
                    "dr",
                    "Replication transfer (GB)",
                    size * 0.05 * 30.0,
                    keys::INTER_REGION_GB,
                ));
            }
            v
        };
        let cost_native = total(&native);
        let cost_central = total(&central);
        let cost_copy = cost_central + total(&copy);
        let cost_standby = cost_copy + total(&standby);

        arch.backup.strategy = strategy;
        arch.backup.retention_days = retention;
        arch.backup.monthly_retention_days = monthly;
        arch.backup.vault_lock = req.compliance.is_regulated();
        arch.backup.dr_region = match strategy {
            BackupStrategy::AwsBackupCrossRegion | BackupStrategy::WarmStandby => dr_region.clone(),
            _ => None,
        };

        let pitr = format!(
            "Point-in-time recovery stays on for every database ({retention}-day window{}).",
            if monthly > 0 {
                format!(", plus monthly snapshots kept {monthly} days")
            } else {
                String::new()
            }
        );
        let mut d = match strategy {
            BackupStrategy::NativePitr => d
                .choose("native-pitr", format!("RDS automated backups with point-in-time recovery ({retention} days)"))
                .driver(Input::Availability, target, "a single-region, single-account setup tolerates restore-from-snapshot recovery")
                .driver(Input::Rpo, format!("{} min", req.rpo_minutes), "point-in-time recovery restores to within ~5 minutes")
                .driver(Input::Compliance, "none", "no backup-policy evidence or vault lock required")
                .because(format!("Native automated backups give point-in-time recovery with zero extra components. {pitr}"))
                .costs(native)
                .reject("aws-backup", Some(cost_central), "central backup plans, vault lock and audit reports matter for compliance or multi-resource restores, neither required here")
                .risk("Backups live in the same account and region as the database: an account compromise or regional event can affect both."),
            BackupStrategy::AwsBackup => {
                let mut d = d
                    .choose("aws-backup", format!("AWS Backup plan: daily snapshots kept {retention} days{}", if monthly > 0 { format!(", monthly kept {monthly} days") } else { String::new() }))
                    .because(format!(
                        "AWS Backup applies one tag-based policy to every data store, stores recovery points in a dedicated encrypted vault{} and produces backup audit reports. {pitr}",
                        if arch.backup.vault_lock { " protected by Vault Lock (immutable, WORM)" } else { "" }
                    ))
                    .costs(central)
                    .reject("native-pitr", Some(cost_native), "no central policy or vault isolation, retention capped at 35 days, no audit evidence");
                if req.compliance.any() {
                    d = d.driver(Input::Compliance, req.compliance, "auditors expect a defined backup policy with evidence that it runs");
                }
                if target >= Availability::P999 {
                    d = d.driver(Input::Availability, target, "restores must be routine and tested, not ad hoc");
                }
                if wants_cross_region && dr_region.is_none() {
                    d = d
                        .driver(Input::DataResidency, format!("{:?}", req.data_residency), "data may not leave the primary region, so no cross-region copy")
                        .risk("Data residency forbids a second region: protect backups with Vault Lock and a separate backup account instead of geography.");
                } else {
                    d = d.reject("aws-backup-cross-region", Some(cost_copy), format!("a second-region copy is not required at {target} without a regional DR objective"));
                }
                d
            }
            BackupStrategy::AwsBackupCrossRegion => {
                let dr = dr_region.clone().unwrap_or_default();
                let mut d = d
                    .choose("aws-backup-cross-region", format!("AWS Backup with copies to {dr}"))
                    .because(format!(
                        "Daily recovery points are copied to a vault in {dr}. In-region failures (instance, AZ) are handled by the database's own replication with RPO {} min / RTO {} min; the cross-region copy protects the data itself against a regional event or a compromised primary vault. {pitr}",
                        req.rpo_minutes, req.rto_minutes
                    ))
                    .costs(central)
                    .costs(copy)
                    .reject("aws-backup", Some(cost_central), "copies would stay in the primary region: a regional event or a compromised account could take the data and its backups together")
                    .risk("For a full regional outage this is backup-and-restore: region-level RPO is the copy interval (daily) and RTO is hours. It protects data, not uptime.");
                if let Some(r) = req.regional_dr {
                    d = d.driver(Input::RegionalDr, format!("RTO {} min / RPO {} min", r.rto_minutes, r.rpo_minutes), "a regional outage may be handled by restoring in the DR region");
                } else {
                    d = d.driver(Input::Availability, target, "at this target a regional event or account compromise must not take the backups with it");
                }
                if req.residency_restricted() {
                    d = d.driver(Input::DataResidency, &dr, "the second allowed region hosts the copies");
                }
                d.reject("warm-standby", Some(cost_standby), "a standing replica in a second region (RPO ~1 s, RTO minutes) roughly doubles database spend; only a regional DR objective under an hour justifies it")
            }
            BackupStrategy::WarmStandby => {
                let dr = dr_region.clone().unwrap_or_default();
                let r = req.regional_dr.expect("warm standby implies regional_dr");
                d.choose("warm-standby", format!("Warm standby in {dr}: cross-region replica plus backup copies"))
                    .driver(Input::RegionalDr, format!("RTO {} min / RPO {} min", r.rto_minutes, r.rpo_minutes), "restoring from backups takes hours; a standing replica meets the regional objectives")
                    .because(format!(
                        "A replica in {dr} (Aurora Global Database or a cross-region read replica) trails the primary by about a second; promotion takes minutes. Backups are still copied cross-region for corruption and ransomware cases. {pitr}"
                    ))
                    .costs(central)
                    .costs(copy)
                    .costs(standby)
                    .reject("aws-backup-cross-region", Some(cost_copy), format!("restore-based recovery takes hours, beyond the {}-minute regional RTO", r.rto_minutes))
            }
        };
        if target >= Availability::P9999 {
            d = d.risk("99.99% from a single region assumes no regional incident in the measurement window; AWS reference designs for 99.99% and above use multi-region active-active.");
        }
        if !req.primary {
            d = d
                .driver(
                    Input::Environments,
                    &req.env,
                    "non-production keeps short retention",
                )
                .note("Non-production data is reproducible; retention is kept short.");
        }
        d
    }
}
