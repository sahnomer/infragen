//! Compute rules: platform choice and background job plumbing.

use super::{list, per_month};
use crate::engine::Context;
use crate::engine::architecture::{
    Architecture, ComputePlatform, QueuePlan, SchedulePlan, ServicePlan,
};
use crate::engine::decision::{Decision, Input};
use crate::engine::registry::{Parity, Rule};
use crate::engine::sizing::{
    SECONDS_PER_MONTH, alb_lines, apigw_line, average_rps, container_capacity, eks_lines,
    fargate_line, lambda_lines, task_size,
};
use crate::layer::Layer;
use crate::pricing::{CostLine, keys, total};
use crate::spec::{Availability, LAMBDA_MAX_SECONDS, TrafficShape, WorkloadKind};

/// Lambda vs ECS Fargate vs EKS.
#[derive(Debug)]
pub struct ComputePlatformRule;

struct Candidate {
    lines: Vec<CostLine>,
    /// Including the front door the platform implies (API Gateway or ALB).
    comparable: f64,
}

impl Rule for ComputePlatformRule {
    fn id(&self) -> &'static str {
        "compute-platform"
    }
    fn title(&self) -> &'static str {
        "Compute platform"
    }
    fn question(&self) -> &'static str {
        "Where should the application code run: Lambda, ECS on Fargate or EKS?"
    }
    fn options(&self) -> &'static [&'static str] {
        &["none", "lambda", "ecs-fargate", "eks"]
    }
    fn reads(&self) -> &'static [Input] {
        &[
            Input::WorkloadSet,
            Input::WorkloadType,
            Input::TrafficShape,
            Input::TrafficRps,
            Input::PeakRps,
            Input::MaxDuration,
            Input::WorkloadSize,
            Input::TeamKubernetes,
            Input::TeamSize,
            Input::Availability,
            Input::Budget,
            Input::Environments,
        ]
    }
    fn depends_on(&self) -> &'static [&'static str] {
        &["az-layout"]
    }
    fn parity(&self) -> Parity {
        Parity::Pinned
    }

    fn decide(&self, ctx: &Context<'_>, arch: &mut Architecture) -> Decision {
        let req = ctx.req;
        let policy = ctx.policy;
        let p = ctx.prices;
        let az = arch.az_count.max(1);
        let workloads: Vec<_> = req.compute_workloads().collect();
        let d = Decision::new(self.id(), self.title());
        if workloads.is_empty() {
            return d
                .choose("none", "No compute: only static sites")
                .driver(
                    Input::WorkloadSet,
                    "static sites only",
                    "nothing runs server-side code",
                )
                .minor();
        }
        let n = workloads.len();
        let http_avg_rps: f64 = req.http_workloads().map(|w| average_rps(w, policy)).sum();
        let has_http = req.http_workloads().next().is_some();

        // --- cost of each candidate, on the same basis -------------------------------------
        let lambda = {
            let mut lines: Vec<CostLine> = workloads
                .iter()
                .flat_map(|w| lambda_lines(&p, w, policy))
                .collect();
            if has_http {
                lines.push(apigw_line(&p, http_avg_rps, false));
            }
            let comparable = total(&lines);
            Candidate { lines, comparable }
        };
        let alb = if has_http {
            total(&alb_lines(&p, http_avg_rps, policy))
        } else {
            0.0
        };
        let caps: Vec<_> = workloads
            .iter()
            .map(|w| container_capacity(w, req, az, policy))
            .collect();
        let fargate = {
            let lines: Vec<CostLine> = workloads
                .iter()
                .zip(&caps)
                .map(|(w, c)| fargate_line(&p, w, *c))
                .collect();
            let comparable = total(&lines) + alb;
            Candidate { lines, comparable }
        };
        let pod_vcpu: f64 = workloads
            .iter()
            .zip(&caps)
            .map(|(w, c)| c.avg * task_size(w).0)
            .sum();
        let (eks_cost_lines, nodes) = eks_lines(&p, pod_vcpu, az);
        let eks = {
            let comparable = total(&eks_cost_lines) + alb;
            Candidate {
                lines: eks_cost_lines,
                comparable,
            }
        };

        // --- hard constraints ----------------------------------------------------------------
        let mut lambda_blockers = Vec::new();
        for w in &workloads {
            if let Some(s) = w.max_duration_seconds.filter(|s| *s > LAMBDA_MAX_SECONDS) {
                lambda_blockers.push(format!(
                    "{} runs up to {s} s; Lambda stops at {LAMBDA_MAX_SECONDS} s",
                    w.name
                ));
            }
            if w.memory_mb.is_some_and(|m| m > 10_240) {
                lambda_blockers.push(format!(
                    "{} needs more than Lambda's 10 GB memory cap",
                    w.name
                ));
            }
        }
        let lambda_blocked_by_sla = has_http && req.availability >= Availability::P9995;
        if lambda_blocked_by_sla {
            lambda_blockers.push(format!(
                "API Gateway (99.95%) and Lambda (99.95%) chained give 99.90% by SLA, below {}",
                req.availability
            ));
        }
        let mut eks_blockers = Vec::new();
        if !req.team.runs_kubernetes {
            eks_blockers.push(format!(
                "the team does not run Kubernetes today: EKS brings version upgrades roughly every 14 months, add-on and node lifecycle, and cluster-level security work for a {}-person team",
                req.team.size
            ));
        }
        if n < policy.eks_min_services {
            eks_blockers.push(format!(
                "{n} service(s) do not amortise a cluster (control plane {} plus upgrade cadence); the threshold is {}",
                per_month(p.hourly(Layer::Platform, "eks", "cp", 1.0, keys::EKS_CLUSTER_HOUR).monthly_usd),
                policy.eks_min_services
            ));
        }

        let spiky: Vec<&str> = req
            .http_workloads()
            .filter(|w| {
                w.traffic.shape == TrafficShape::Spiky
                    && w.traffic.burst_factor() >= policy.lambda_min_burst_factor
            })
            .map(|w| w.name.as_str())
            .collect();
        let serverless_pref = workloads
            .iter()
            .any(|w| w.kind == WorkloadKind::ServerlessApi);
        let lambda_much_cheaper = lambda.comparable < 0.6 * fargate.comparable;

        let chosen = if let Some(pinned) = ctx.pinned(self.id()) {
            match pinned {
                "lambda" => ComputePlatform::Lambda,
                "eks" => ComputePlatform::Eks,
                _ => ComputePlatform::EcsFargate,
            }
        } else if eks_blockers.is_empty() {
            ComputePlatform::Eks
        } else if lambda_blockers.is_empty()
            && (!spiky.is_empty() || serverless_pref || lambda_much_cheaper)
        {
            ComputePlatform::Lambda
        } else {
            ComputePlatform::EcsFargate
        };

        // --- architecture --------------------------------------------------------------------
        arch.compute = Some(chosen);
        arch.services = workloads
            .iter()
            .zip(&caps)
            .map(|(w, cap)| {
                let (cpu, memory_mb) = task_size(w);
                let timeout_seconds =
                    w.max_duration_seconds
                        .unwrap_or(if w.is_http() { 30 } else { 300 });
                let (min, max) = if chosen == ComputePlatform::Lambda {
                    // max = concurrency needed at peak (Little's law) with 50% headroom.
                    let dur = if w.is_http() {
                        policy.lambda_avg_duration_ms / 1000.0
                    } else {
                        f64::from(timeout_seconds) / 2.0
                    };
                    (0, ((w.traffic.peak() * dur * 1.5).ceil() as u32).max(10))
                } else {
                    (cap.min, cap.max)
                };
                ServicePlan {
                    name: w.name.clone(),
                    kind: w.kind,
                    cpu,
                    memory_mb: if chosen == ComputePlatform::Lambda {
                        w.memory_mb.unwrap_or(1024).min(10_240)
                    } else {
                        memory_mb
                    },
                    min,
                    max,
                    public: w.exposure == crate::spec::Exposure::Public,
                    port: w.port(),
                    queue: None,
                    schedule: None,
                    timeout_seconds,
                }
            })
            .collect();

        let comparison = format!(
            "Monthly estimates including the front door each option implies (API Gateway for Lambda, an ALB for containers): Lambda {}, ECS Fargate {}, EKS {}.",
            per_month(lambda.comparable),
            per_month(fargate.comparable),
            per_month(eks.comparable)
        );
        let names: Vec<&str> = workloads.iter().map(|w| w.name.as_str()).collect();

        // --- pinned (non-primary environments) -----------------------------------------------
        if ctx.pinned(self.id()).is_some() {
            let cand = match chosen {
                ComputePlatform::Lambda => lambda,
                ComputePlatform::EcsFargate => fargate,
                ComputePlatform::Eks => eks,
            };
            return d
                .choose(chosen.slug(), format!("{chosen}, same as {}", req.primary_env))
                .driver(
                    Input::Environments,
                    &req.primary_env,
                    "dev/prod parity: every environment runs the platform production runs",
                )
                .because(format!(
                    "{} inherits the platform chosen for {}. Running a different platform outside production would hide exactly the failures (timeouts, scaling, IAM) that staging exists to catch. Only sizing differs.",
                    req.env, req.primary_env
                ))
                .costs(cand.lines)
                .comparable(cand.comparable);
        }

        let d = match chosen {
            ComputePlatform::Eks => d
                .choose("eks", format!("Amazon EKS for {n} services"))
                .driver(
                    Input::TeamKubernetes,
                    "true",
                    "the team already operates Kubernetes: tooling (Helm, GitOps, policies), runbooks and skills transfer directly",
                )
                .driver(
                    Input::WorkloadSet,
                    format!("{n} services ({})", list(&names)),
                    format!(
                        "at least {} services: a shared cluster bin-packs them and gives one deployment model",
                        policy.eks_min_services
                    ),
                )
                .because(format!(
                    "EKS is the expensive option to *operate*, so it needs two things at once: people who already run Kubernetes, and enough services to amortise a cluster. Both hold here: the team runs Kubernetes and there are {n} services. The cluster runs a Graviton managed node group (~{nodes} x m7g.large at the expected load), private API endpoint, IMDSv2-only nodes and EKS Pod Identity for per-service IAM."
                ))
                .because(comparison)
                .costs(eks.lines)
                .comparable(eks.comparable)
                .reject(
                    "ecs-fargate",
                    Some(fargate.comparable),
                    "would work, but a team fluent in Kubernetes would run two orchestration models, and many small services bin-pack better on shared nodes than as per-task Fargate billing",
                )
                .reject(
                    "lambda",
                    Some(lambda.comparable),
                    if lambda_blockers.is_empty() {
                        "steady multi-service traffic keeps capacity busy; per-request billing and per-function deployment add cost and sprawl".to_owned()
                    } else {
                        lambda_blockers.join("; ")
                    },
                )
                .risk("Kubernetes minor versions leave standard support after ~14 months (extended support costs 6x the control-plane rate): schedule upgrades.")
                .risk("Ingress uses an ALB managed by Terraform plus TargetGroupBinding (AWS Load Balancer Controller), so the edge layer stays declarative and outside the cluster."),
            ComputePlatform::Lambda => {
                let mut d = d.choose("lambda", "AWS Lambda behind API Gateway, workers on SQS event sources");
                if !spiky.is_empty() {
                    let w = req.http_workloads().find(|w| w.name == spiky[0]).expect("spiky workload exists");
                    let peak_tasks = (w.traffic.peak() / (task_size(w).0 * policy.rps_per_vcpu * policy.target_cpu_utilisation)).ceil();
                    d = d
                        .driver(
                            Input::TrafficShape,
                            format!("spiky ({:.0}x)", w.traffic.burst_factor()),
                            "bursts arrive faster than container autoscaling reacts; Lambda scales per request in seconds",
                        )
                        .driver(
                            Input::PeakRps,
                            format!("{:.0} rps", w.traffic.peak()),
                            "peak capacity is paid only while the burst lasts",
                        )
                        .driver(
                            Input::TrafficRps,
                            format!("{:.1} rps baseline", w.traffic.rps),
                            "a near-idle baseline means always-on capacity would mostly be paid for idle",
                        )
                        .because(format!(
                            "Traffic for {} idles around {:.1} rps and bursts {:.0}x to {:.0} rps. Fargate scale-out takes 1-3 minutes (metric period, task launch, image pull), so absorbing that burst means keeping ~{peak_tasks:.0} tasks warm or dropping requests during the ramp. Lambda scales per request and costs nothing between bursts. The same container image runs on Lambda via the Lambda Web Adapter, so the choice stays reversible.",
                            list(&spiky),
                            w.traffic.rps,
                            w.traffic.burst_factor(),
                            w.traffic.peak()
                        ))
                        .reject(
                            "ecs-fargate",
                            Some(fargate.comparable),
                            format!(
                                "scale-out lags the {:.0}x bursts by minutes; covering them means pre-provisioning for peak or accepting errors during the ramp",
                                w.traffic.burst_factor()
                            ),
                        );
                } else if serverless_pref {
                    d = d
                        .driver(Input::WorkloadType, "serverless-api", "the API is written for a serverless runtime")
                        .because("The workload is declared as a serverless API, and nothing in the requirements rules Lambda out.")
                        .reject("ecs-fargate", Some(fargate.comparable), "the code is packaged for Lambda; containers would mean re-platforming without a requirement behind it");
                } else {
                    d = d
                        .driver(
                            Input::TrafficRps,
                            format!("{:.1} rps", req.total_http_rps()),
                            "at this volume per-request billing is far below the cost of always-on tasks plus a load balancer",
                        )
                        .driver(Input::Budget, format!("${:.0}", req.budget_usd), "cost is the deciding factor between otherwise viable options")
                        .because("Traffic is low enough that paying per request beats keeping tasks and an ALB running all month.")
                        .reject("ecs-fargate", Some(fargate.comparable), "always-on tasks and an ALB cost more than the requests themselves at this volume");
                }
                d.because(comparison)
                    .costs(lambda.lines)
                    .comparable(lambda.comparable)
                    .reject("eks", Some(eks.comparable), eks_blockers.join("; "))
                    .risk("Each burst can open hundreds of database connections: the database layer adds RDS Proxy to pool them.")
                    .risk("Account-level Lambda concurrency (default 1,000) is shared by every function in the region; reserved concurrency caps each function.")
            }
            ComputePlatform::EcsFargate => {
                let mut d = d.choose("ecs-fargate", format!("ECS on Fargate (Graviton) for {n} services"));
                let steady = req.http_workloads().all(|w| w.traffic.shape != TrafficShape::Spiky || w.traffic.burst_factor() < policy.lambda_min_burst_factor);
                if steady && has_http {
                    d = d.driver(
                        Input::TrafficShape,
                        "steady",
                        "steady traffic keeps tasks busy, so per-request billing has nothing to save",
                    );
                }
                if lambda_blocked_by_sla {
                    d = d.driver(
                        Input::Availability,
                        req.availability,
                        "rules out the API Gateway + Lambda path (99.95% x 99.95% by SLA)",
                    );
                }
                if workloads.iter().any(|w| w.max_duration_seconds.is_some_and(|s| s > LAMBDA_MAX_SECONDS)) {
                    d = d.driver(Input::MaxDuration, "> 900 s", "jobs outlive Lambda's 15-minute limit");
                }
                if req.team.runs_kubernetes {
                    d = d.driver(
                        Input::WorkloadSet,
                        format!("{n} services"),
                        format!("below the {} services that justify running a cluster", policy.eks_min_services),
                    );
                } else {
                    d = d
                        .driver(Input::TeamKubernetes, "false", "no in-house Kubernetes: a cluster would be new operational surface")
                        .driver(Input::TeamSize, req.team.size, "a small team should spend its time on the product, not on the platform");
                }
                let fargate_cost = fargate.comparable;
                d.because(format!(
                    "ECS on Fargate runs the same containers with no cluster, nodes or AMIs to operate: AWS patches the hosts, each task gets its own ENI and IAM role, and services scale on CPU and request count. Tasks run on Graviton (ARM), ~20% cheaper than x86. {} service(s) start at {} tasks in total.",
                    n,
                    arch.services.iter().map(|s| s.min).sum::<u32>()
                ))
                .because(comparison)
                .costs(fargate.lines)
                .comparable(fargate_cost)
                .reject(
                    "lambda",
                    Some(lambda.comparable),
                    if lambda_blockers.is_empty() {
                        format!(
                            "traffic is steady at {:.0} rps: per-request billing costs more than busy containers, and scale-to-zero (Lambda's strength) is never used",
                            req.total_http_rps()
                        )
                    } else {
                        lambda_blockers.join("; ")
                    },
                )
                .reject("eks", Some(eks.comparable), eks_blockers.join("; "))
                .reject(
                    "ecs-on-ec2",
                    None,
                    "cheaper per vCPU at high utilisation, but brings back AMI patching and capacity management; revisit above ~50 vCPU sustained",
                )
                .risk("Fargate scale-out takes 1-3 minutes; the task floor and target-tracking headroom cover expected peaks, not sudden 10x bursts.")
            }
        };
        d.note(format!(
            "Sizing: {}",
            arch.services
                .iter()
                .map(|s| format!(
                    "{} {} vCPU/{} MB, {}..{}",
                    s.name, s.cpu, s.memory_mb, s.min, s.max
                ))
                .collect::<Vec<_>>()
                .join("; ")
        ))
    }
}

/// Queues and schedules for background work.
#[derive(Debug)]
pub struct AsyncJobs;

impl Rule for AsyncJobs {
    fn id(&self) -> &'static str {
        "async-jobs"
    }
    fn title(&self) -> &'static str {
        "Background jobs"
    }
    fn question(&self) -> &'static str {
        "How should background jobs be queued and triggered?"
    }
    fn options(&self) -> &'static [&'static str] {
        &[
            "none",
            "sqs-with-dlq",
            "eventbridge-scheduler",
            "sqs-and-scheduler",
        ]
    }
    fn reads(&self) -> &'static [Input] {
        &[
            Input::WorkloadType,
            Input::TrafficShape,
            Input::MaxDuration,
            Input::TrafficRps,
        ]
    }
    fn depends_on(&self) -> &'static [&'static str] {
        &["compute-platform"]
    }

    fn decide(&self, ctx: &Context<'_>, arch: &mut Architecture) -> Decision {
        let req = ctx.req;
        let p = ctx.prices;
        let d = Decision::new(self.id(), self.title());
        let mut queued = Vec::new();
        let mut scheduled = Vec::new();
        let mut jobs_per_second = 0.0;
        let lambda = arch.compute() == ComputePlatform::Lambda;
        for w in req.async_workloads() {
            let svc = arch.services.iter_mut().find(|s| s.name == w.name);
            if w.kind == crate::spec::WorkloadKind::Batch
                && w.traffic.shape == TrafficShape::Scheduled
            {
                let expression = "cron(0 2 * * ? *)".to_owned();
                if let Some(s) = svc {
                    s.schedule = Some(expression.clone());
                }
                arch.schedules.push(SchedulePlan {
                    name: w.name.clone(),
                    target: w.name.clone(),
                    expression,
                });
                scheduled.push(w.name.clone());
            } else {
                let timeout = w.max_duration_seconds.unwrap_or(300);
                // AWS guidance: visibility timeout >= 6x the consumer timeout for Lambda
                // event sources; 2x the longest job for container pollers.
                let visibility = if lambda {
                    (timeout * 6).min(43_200)
                } else {
                    (timeout * 2).clamp(60, 43_200)
                };
                arch.queues.push(QueuePlan {
                    name: w.name.clone(),
                    consumer: w.name.clone(),
                    visibility_timeout_seconds: visibility,
                    max_receive_count: 5,
                });
                if let Some(s) = svc {
                    s.queue = Some(w.name.clone());
                }
                jobs_per_second += average_rps(w, ctx.policy);
                queued.push(w.name.clone());
            }
        }
        if queued.is_empty() && scheduled.is_empty() {
            return d
                .choose("none", "No background jobs")
                .driver(
                    Input::WorkloadType,
                    "no worker/batch workloads",
                    "nothing to queue",
                )
                .minor();
        }
        let option = match (queued.is_empty(), scheduled.is_empty()) {
            (false, true) => "sqs-with-dlq",
            (true, false) => "eventbridge-scheduler",
            _ => "sqs-and-scheduler",
        };
        // send + receive + delete per job, plus empty receives (long polling keeps them low).
        let requests_m = jobs_per_second * SECONDS_PER_MONTH * 3.0 / 1e6 + 0.5;
        let mut d = d
            .choose(option, format!("SQS queues with dead-letter queues for {}", list(&queued)))
            .driver(
                Input::WorkloadType,
                format!("{} worker(s)", queued.len() + scheduled.len()),
                "background work is decoupled from requests through a durable queue",
            )
            .because(format!(
                "Each worker gets a standard SQS queue (encrypted, long polling) and a dead-letter queue after 5 failed receives. The queue absorbs bursts, so the API never waits on job capacity, and failed jobs are parked for inspection instead of retried forever. Visibility timeouts are derived from the job duration ({}).",
                arch.queues.iter().map(|q| format!("{}: {} s", q.name, q.visibility_timeout_seconds)).collect::<Vec<_>>().join(", ")
            ))
            .cost(p.usage(Layer::Platform, "sqs", "SQS requests (M)", requests_m, keys::SQS_REQUESTS))
            .reject("step-functions", None, "no multi-step orchestration, branching or human approval in the requirements; add it when a job becomes a workflow")
            .reject("amazon-mq", None, "no AMQP/JMS protocol requirement; a managed broker costs ~$30+/month per instance and needs maintenance windows")
            .reject("kinesis-or-msk", None, "jobs are independent units of work, not an ordered stream that needs replay")
            .risk("SQS delivers at least once: job handlers must be idempotent.");
        if req
            .async_workloads()
            .any(|w| w.max_duration_seconds.is_some())
        {
            d = d.driver(
                Input::MaxDuration,
                "declared",
                "visibility timeouts follow the longest job so in-flight work is not redelivered",
            );
        }
        if !scheduled.is_empty() {
            d = d
                .driver(Input::TrafficShape, "scheduled", "scheduled batch jobs are triggered by EventBridge Scheduler")
                .because(format!("{} run(s) on a schedule through EventBridge Scheduler (nightly by default; adjust the cron expression).", list(&scheduled)));
        }
        d
    }
}
