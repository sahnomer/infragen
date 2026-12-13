//! Observability baseline.

use super::per_month;
use crate::engine::Context;
use crate::engine::architecture::{Architecture, ComputePlatform, ObservabilityTier};
use crate::engine::decision::{Decision, Input};
use crate::engine::registry::Rule;
use crate::engine::sizing::{SECONDS_PER_MONTH, average_rps};
use crate::layer::Layer;
use crate::pricing::{CostLine, keys, total};
use crate::spec::Availability;

/// Fast-burn multiplier for the error-budget alarm (Google SRE workbook: 2% of a 30-day
/// budget in one hour = 14.4x the sustainable error rate).
const FAST_BURN: f64 = 14.4;

#[derive(Debug)]
pub struct Observability;

impl Rule for Observability {
    fn id(&self) -> &'static str {
        "observability"
    }
    fn title(&self) -> &'static str {
        "Observability baseline"
    }
    fn question(&self) -> &'static str {
        "What metrics, logs, traces and alarms does the system ship with?"
    }
    fn options(&self) -> &'static [&'static str] {
        &[
            "cloudwatch-baseline",
            "cloudwatch-enhanced",
            "managed-prometheus",
        ]
    }
    fn reads(&self) -> &'static [Input] {
        &[
            Input::Availability,
            Input::Compliance,
            Input::Budget,
            Input::TrafficRps,
            Input::Environments,
        ]
    }
    fn depends_on(&self) -> &'static [&'static str] {
        &["compute-platform"]
    }

    fn decide(&self, ctx: &Context<'_>, arch: &mut Architecture) -> Decision {
        let req = ctx.req;
        let p = ctx.prices;
        let pol = ctx.policy;
        let target = req.availability;
        let compute = arch.compute();
        let wants_enhanced = target >= Availability::P999 || req.compliance.any();
        let tier = if compute == ComputePlatform::Eks {
            ObservabilityTier::ManagedPrometheus
        } else if wants_enhanced
            && !(ctx.lean() && target < Availability::P9995 && !req.compliance.any())
        {
            ObservabilityTier::Enhanced
        } else {
            ObservabilityTier::Baseline
        };
        let retention = if req.compliance.any() {
            365
        } else if req.primary {
            30
        } else {
            14
        };
        let error_pct = ((100.0 - target.percent()) * FAST_BURN * 100.0).round() / 100.0;
        let obs = &mut arch.observability;
        obs.tier = tier;
        obs.log_retention_days = retention;
        obs.tracing = tier != ObservabilityTier::Baseline;
        obs.container_insights =
            tier != ObservabilityTier::Baseline && compute != ComputePlatform::Lambda;
        obs.error_rate_alarm_pct = error_pct;
        obs.latency_p99_ms = if target >= Availability::P9995 {
            500
        } else {
            1000
        };

        let services = arch.services.len().max(1) as f64;
        let requests_m: f64 = req
            .http_workloads()
            .map(|w| average_rps(w, pol))
            .sum::<f64>()
            * SECONDS_PER_MONTH
            / 1e6;
        let log_gb =
            requests_m * pol.logs_gb_per_million_requests + services * pol.logs_gb_base_per_service;
        let alarms = services * 3.0
            + 4.0 * arch.databases.len() as f64
            + 2.0 * arch.queues.len() as f64
            + 2.0;
        let mut base: Vec<CostLine> = vec![
            p.usage(
                Layer::Observability,
                "logs",
                "CloudWatch Logs ingestion (GB)",
                log_gb,
                keys::LOGS_INGEST_GB,
            ),
            p.usage(
                Layer::Observability,
                "logs",
                &format!("Log storage ({retention}-day retention, GB)"),
                log_gb * (f64::from(retention) / 30.0).max(1.0),
                keys::LOGS_STORAGE_GB_MONTH,
            ),
            p.usage(
                Layer::Observability,
                "alarms",
                "CloudWatch alarms",
                alarms,
                keys::ALARM_MONTH,
            ),
            p.usage(
                Layer::Observability,
                "dashboard",
                "CloudWatch dashboard",
                1.0,
                keys::DASHBOARD_MONTH,
            ),
        ];
        let tasks: f64 = arch.services.iter().map(|s| f64::from(s.min)).sum();
        let mut enhanced = vec![p.usage(
            Layer::Observability,
            "tracing",
            &format!(
                "X-Ray traces ({}% sampled, M)",
                pol.trace_sample_rate * 100.0
            ),
            requests_m * pol.trace_sample_rate,
            keys::XRAY_TRACES,
        )];
        if compute != ComputePlatform::Lambda {
            enhanced.push(p.usage(
                Layer::Observability,
                "container-insights",
                "Container Insights (per task/node)",
                tasks,
                keys::CONTAINER_INSIGHTS_TASK_MONTH,
            ));
        }
        let prom = vec![p.usage(
            Layer::Observability,
            "prometheus",
            "Amazon Managed Prometheus ingestion (10M samples)",
            // ~500 active series per pod, scraped every 30 s.
            tasks.max(1.0) * 500.0 * 2.0 * 43_800.0 / 1e7,
            keys::AMP_SAMPLES,
        )];
        let enhanced_cost = total(&enhanced);

        let d = Decision::new(self.id(), self.title())
            .driver(
                Input::Availability,
                target,
                format!(
                    "error budget {:.2}%: the fast-burn alarm fires at {error_pct}% 5xx (14.4x the sustainable rate), p99 latency alarm at {} ms",
                    100.0 - target.percent(),
                    obs.latency_p99_ms
                ),
            )
            .because(format!(
                "Alarms are derived from the SLO, not picked by feel: a {target} target leaves a {:.2}% error budget, and the fast-burn alarm fires when 5xx responses exceed {error_pct}% (burning 2% of the monthly budget in an hour). Alarms route to an SNS topic; logs keep {retention} days.",
                100.0 - target.percent()
            ))
            .risk("Alarms page nobody until the SNS topic has a subscriber (PagerDuty, Opsgenie, email).");
        let d = if req.compliance.any() {
            d.driver(
                Input::Compliance,
                req.compliance,
                "logs are retained 365 days (PCI DSS 10.5.1: 12 months, 3 immediately available)",
            )
        } else {
            d
        };
        match tier {
            ObservabilityTier::ManagedPrometheus => {
                base.extend(prom);
                base.extend(enhanced);
                d.choose("managed-prometheus", "Amazon Managed Prometheus for cluster metrics, CloudWatch for logs and alarms, X-Ray/ADOT traces")
                    .because("On EKS the team's existing Prometheus/Grafana practice carries over: Amazon Managed Prometheus ingests cluster and app metrics without running Prometheus servers, CloudWatch keeps logs and the SLO alarms, ADOT ships traces to X-Ray.")
                    .costs(base)
                    .reject("cloudwatch-enhanced", None, "Container Insights alone misses the PromQL dashboards and alerts a Kubernetes team already relies on")
            }
            ObservabilityTier::Enhanced => {
                base.extend(enhanced);
                d.choose("cloudwatch-enhanced", "CloudWatch with Container/Lambda Insights, X-Ray tracing and SLO burn-rate alarms")
                    .because(format!("At {target} the team needs to find *where* latency or errors come from within the error budget, so tracing (sampled) and per-task metrics are on."))
                    .costs(base)
                    .reject("cloudwatch-baseline", None, format!("saves ~{} but leaves no tracing or per-task metrics to debug inside a {:.0}-minute monthly error budget", per_month(enhanced_cost), target.downtime_minutes_per_month()))
                    .reject("third-party-apm", None, "richer APM, but per-host/per-GB pricing; plug in later through OpenTelemetry without changing the platform")
            }
            ObservabilityTier::Baseline => {
                let d = d
                    .choose("cloudwatch-baseline", "CloudWatch logs, core metrics, SLO alarms and one dashboard")
                    .costs(base)
                    .reject("cloudwatch-enhanced", None, format!("tracing and Container Insights (~{}) are not needed to run {target} with this team size", per_month(enhanced_cost)));
                if ctx.lean() && wants_enhanced {
                    d.driver(
                        Input::Budget,
                        format!("${:.0}", req.budget_usd),
                        "tracing and per-task metrics were dropped to fit the budget",
                    )
                } else {
                    d
                }
            }
        }
    }
}
