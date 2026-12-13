//! Data rules: relational database tier and caching.

use super::{list, per_month};
use crate::engine::Context;
use crate::engine::architecture::{
    Architecture, BucketPlan, CachePlan, ComputePlatform, DatabasePlan, DbTier, TablePlan,
};
use crate::engine::decision::{Decision, Input};
use crate::engine::registry::Rule;
use crate::engine::sizing::{
    SECONDS_PER_MONTH, average_rps, pick_class, single_az_restore_minutes,
};
use crate::layer::Layer;
use crate::pricing::{CostLine, Pricer, keys, total};
use crate::spec::{Availability, DataStore, EnvRequirements, StoreEngine, TrafficShape};

/// RDS vs Aurora vs Aurora Serverless v2 (vs DynamoDB).
#[derive(Debug)]
pub struct Database;

/// Load figures the tier choice and its costs depend on.
#[derive(Debug, Clone, Copy)]
struct Load {
    /// Baseline queries per second.
    qps: f64,
    /// Time-weighted average queries per second.
    avg_qps: f64,
    peak_rps: f64,
    avg_rps: f64,
    read_ratio: f64,
}

fn load(req: &EnvRequirements, ctx: &Context<'_>, store: &DataStore) -> Load {
    let q = ctx.policy.db_queries_per_request;
    let avg_rps: f64 = req
        .http_workloads()
        .map(|w| average_rps(w, ctx.policy))
        .sum();
    Load {
        qps: req.total_http_rps() * q,
        avg_qps: avg_rps * q,
        peak_rps: req.total_http_peak_rps(),
        avg_rps,
        read_ratio: store.read_ratio(),
    }
}

fn engine_version(engine: StoreEngine, tier: DbTier) -> String {
    match (engine, tier.is_aurora()) {
        (StoreEngine::Mysql, true) => "8.0.mysql_aurora.3.08.0",
        (StoreEngine::Mysql, false) => "8.0",
        (_, true) => "16.6",
        (_, false) => "16",
    }
    .to_owned()
}

/// Instance class for provisioned tiers.
fn class_for(tier: DbTier, load: Load, req: &EnvRequirements) -> Option<&'static str> {
    if !req.primary {
        return match tier {
            DbTier::AuroraServerlessV2 => None,
            t if t.is_aurora() => Some(keys::AURORA_CLASSES[0]),
            _ => Some(keys::RDS_CLASSES[0]),
        };
    }
    match tier {
        DbTier::AuroraServerlessV2 => None,
        t if t.is_aurora() => {
            let idx = match load.qps {
                q if q <= 1500.0 => 1,
                q if q <= 4000.0 => 2,
                _ => 3,
            };
            Some(pick_class(keys::AURORA_CLASSES, idx))
        }
        _ => {
            // Burstable classes are fine at 99.5%; above that, production gets a
            // fixed-performance class (no CPU credit cliffs during an incident).
            let burstable_ok = req.availability <= Availability::P995;
            let idx = match load.qps {
                q if q <= 60.0 && burstable_ok => 0,
                q if q <= 150.0 && burstable_ok => 1,
                q if q <= 600.0 && burstable_ok => 2,
                q if q <= 2400.0 => 3,
                q if q <= 6000.0 => 4,
                _ => 5,
            };
            Some(pick_class(keys::RDS_CLASSES, idx))
        }
    }
}

/// ACU bounds and time-weighted average for Aurora Serverless v2.
fn acu(load: Load, ctx: &Context<'_>) -> (f64, f64, f64) {
    let per = ctx.policy.rps_per_acu;
    let min = if ctx.req.primary { 0.5 } else { 0.0 };
    let max = ((load.peak_rps / per).ceil() * 1.5).clamp(2.0, 128.0);
    let avg = (load.avg_rps / per).max(min);
    (min, max, avg)
}

fn db_lines(
    p: &Pricer<'_>,
    tier: DbTier,
    instances: u32,
    class: Option<&str>,
    store: &DataStore,
    load: Load,
    acu_avg: f64,
) -> Vec<CostLine> {
    let comp = format!("database:{}", store.name);
    let storage = (store.size_gb * 1.25).max(20.0).ceil();
    let io_m = load.avg_qps * SECONDS_PER_MONTH * (1.0 - load.read_ratio * 0.8) / 1e6;
    let mut lines = match tier {
        DbTier::RdsSingleAz | DbTier::RdsMultiAz => {
            let copies = if tier == DbTier::RdsMultiAz { 2.0 } else { 1.0 };
            let class = class.unwrap_or("db.t4g.micro");
            vec![
                p.hourly(
                    Layer::Data,
                    &comp,
                    &format!("RDS {class} x{copies}"),
                    copies,
                    &keys::rds_class(class),
                ),
                p.usage(
                    Layer::Data,
                    &comp,
                    &format!("gp3 storage ({storage} GB x{copies})"),
                    storage * copies,
                    keys::RDS_GP3_GB_MONTH,
                ),
            ]
        }
        DbTier::AuroraSingleInstance | DbTier::AuroraMultiAz => {
            let class = class.unwrap_or("db.r7g.large");
            vec![
                p.hourly(
                    Layer::Data,
                    &comp,
                    &format!("Aurora {class} x{instances}"),
                    f64::from(instances),
                    &keys::aurora_class(class),
                ),
                p.usage(
                    Layer::Data,
                    &comp,
                    "Aurora storage (GB)",
                    store.size_gb.max(10.0),
                    keys::AURORA_STORAGE_GB_MONTH,
                ),
                p.usage(
                    Layer::Data,
                    &comp,
                    "Aurora I/O (M requests)",
                    io_m,
                    keys::AURORA_IO_PER_MILLION,
                ),
            ]
        }
        DbTier::AuroraServerlessV2 => vec![
            p.hourly(
                Layer::Data,
                &comp,
                &format!("Aurora Serverless v2 ({instances} instance(s), avg {acu_avg:.1} ACU)"),
                f64::from(instances) * acu_avg,
                keys::AURORA_ACU_HOUR,
            ),
            p.usage(
                Layer::Data,
                &comp,
                "Aurora storage (GB)",
                store.size_gb.max(10.0),
                keys::AURORA_STORAGE_GB_MONTH,
            ),
            p.usage(
                Layer::Data,
                &comp,
                "Aurora I/O (M requests)",
                io_m,
                keys::AURORA_IO_PER_MILLION,
            ),
        ],
    };
    lines.push(p.usage(
        Layer::Data,
        &comp,
        "Managed master secret",
        1.0,
        keys::SECRET_MONTH,
    ));
    lines
}

fn dynamodb_lines(p: &Pricer<'_>, store: &DataStore, load: Load) -> Vec<CostLine> {
    let comp = format!("table:{}", store.name);
    let ops_m = load.avg_qps * SECONDS_PER_MONTH / 1e6;
    vec![
        p.usage(
            Layer::Data,
            &comp,
            "On-demand writes (M WRU)",
            ops_m * (1.0 - load.read_ratio),
            keys::DYNAMODB_WRU,
        ),
        p.usage(
            Layer::Data,
            &comp,
            "On-demand reads (M RRU)",
            ops_m * load.read_ratio,
            keys::DYNAMODB_RRU,
        ),
        p.usage(
            Layer::Data,
            &comp,
            "Table storage (GB)",
            store.size_gb,
            keys::DYNAMODB_GB_MONTH,
        ),
        p.usage(
            Layer::Data,
            &comp,
            "Point-in-time recovery (GB)",
            store.size_gb,
            keys::DYNAMODB_PITR_GB_MONTH,
        ),
    ]
}

impl Rule for Database {
    fn id(&self) -> &'static str {
        "database"
    }
    fn title(&self) -> &'static str {
        "Database engine and tier"
    }
    fn question(&self) -> &'static str {
        "Which managed database deployment should hold the relational data?"
    }
    fn options(&self) -> &'static [&'static str] {
        &[
            "none",
            "rds-single-az",
            "rds-multi-az",
            "aurora-single-instance",
            "aurora-multi-az",
            "aurora-serverless-v2",
            "dynamodb",
        ]
    }
    fn reads(&self) -> &'static [Input] {
        &[
            Input::StoreEngine,
            Input::StoreSize,
            Input::ReadRatio,
            Input::TrafficRps,
            Input::PeakRps,
            Input::TrafficShape,
            Input::Availability,
            Input::Rto,
            Input::Rpo,
            Input::Budget,
            Input::Environments,
        ]
    }
    fn depends_on(&self) -> &'static [&'static str] {
        &["az-layout", "compute-platform"]
    }

    fn decide(&self, ctx: &Context<'_>, arch: &mut Architecture) -> Decision {
        let req = ctx.req;
        let p = ctx.prices;
        let target = req.availability;
        let d = Decision::new(self.id(), self.title());

        // Non-relational stores are recorded and priced, but need no tier decision.
        let mut extra_lines = Vec::new();
        for s in &req.data_stores {
            match s.engine {
                StoreEngine::Dynamodb => {
                    arch.tables.push(TablePlan {
                        name: s.name.clone(),
                    });
                    extra_lines.extend(dynamodb_lines(&p, s, load(req, ctx, s)));
                }
                StoreEngine::S3 => {
                    arch.buckets.push(BucketPlan {
                        name: s.name.clone(),
                    });
                    extra_lines.push(p.usage(
                        Layer::Data,
                        &format!("bucket:{}", s.name),
                        "S3 Standard storage (GB)",
                        s.size_gb,
                        keys::S3_GB_MONTH,
                    ));
                }
                _ => {}
            }
        }
        let stores: Vec<&DataStore> = req.relational_stores().collect();
        let Some(primary_store) = stores
            .iter()
            .copied()
            .max_by(|a, b| a.size_gb.total_cmp(&b.size_gb))
        else {
            let chosen = if arch.tables.is_empty() {
                "none"
            } else {
                "dynamodb"
            };
            return d
                .choose(chosen, "No relational store requested")
                .driver(
                    Input::StoreEngine,
                    "no postgres/mysql",
                    "nothing needs a relational engine",
                )
                .costs(extra_lines)
                .minor();
        };
        let ld = load(req, ctx, primary_store);
        let size = primary_store.size_gb;
        let restore = single_az_restore_minutes(size);
        let need_sync = req.rpo_minutes == 0;
        let pitr_ok = req.rpo_minutes >= 5;
        let restore_ok = f64::from(req.rto_minutes) >= restore;
        let need_multi_az = target >= Availability::P999 || !pitr_ok || !restore_ok;
        let fast_failover = req.rto_minutes <= 5;
        let spiky = req.http_workloads().any(|w| {
            w.traffic.shape == TrafficShape::Spiky
                && w.traffic.burst_factor() >= ctx.policy.lambda_min_burst_factor
        });
        let aurora_needed = target >= Availability::P9999
            || fast_failover
            || (req.rpo_minutes <= 1 && target >= Availability::P9995);

        #[derive(Clone, Copy, PartialEq)]
        enum Family {
            Rds,
            Aurora,
            Serverless,
        }
        let pinned = ctx.pinned(self.id());
        let family = match pinned {
            Some("aurora-serverless-v2") => Family::Serverless,
            Some(t) if t.starts_with("aurora") => Family::Aurora,
            Some(t) if t.starts_with("rds") => Family::Rds,
            _ if spiky => Family::Serverless,
            _ if aurora_needed => Family::Aurora,
            _ => Family::Rds,
        };
        let (tier, instances) = match family {
            Family::Rds if need_multi_az => (DbTier::RdsMultiAz, 2),
            Family::Rds => (DbTier::RdsSingleAz, 1),
            Family::Aurora => {
                let n = if target >= Availability::P9999 {
                    3
                } else if need_multi_az {
                    2
                } else {
                    1
                };
                (
                    if n >= 2 {
                        DbTier::AuroraMultiAz
                    } else {
                        DbTier::AuroraSingleInstance
                    },
                    n,
                )
            }
            Family::Serverless => {
                let reader = if ctx.lean() {
                    target >= Availability::P9995 || !pitr_ok || need_sync
                } else {
                    need_multi_az
                };
                (DbTier::AuroraServerlessV2, if reader { 2 } else { 1 })
            }
        };
        let class = class_for(tier, ld, req);
        let (acu_min, acu_max, acu_avg) = acu(ld, ctx);

        let cost_of = |t: DbTier, n: u32| -> f64 {
            total(&db_lines(
                &p,
                t,
                n,
                class_for(t, ld, req),
                primary_store,
                ld,
                acu_avg,
            ))
        };
        let mut lines: Vec<CostLine> = Vec::new();
        for s in &stores {
            let l = load(req, ctx, s);
            lines.extend(db_lines(&p, tier, instances, class, s, l, acu_avg));
            arch.databases.push(DatabasePlan {
                name: s.name.clone(),
                engine: s.engine,
                tier,
                instance_class: class.map(str::to_owned),
                instances,
                acu_min,
                acu_max,
                storage_gb: (s.size_gb * 1.25).max(20.0).ceil() as u32,
                engine_version: engine_version(s.engine, tier),
                deletion_protection: req.primary,
            });
        }
        let compute_lambda = arch.compute() == ComputePlatform::Lambda;
        if compute_lambda {
            arch.rds_proxy = true;
            let units = match (tier, class) {
                (DbTier::AuroraServerlessV2, _) => 8.0,
                (_, Some(c)) if c.contains("large") || c.contains("medium") => 2.0,
                _ => 2.0,
            };
            lines.push(p.hourly(
                Layer::Data,
                &format!("database:{}", primary_store.name),
                "RDS Proxy (connection pooling for Lambda)",
                units * stores.len() as f64,
                keys::RDS_PROXY_VCPU_HOUR,
            ));
        }
        lines.extend(extra_lines);

        let names: Vec<&str> = stores.iter().map(|s| s.name.as_str()).collect();
        let engine = primary_store.engine;
        let mut d = d
            .choose(
                tier.slug(),
                format!("{} for {} ({engine})", tier, list(&names)),
            )
            .costs(lines);

        if let Some(pinned) = pinned {
            d = d.driver(
                Input::Environments,
                &req.primary_env,
                format!(
                    "same engine family as {} ({pinned}); only size and redundancy differ",
                    req.primary_env
                ),
            );
        }

        // Why this tier.
        match tier {
            DbTier::RdsSingleAz => {
                d = d
                    .driver(Input::Availability, target, "the single-AZ RDS SLA (99.5%) meets the target")
                    .driver(Input::Rpo, format!("{} min", req.rpo_minutes), "point-in-time recovery (5-minute granularity) meets the RPO")
                    .driver(Input::Rto, format!("{} min", req.rto_minutes), format!("restoring {size:.0} GB takes ~{restore:.0} min, inside the RTO"))
                    .because(format!(
                        "One RDS instance in one AZ with automated backups and point-in-time recovery. {target} allows ~{:.0} minutes of downtime a month; if the instance or its AZ fails, a restore takes ~{restore:.0} minutes and loses at most ~5 minutes of writes, which fits an RTO of {} min and an RPO of {} min. The cheapest tier that meets every requirement.",
                        target.downtime_minutes_per_month(),
                        req.rto_minutes,
                        req.rpo_minutes
                    ))
                    .risk(format!(
                        "No standby: an AZ outage or instance failure means a ~{restore:.0}-minute restore and up to 5 minutes of data loss. The database SLA equals the target, so there is no headroom; move to Multi-AZ when the target rises."
                    ));
            }
            DbTier::RdsMultiAz => {
                if target >= Availability::P999 {
                    d = d.driver(
                        Input::Availability,
                        target,
                        "needs a standby in a second AZ (Multi-AZ SLA 99.95%)",
                    );
                }
                if need_sync {
                    d = d.driver(
                        Input::Rpo,
                        "0 min",
                        "zero data loss needs synchronous replication to a standby",
                    );
                } else if !pitr_ok {
                    d = d.driver(
                        Input::Rpo,
                        format!("{} min", req.rpo_minutes),
                        "below PITR's ~5-minute granularity: needs synchronous replication",
                    );
                }
                if !restore_ok {
                    d = d.driver(Input::Rto, format!("{} min", req.rto_minutes), format!("a restore (~{restore:.0} min) would blow the RTO; failover takes 1-2 minutes"));
                }
                d = d.because(format!(
                    "RDS Multi-AZ keeps a synchronous standby in a second AZ. Failover is automatic (DNS flip, typically 60-120 s) and loses no committed transactions, which covers {target}, an RTO of {} min and an RPO of {} min. Aurora's faster failover and 3-AZ storage are not needed at this target and would cost more.",
                    req.rto_minutes, req.rpo_minutes
                ));
            }
            DbTier::AuroraMultiAz | DbTier::AuroraSingleInstance => {
                if target >= Availability::P9995 {
                    d = d.driver(Input::Availability, target, "Aurora Multi-AZ carries a 99.99% SLA; RDS Multi-AZ (99.95%) leaves no headroom");
                }
                if req.rpo_minutes <= 1 {
                    d = d.driver(Input::Rpo, format!("{} min", req.rpo_minutes), "writes are acknowledged by a 4-of-6 quorum across 3 AZs: no committed data is lost on failover");
                }
                if req.rto_minutes <= 15 {
                    d = d.driver(
                        Input::Rto,
                        format!("{} min", req.rto_minutes),
                        "Aurora fails over to a reader in ~30 s, well inside the RTO",
                    );
                }
                d = d.because(format!(
                    "Aurora stores six copies of the data across three AZs and fails over to a reader replica in about 30 seconds. With {instances} instance(s) ({} each) the cluster survives an instance or AZ failure with no data loss, which RTO {} min / RPO {} min at {target} require.",
                    class.unwrap_or("-"),
                    req.rto_minutes,
                    req.rpo_minutes
                ))
                .risk("Aurora I/O is billed per request on the standard configuration; switch to I/O-Optimized if I/O exceeds ~25% of the database bill.");
            }
            DbTier::AuroraServerlessV2 => {
                d = d
                    .driver(Input::TrafficShape, "spiky", "capacity must follow bursts in seconds and fall back when idle")
                    .driver(Input::PeakRps, format!("{:.0} rps", ld.peak_rps), format!("scales from {acu_min} to {acu_max} ACU without a resize or failover"))
                    .driver(Input::StoreEngine, engine, format!("the application is written against {engine}; serverless v2 keeps the engine and the SQL"));
                if instances >= 2 {
                    d = d.driver(
                        Input::Availability,
                        target,
                        "a reader in a second AZ gives a ~30 s failover target",
                    );
                }
                d = d
                    .because(format!(
                        "Aurora Serverless v2 adjusts capacity in fine-grained steps within seconds, from {acu_min} to {acu_max} ACU (1 ACU = 2 GiB RAM), and bills per ACU-second. That matches traffic that idles and then bursts: a provisioned instance would be sized (and paid) for the peak all month. {instances} instance(s): {}.",
                        if instances >= 2 { "writer plus a reader in another AZ (failover target)" } else { "writer only; recovery recreates the instance" }
                    ))
                    .risk(format!(
                        "At the {acu_min}-ACU floor the buffer cache is small, so the first queries of a burst are slower; raise the minimum if p99 latency at burst start matters."
                    ));
            }
        }
        if compute_lambda {
            d = d.because(
                "Lambda opens a connection per concurrent execution, so a burst can exhaust PostgreSQL's connection limit. RDS Proxy pools connections, pins IAM authentication and shortens failover for clients.",
            );
        }

        // Alternatives considered.
        let single_reason = {
            let mut why = Vec::new();
            if target >= Availability::P999 {
                why.push(format!("single-AZ RDS is covered at 99.5%, below {target}"));
            }
            if !pitr_ok {
                why.push(format!("PITR restores to ~5 minutes ago; an RPO of {} min needs synchronous replication", req.rpo_minutes));
            }
            if !restore_ok {
                why.push(format!(
                    "restoring {size:.0} GB takes ~{restore:.0} min, beyond the {}-min RTO",
                    req.rto_minutes
                ));
            }
            if why.is_empty() {
                why.push(if spiky {
                    "a fixed instance must be sized for the burst peak all month".to_owned()
                } else {
                    "cheaper, but the chosen tier is required by the requirements above".to_owned()
                });
            }
            why.join("; ")
        };
        for alt in [
            DbTier::RdsSingleAz,
            DbTier::RdsMultiAz,
            DbTier::AuroraMultiAz,
            DbTier::AuroraServerlessV2,
        ] {
            if alt == tier {
                continue;
            }
            let reason = match alt {
                DbTier::RdsSingleAz => single_reason.clone(),
                DbTier::RdsMultiAz => {
                    if aurora_needed {
                        format!(
                            "failover takes 60-120 s and the SLA is 99.95%; {target} with RTO {} min / RPO {} min needs Aurora's ~30 s failover and quorum storage",
                            req.rto_minutes, req.rpo_minutes
                        )
                    } else if spiky {
                        "a fixed-size primary and standby must both be sized for the burst peak"
                            .to_owned()
                    } else {
                        format!(
                            "doubles instance and storage cost for a standby that {target} with RPO {} min does not require",
                            req.rpo_minutes
                        )
                    }
                }
                DbTier::AuroraMultiAz => {
                    if spiky {
                        "provisioned instances must be sized for the burst peak; serverless v2 follows the load".to_owned()
                    } else {
                        format!(
                            "its strengths (≈30 s failover, 6-way storage, up to 15 readers) are not required at {target} with RTO {} min",
                            req.rto_minutes
                        )
                    }
                }
                _ => format!(
                    "per-ACU pricing costs more than an equivalent provisioned instance under {} load; elastic capacity is not needed",
                    if spiky { "this" } else { "steady" }
                ),
            };
            let n = match alt {
                DbTier::RdsMultiAz => 2,
                DbTier::RdsSingleAz => 1,
                _ => instances.max(2),
            };
            d = d.reject(alt.slug(), Some(cost_of(alt, n)), reason);
        }
        let ddb = total(&dynamodb_lines(&p, primary_store, ld));
        d = d.reject(
            "dynamodb",
            Some(ddb),
            format!(
                "the application is written against {engine} (schema, joins, multi-table transactions); DynamoDB means redesigning around access patterns, an application rewrite rather than an infrastructure choice{}",
                if spiky {
                    format!(". For pure key-value access it would be the cheapest fit for this traffic (on-demand ~{})", per_month(ddb))
                } else {
                    String::new()
                }
            ),
        );
        if class.is_some_and(|c| c.contains("t4g")) && req.primary {
            d = d.risk("Burstable (t4g) classes depend on CPU credits: alarm on CPUCreditBalance and move to m7g when it trends down.");
        }
        d.note(format!(
            "{} {}, {} instance(s), {}storage {} GB, engine {}",
            tier,
            class.unwrap_or("serverless"),
            instances,
            if tier == DbTier::AuroraServerlessV2 {
                format!("{acu_min}-{acu_max} ACU, ")
            } else {
                String::new()
            },
            (size * 1.25).max(20.0).ceil(),
            engine_version(engine, tier)
        ))
    }
}

/// ElastiCache or not.
#[derive(Debug)]
pub struct Cache;

impl Rule for Cache {
    fn id(&self) -> &'static str {
        "cache"
    }
    fn title(&self) -> &'static str {
        "Caching"
    }
    fn question(&self) -> &'static str {
        "Does the system need a managed cache in front of the database?"
    }
    fn options(&self) -> &'static [&'static str] {
        &["none", "elasticache-valkey", "elasticache-serverless"]
    }
    fn reads(&self) -> &'static [Input] {
        &[
            Input::StoreEngine,
            Input::ReadRatio,
            Input::TrafficRps,
            Input::TrafficShape,
            Input::Availability,
            Input::Budget,
        ]
    }
    fn depends_on(&self) -> &'static [&'static str] {
        &["database"]
    }

    fn decide(&self, ctx: &Context<'_>, arch: &mut Architecture) -> Decision {
        let req = ctx.req;
        let p = ctx.prices;
        let d = Decision::new(self.id(), self.title());
        let redis = req
            .data_stores
            .iter()
            .find(|s| s.engine == StoreEngine::Redis);
        let read_ratio = req
            .relational_stores()
            .map(DataStore::read_ratio)
            .fold(0.0, f64::max);
        let read_qps = req.total_http_rps() * ctx.policy.db_queries_per_request * read_ratio;
        let spiky = req
            .http_workloads()
            .any(|w| w.traffic.shape == TrafficShape::Spiky);
        let multi_az = req.availability >= Availability::P999;
        let node = if req.primary && req.availability >= Availability::P999 {
            keys::CACHE_CLASSES[1]
        } else {
            keys::CACHE_CLASSES[0]
        };
        let nodes = if multi_az { 2.0 } else { 1.0 };
        let provisioned = vec![p.hourly(
            Layer::Data,
            "cache",
            &format!("ElastiCache Valkey {node} x{nodes}"),
            nodes,
            &keys::cache_class(node),
        )];
        let serverless = vec![
            p.hourly(
                Layer::Data,
                "cache",
                "ElastiCache Serverless storage (1 GB)",
                1.0,
                keys::CACHE_SERVERLESS_GB_HOUR,
            ),
            p.usage(
                Layer::Data,
                "cache",
                "ElastiCache Serverless ECPU (M)",
                read_qps * SECONDS_PER_MONTH / 1e6,
                keys::CACHE_SERVERLESS_ECPU,
            ),
        ];
        let read_heavy = read_qps >= ctx.policy.cache_min_read_qps
            && read_ratio >= ctx.policy.cache_min_read_ratio;

        if redis.is_some() || (read_heavy && !ctx.lean()) {
            let use_serverless = spiky;
            let name = redis
                .map(|r| r.name.clone())
                .unwrap_or_else(|| "cache".to_owned());
            arch.cache = Some(CachePlan {
                name,
                serverless: use_serverless,
                node_type: node.to_owned(),
                replicas: if multi_az { 1 } else { 0 },
                multi_az,
            });
            let (option, lines, alt, alt_lines) = if use_serverless {
                (
                    "elasticache-serverless",
                    serverless,
                    "elasticache-valkey",
                    provisioned,
                )
            } else {
                (
                    "elasticache-valkey",
                    provisioned,
                    "elasticache-serverless",
                    serverless,
                )
            };
            let mut d = d
                .choose(option, "ElastiCache (Valkey) with encryption in transit and at rest")
                .costs(lines.clone())
                .reject(alt, Some(total(&alt_lines)), if use_serverless {
                    "fixed nodes must be sized for the burst"
                } else {
                    "per-ECPU billing costs more than fixed nodes under steady load"
                })
                .because("Valkey is the open-source, Redis-compatible engine ElastiCache prices ~20-33% below Redis OSS. Encryption in transit and at rest, AUTH token from Secrets Manager, automatic failover when replicated.");
            if redis.is_some() {
                d = d.driver(
                    Input::StoreEngine,
                    "redis",
                    "the application uses Redis directly",
                );
            } else {
                d = d
                    .driver(
                        Input::ReadRatio,
                        format!("{:.0}% reads", read_ratio * 100.0),
                        "hot reads can be served from memory",
                    )
                    .driver(
                        Input::TrafficRps,
                        format!("{read_qps:.0} read qps"),
                        "enough read load that a cache pays for itself",
                    );
            }
            if multi_az {
                d = d.driver(
                    Input::Availability,
                    req.availability,
                    "a replica in a second AZ with automatic failover",
                );
            }
            if spiky {
                d = d.driver(
                    Input::TrafficShape,
                    "spiky",
                    "serverless cache capacity follows the bursts",
                );
            }
            return d;
        }
        let cost = total(&provisioned);
        let mut d = d
            .choose("none", "No cache: the database handles the read load")
            .driver(
                Input::TrafficRps,
                format!("{read_qps:.0} read qps"),
                format!("below the {:.0} qps where a cache starts paying for itself", ctx.policy.cache_min_read_qps),
            )
            .because(format!(
                "Estimated read load is ~{read_qps:.0} queries/s, which the database instance and its buffer cache serve comfortably. A cache would add invalidation logic and another failure mode before it buys anything."
            ))
            .reject("elasticache-valkey", Some(cost), "adds cache invalidation and a new failure mode for load the database already handles")
            .minor();
        if read_heavy && ctx.lean() {
            d = d.driver(Input::Budget, format!("${:.0}", req.budget_usd), "a cache would help, but the budget does not cover it; the database absorbs the reads");
        }
        d
    }
}
