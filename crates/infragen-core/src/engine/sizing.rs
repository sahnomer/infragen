//! Capacity and cost estimators shared by rules. Deliberately simple and explained: every
//! number ends up in a [`CostLine`] with its formula.

use crate::layer::Layer;
use crate::pricing::{CostLine, Pricer, keys};
use crate::spec::{Availability, EnvRequirements, TrafficShape, Workload, WorkloadKind};

use super::policy::Policy;

pub const SECONDS_PER_MONTH: f64 = 730.0 * 3600.0;

/// Smallest Fargate memory for a vCPU size.
pub fn fargate_memory_floor(cpu: f64) -> u32 {
    match cpu {
        c if c <= 0.25 => 512,
        c if c <= 0.5 => 1024,
        c if c <= 1.0 => 2048,
        c if c <= 2.0 => 4096,
        c if c <= 4.0 => 8192,
        c if c <= 8.0 => 16384,
        _ => 32768,
    }
}

/// vCPU and memory per task, normalised to a valid Fargate size.
pub fn task_size(w: &Workload) -> (f64, u32) {
    let default_cpu = match w.kind {
        WorkloadKind::Batch => 1.0,
        _ => 0.5,
    };
    let cpu = w.cpu.unwrap_or(default_cpu);
    let mem = w.memory_mb.unwrap_or(fargate_memory_floor(cpu));
    (cpu, mem.max(fargate_memory_floor(cpu)))
}

/// Time-weighted average rps over a month.
pub fn average_rps(w: &Workload, policy: &Policy) -> f64 {
    let t = &w.traffic;
    match t.shape {
        TrafficShape::Steady => t.rps + 0.15 * (t.peak() - t.rps),
        TrafficShape::Spiky => t.rps + policy.burst_time_fraction * (t.peak() - t.rps),
        // Scheduled: peak for roughly a quarter of the time.
        TrafficShape::Scheduled => t.rps + 0.25 * (t.peak() - t.rps),
    }
}

/// Task/pod counts for a containerised workload.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Capacity {
    pub min: u32,
    pub max: u32,
    /// Average running tasks over the month (what you pay for).
    pub avg: f64,
}

pub fn container_capacity(
    w: &Workload,
    req: &EnvRequirements,
    az_count: u8,
    policy: &Policy,
) -> Capacity {
    let (cpu, _) = task_size(w);
    let per_task = (cpu * policy.rps_per_vcpu * policy.target_cpu_utilisation).max(1.0);
    let base = (w.traffic.rps / per_task).ceil() as u32;
    let peak = (w.traffic.peak() / per_task).ceil() as u32;
    let floor = if w.is_async() {
        if req.availability >= Availability::P9995 {
            2
        } else {
            1
        }
    } else if !req.primary && req.availability <= Availability::P995 {
        1
    } else if req.availability >= Availability::P999 {
        // One task per AZ, so losing an AZ never drops the service to zero.
        u32::from(az_count).max(2)
    } else {
        2
    };
    // Bursts faster than autoscaling (1-3 min to add tasks) are absorbed by warm capacity:
    // keep half of the peak running when traffic is spiky.
    let warm = if w.traffic.shape == TrafficShape::Spiky && w.is_http() {
        peak.div_ceil(2)
    } else {
        0
    };
    let min = floor.max(base).max(warm);
    let max = (min * 2).max((f64::from(peak) * 1.25).ceil() as u32);
    let burst = match w.traffic.shape {
        TrafficShape::Spiky => policy.burst_time_fraction,
        TrafficShape::Scheduled => 0.25,
        TrafficShape::Steady => 0.15,
    };
    let avg = f64::from(min) + burst * f64::from(peak.saturating_sub(min));
    Capacity { min, max, avg }
}

/// Fargate cost of one workload.
pub fn fargate_line(p: &Pricer<'_>, w: &Workload, cap: Capacity) -> CostLine {
    let (cpu, mem) = task_size(w);
    let gb = f64::from(mem) / 1024.0;
    let vcpu = p.unit(keys::FARGATE_VCPU_HOUR);
    let gbh = p.unit(keys::FARGATE_GB_HOUR);
    CostLine {
        layer: Layer::Platform,
        component: format!("service:{}", w.name),
        item: format!("Fargate ARM tasks ({cpu} vCPU / {gb} GB)"),
        monthly_usd: cap.avg * (cpu * vcpu + gb * gbh) * p.hours(),
        basis: format!(
            "avg {:.1} tasks x ({cpu} vCPU x ${vcpu:.5} + {gb} GB x ${gbh:.5}) x {} h",
            cap.avg,
            p.hours()
        ),
    }
}

/// Lambda cost of one workload (requests + duration).
pub fn lambda_lines(p: &Pricer<'_>, w: &Workload, policy: &Policy) -> Vec<CostLine> {
    let invocations_m = average_rps(w, policy) * SECONDS_PER_MONTH / 1e6;
    let duration_s = if w.is_async() {
        // Typical job: a quarter of the declared maximum, capped at 30 s.
        (f64::from(w.max_duration_seconds.unwrap_or(20)) / 4.0).min(30.0)
    } else {
        policy.lambda_avg_duration_ms / 1000.0
    };
    let mem_gb = f64::from(w.memory_mb.unwrap_or(1024)) / 1024.0;
    let component = format!("service:{}", w.name);
    vec![
        p.usage(
            Layer::Platform,
            &component,
            "Lambda requests (M)",
            invocations_m,
            keys::LAMBDA_REQUESTS,
        ),
        p.usage(
            Layer::Platform,
            &component,
            &format!("Lambda duration ({duration_s:.2} s x {mem_gb} GB arm64)"),
            invocations_m * 1e6 * duration_s * mem_gb,
            keys::LAMBDA_GB_SECOND,
        ),
    ]
}

/// EKS cluster: control plane plus a managed Graviton node group sized for the pods.
pub fn eks_lines(p: &Pricer<'_>, total_pod_vcpu: f64, az_count: u8) -> (Vec<CostLine>, u32) {
    // m7g.large: 2 vCPU; keep ~30% for system pods, DaemonSets and AZ-failure headroom.
    let usable = 2.0 * 0.7;
    let nodes = ((total_pod_vcpu / usable).ceil() as u32).max(u32::from(az_count).max(2));
    let lines = vec![
        p.hourly(
            Layer::Platform,
            "eks",
            "EKS control plane",
            1.0,
            keys::EKS_CLUSTER_HOUR,
        ),
        p.hourly(
            Layer::Platform,
            "eks",
            "Managed node group (m7g.large, on-demand)",
            f64::from(nodes),
            &keys::ec2_class("m7g.large"),
        ),
        p.usage(
            Layer::Platform,
            "eks",
            "Node root volumes (gp3, 30 GB each)",
            f64::from(nodes) * 30.0,
            keys::EBS_GP3_GB_MONTH,
        ),
    ];
    (lines, nodes)
}

/// ALB hours plus capacity units for a request rate.
pub fn alb_lines(p: &Pricer<'_>, avg_rps: f64, policy: &Policy) -> Vec<CostLine> {
    // LCU = max(new conns/s / 25, GB processed per hour, rule evals/s / 1000). With
    // keep-alive roughly one connection per 10 requests; bytes usually dominate.
    let gb_per_hour = avg_rps * policy.avg_response_kb * 3600.0 / 1e6;
    let lcu = (avg_rps / 10.0 / 25.0).max(gb_per_hour).max(0.4);
    vec![
        p.hourly(
            Layer::Edge,
            "alb",
            "Application Load Balancer",
            1.0,
            keys::ALB_HOUR,
        ),
        p.hourly(
            Layer::Edge,
            "alb",
            "Load balancer capacity units",
            lcu,
            keys::ALB_LCU_HOUR,
        ),
    ]
}

/// API Gateway requests.
pub fn apigw_line(p: &Pricer<'_>, avg_rps: f64, rest: bool) -> CostLine {
    let (key, item) = if rest {
        (
            keys::APIGW_REST_REQUESTS,
            "API Gateway REST API requests (M)",
        )
    } else {
        (
            keys::APIGW_HTTP_REQUESTS,
            "API Gateway HTTP API requests (M)",
        )
    };
    p.usage(
        Layer::Platform,
        "api-gateway",
        item,
        avg_rps * SECONDS_PER_MONTH / 1e6,
        key,
    )
}

/// Restore time of a single-AZ database from snapshot + log replay, in minutes.
pub fn single_az_restore_minutes(size_gb: f64) -> f64 {
    // New instance (~15 min) + snapshot hydration/log replay (~1 min per 4 GB, rough).
    15.0 + size_gb / 4.0
}

/// Smallest class in `classes` whose index is at least `tier`.
pub fn pick_class(classes: &[&'static str], tier: usize) -> &'static str {
    classes[tier.min(classes.len() - 1)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::{Exposure, Traffic};

    fn workload(rps: f64, peak: f64, shape: TrafficShape) -> Workload {
        Workload {
            name: "api".into(),
            kind: WorkloadKind::ContainerService,
            cpu: Some(0.5),
            memory_mb: None,
            exposure: Exposure::Public,
            traffic: Traffic {
                shape,
                rps,
                peak_rps: Some(peak),
            },
            internet_egress: true,
            max_duration_seconds: None,
            port: None,
        }
    }

    #[test]
    fn memory_is_normalised_to_fargate_sizes() {
        let mut w = workload(1.0, 1.0, TrafficShape::Steady);
        w.memory_mb = Some(256);
        assert_eq!(task_size(&w), (0.5, 1024));
    }

    #[test]
    fn spiky_average_is_close_to_baseline() {
        let p = Policy::default();
        let w = workload(2.0, 100.0, TrafficShape::Spiky);
        let avg = average_rps(&w, &p);
        assert!(avg > 2.0 && avg < 6.0, "{avg}");
    }

    #[test]
    fn restore_time_grows_with_size() {
        assert!(single_az_restore_minutes(400.0) > single_az_restore_minutes(20.0));
    }
}
