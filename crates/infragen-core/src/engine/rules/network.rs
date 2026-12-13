//! Network rules: availability zones, NAT egress and VPC endpoints.

use super::{list, per_month};
use crate::engine::Context;
use crate::engine::architecture::{Architecture, ComputePlatform, KeyStrategy, NatStrategy};
use crate::engine::decision::{Decision, Input};
use crate::engine::registry::Rule;
use crate::layer::Layer;
use crate::pricing::{CostLine, keys};
use crate::spec::Availability;

/// How many AZs the VPC spans.
#[derive(Debug)]
pub struct AzLayout;

impl Rule for AzLayout {
    fn id(&self) -> &'static str {
        "az-layout"
    }
    fn title(&self) -> &'static str {
        "Availability zone layout"
    }
    fn question(&self) -> &'static str {
        "How many availability zones should the workload span?"
    }
    fn options(&self) -> &'static [&'static str] {
        &["1-az", "2-az", "3-az"]
    }
    fn reads(&self) -> &'static [Input] {
        &[Input::Availability, Input::Rpo, Input::AzPin, Input::Region]
    }

    fn decide(&self, ctx: &Context<'_>, arch: &mut Architecture) -> Decision {
        let req = ctx.req;
        let target = req.availability;
        let d = Decision::new(self.id(), self.title());
        let (n, d) = if let Some(pin) = req.az_pin {
            let d = d
                .choose(
                    format!("{pin}-az"),
                    format!("{pin} AZ(s), pinned by the {} environment", req.env),
                )
                .driver(
                    Input::AzPin,
                    pin,
                    "the environment pins its AZ count (cost control outside production)",
                )
                .because(format!(
                    "`environments.az_count` pins {} to {pin} AZ(s). Subnets are still created in two AZs because ALBs and RDS subnet groups require them; compute and NAT stay in the pinned AZ(s).",
                    req.env
                ));
            let d = if pin == 1 {
                d.risk("An AZ outage takes this environment down completely. Acceptable outside production only.")
            } else {
                d
            };
            (pin, d)
        } else if target >= ctx.policy.three_az_min_availability {
            let mut d = d
                .choose("3-az", format!("Three AZs for {target}"))
                .driver(
                    Input::Availability,
                    target,
                    "losing one of three AZs leaves two thirds of capacity, so each AZ needs 50% headroom instead of 100%",
                )
                .because(format!(
                    "{target} leaves ~{:.0} minutes of downtime a month. Spreading over three AZs means an AZ failure removes a third of capacity rather than half, and quorum-based services (Aurora storage, EKS etcd) are already built for three.",
                    target.downtime_minutes_per_month()
                ))
                .reject(
                    "2-az",
                    None,
                    "an AZ loss halves capacity; surviving that without errors needs 100% over-provisioning in each AZ",
                );
            if req.rpo_minutes == 0 {
                d = d.driver(
                    Input::Rpo,
                    "0 min",
                    "zero data loss relies on synchronous writes that survive an AZ loss; three AZs keep a quorum after one fails",
                );
            }
            (3, d)
        } else {
            let d = d
                .choose("2-az", format!("Two AZs for {target}"))
                .driver(
                    Input::Availability,
                    target,
                    "two AZs survive a zone failure and are the minimum for ALBs and RDS subnet groups",
                )
                .because(format!(
                    "{target} is met by surviving a single-AZ failure. Two AZs do that; a third adds another NAT/endpoint set and more cross-AZ traffic for little gain at this target."
                ))
                .reject(
                    "3-az",
                    None,
                    format!(
                        "a third AZ adds per-AZ costs (NAT, interface endpoints, task floor) for resilience beyond {target}"
                    ),
                );
            let d = if target > Availability::P995 {
                d.reject(
                    "1-az",
                    None,
                    "a zone outage would take everything down; single-AZ services are covered at 99.5% at best",
                )
            } else {
                d.reject(
                    "1-az",
                    None,
                    "saves little (subnets are free) while making every AZ incident a full outage",
                )
            };
            (2, d)
        };
        arch.az_count = n;
        d.note(format!("Region: {}", req.region))
    }
}

/// How private subnets reach the internet.
#[derive(Debug)]
pub struct NatEgress;

impl Rule for NatEgress {
    fn id(&self) -> &'static str {
        "nat-egress"
    }
    fn title(&self) -> &'static str {
        "NAT egress strategy"
    }
    fn question(&self) -> &'static str {
        "How should workloads in private subnets reach the internet?"
    }
    fn options(&self) -> &'static [&'static str] {
        &["none", "single", "per-az"]
    }
    fn reads(&self) -> &'static [Input] {
        &[
            Input::InternetEgress,
            Input::Availability,
            Input::Budget,
            Input::Compliance,
        ]
    }
    fn depends_on(&self) -> &'static [&'static str] {
        &["az-layout", "compute-platform"]
    }

    fn decide(&self, ctx: &Context<'_>, arch: &mut Architecture) -> Decision {
        let req = ctx.req;
        let p = ctx.prices;
        let target = req.availability;
        let az = arch.az_count.max(1);
        let egress: Vec<&str> = req
            .compute_workloads()
            .filter(|w| w.internet_egress)
            .map(|w| w.name.as_str())
            .collect();
        let services = req.compute_workloads().count().max(1) as f64;
        let gb = services * ctx.policy.nat_gb_per_service * req.traffic_scale.max(0.2);
        let nat_lines = |count: u8| -> Vec<CostLine> {
            vec![
                p.hourly(
                    Layer::Network,
                    "nat-gateway",
                    "NAT gateway hours",
                    f64::from(count),
                    keys::NAT_HOUR,
                ),
                p.usage(
                    Layer::Network,
                    "nat-gateway",
                    "NAT data processed (GB)",
                    gb,
                    keys::NAT_GB,
                ),
            ]
        };
        let nat_cost = |count: u8| nat_lines(count).iter().map(|l| l.monthly_usd).sum::<f64>();
        let tasks = arch
            .services
            .iter()
            .map(|s| f64::from(s.min))
            .sum::<f64>()
            .max(1.0);
        let public_ip_cost = tasks * p.unit(keys::PUBLIC_IPV4_HOUR) * p.hours();
        let d = Decision::new(self.id(), self.title());

        if egress.is_empty() {
            arch.nat = Some(NatStrategy::None);
            return d
                .choose("none", "No NAT gateway: nothing calls the internet")
                .driver(
                    Input::InternetEgress,
                    "false for every workload",
                    "no workload calls the public internet; AWS APIs are reached through VPC endpoints",
                )
                .because(
                    "No workload declares internet egress, so private subnets get no default route at all. AWS APIs (ECR, logs, secrets, KMS, SQS) are reached through VPC endpoints, which keeps traffic on the AWS network and removes an exfiltration path.",
                )
                .reject(
                    "single",
                    Some(nat_cost(1)),
                    "pays for egress nobody uses, and an open egress path is also a data exfiltration path",
                )
                .risk("Adding a third-party API later requires a NAT gateway (or a proxy) and a change to this decision.");
        }

        let threshold = if ctx.lean() {
            ctx.policy.per_az_nat_min_availability_lean
        } else {
            ctx.policy.per_az_nat_min_availability
        };
        let regulated_note = if req.compliance.is_regulated() {
            format!(
                " Not acceptable for {}: system components must not be directly reachable from the internet.",
                req.compliance
            )
        } else {
            String::new()
        };
        let d = d.driver(
            Input::InternetEgress,
            format!("true for {}", list(&egress)),
            "these workloads call third-party APIs, so private subnets need a route out",
        );
        let d = d
            .reject(
                "public-subnets-no-nat",
                Some(public_ip_cost),
                format!(
                    "tasks would run in public subnets with public IPv4 addresses (~{} for {tasks:.0} tasks) and be directly addressable; security groups still filter, but the private-subnet layer of defence is gone.{regulated_note}",
                    per_month(public_ip_cost)
                ),
            )
            .reject(
                "nat-instance",
                None,
                "a self-managed NAT instance (e.g. fck-nat) costs a few dollars, but you own patching, failover and a bandwidth ceiling",
            );

        if az > 1 && target >= threshold {
            arch.nat = Some(NatStrategy::PerAz);
            d.choose("per-az", format!("One NAT gateway in each of the {az} AZs"))
                .driver(
                    Input::Availability,
                    target,
                    "an AZ failure must not take egress away from the surviving AZs",
                )
                .because(format!(
                    "With a single NAT gateway, every AZ routes egress through one zone: if that zone fails, the healthy AZs lose access to third-party APIs too. At {target} (~{:.0} min of downtime a month) that shared dependency is not acceptable, so each AZ gets its own NAT gateway and route table. Same-AZ routing also avoids cross-AZ data charges.",
                    target.downtime_minutes_per_month()
                ))
                .costs(nat_lines(az))
                .reject(
                    "single",
                    Some(nat_cost(1)),
                    format!(
                        "saves {} but makes one AZ a single point of failure for egress from all AZs",
                        per_month(nat_cost(az) - nat_cost(1))
                    ),
                )
                .risk("NAT data processing ($0.045/GB) grows with traffic; keep S3/DynamoDB on gateway endpoints and watch BytesOutToDestination.")
        } else {
            arch.nat = Some(NatStrategy::Single);
            let mut d = d
                .choose("single", "One NAT gateway shared by all AZs")
                .driver(
                    Input::Availability,
                    target,
                    "tolerates losing egress during a rare AZ outage (inbound traffic keeps working)",
                )
                .because(format!(
                    "{target} tolerates the rare case where the NAT gateway's AZ fails and the other AZs temporarily lose internet egress; inbound requests and AWS APIs on gateway endpoints are unaffected. One NAT gateway instead of {az} saves {}.",
                    per_month(nat_cost(az) - nat_cost(1))
                ))
                .costs(nat_lines(1))
                .risk("If the NAT gateway's AZ fails, workloads in the other AZ lose internet egress until it recovers. Traffic from other AZs to the NAT also pays cross-AZ data transfer ($0.01/GB each way).");
            if az > 1 {
                d = d.reject(
                    "per-az",
                    Some(nat_cost(az)),
                    format!(
                        "{az} NAT gateways cost {} more for egress resilience {target} does not require",
                        per_month(nat_cost(az) - nat_cost(1))
                    ),
                );
            }
            if ctx.lean() && target >= ctx.policy.per_az_nat_min_availability {
                d = d.driver(
                    Input::Budget,
                    format!("${:.0}", req.budget_usd),
                    "the preferred design (one NAT per AZ) did not fit the budget; a shared NAT is the cheapest option that still meets the availability target",
                );
            }
            d
        }
    }
}

/// VPC endpoints.
#[derive(Debug)]
pub struct VpcEndpoints;

impl Rule for VpcEndpoints {
    fn id(&self) -> &'static str {
        "vpc-endpoints"
    }
    fn title(&self) -> &'static str {
        "VPC endpoints"
    }
    fn question(&self) -> &'static str {
        "Which AWS services should be reached through VPC endpoints?"
    }
    fn options(&self) -> &'static [&'static str] {
        &["gateway-only", "gateway-and-interface"]
    }
    fn reads(&self) -> &'static [Input] {
        &[Input::Compliance, Input::InternetEgress, Input::StoreEngine]
    }
    fn depends_on(&self) -> &'static [&'static str] {
        &[
            "az-layout",
            "compute-platform",
            "nat-egress",
            "async-jobs",
            "encryption",
            "observability",
        ]
    }

    fn decide(&self, ctx: &Context<'_>, arch: &mut Architecture) -> Decision {
        let req = ctx.req;
        let p = ctx.prices;
        let az = arch.az_count.max(1);
        arch.endpoints.gateway = vec!["s3".into(), "dynamodb".into()];

        let mut services: Vec<&str> = match arch.compute() {
            ComputePlatform::Lambda => vec!["sts", "secretsmanager", "ssm"],
            ComputePlatform::EcsFargate => {
                vec!["ecr.api", "ecr.dkr", "logs", "sts", "secretsmanager", "ssm"]
            }
            ComputePlatform::Eks => vec![
                "ecr.api",
                "ecr.dkr",
                "logs",
                "sts",
                "secretsmanager",
                "ssm",
                "ec2",
                "elasticloadbalancing",
                "eks",
                "eks-auth",
            ],
        };
        if arch.keys() == KeyStrategy::CustomerManaged {
            services.push("kms");
        }
        if !arch.queues.is_empty() {
            services.push("sqs");
        }
        if arch.observability.tracing {
            services.push("xray");
        }
        let n = services.len() as f64;
        let interface_lines = vec![
            p.hourly(
                Layer::Network,
                "vpc-endpoints",
                &format!(
                    "Interface endpoints ({} services x {az} AZs)",
                    services.len()
                ),
                n * f64::from(az),
                keys::VPCE_INTERFACE_HOUR,
            ),
            p.usage(
                Layer::Network,
                "vpc-endpoints",
                "Interface endpoint data (GB)",
                20.0,
                keys::VPCE_GB,
            ),
        ];
        let interface_cost: f64 = interface_lines.iter().map(|l| l.monthly_usd).sum();

        let no_nat = arch.nat() == NatStrategy::None;
        let regulated = req.compliance.is_regulated();
        let d = Decision::new(self.id(), self.title())
            .driver(
                Input::StoreEngine,
                "S3/DynamoDB access",
                "gateway endpoints for S3 and DynamoDB are free and keep that traffic (including ECR image layers) off the NAT path",
            )
            .note("Gateway endpoints: s3, dynamodb (free, route-table based).");

        if no_nat || regulated {
            arch.endpoints.interface = services.iter().map(|s| (*s).to_owned()).collect();
            let mut d = d
                .choose(
                    "gateway-and-interface",
                    format!("Gateway endpoints plus {} interface endpoints", services.len()),
                )
                .costs(interface_lines)
                .reject(
                    "gateway-only",
                    Some(0.0),
                    if no_nat {
                        "without a NAT gateway, tasks could not pull images, write logs or read secrets".to_owned()
                    } else {
                        "AWS API calls would leave through the NAT gateway onto public endpoints, outside the control of endpoint policies".to_owned()
                    },
                )
                .note(format!("Interface endpoints: {}.", services.join(", ")));
            if no_nat {
                d = d.driver(
                    Input::InternetEgress,
                    "no workload needs the internet",
                    "with no NAT gateway, every AWS API the platform calls needs a private endpoint",
                );
            }
            if regulated {
                d = d.driver(
                    Input::Compliance,
                    req.compliance,
                    "AWS API traffic (image pulls, secrets, KMS, logs) stays on the AWS network and can be restricted with endpoint policies",
                );
            }
            d.because(format!(
                "Interface endpoints place an ENI for each AWS service in every AZ ({} services x {az} AZs = {}). {}",
                services.len(),
                per_month(interface_cost),
                if regulated {
                    "For a regulated workload that keeps calls to AWS APIs off the internet path, lets endpoint policies restrict which accounts and resources can be reached, and leaves an audit trail per endpoint."
                } else {
                    "Without a NAT gateway they are the only way to reach ECR, CloudWatch Logs, Secrets Manager and STS."
                }
            ))
        } else {
            d.choose("gateway-only", "Free S3 and DynamoDB gateway endpoints; other AWS APIs through NAT")
                .driver(
                    Input::InternetEgress,
                    "NAT present",
                    "the NAT gateway already reaches AWS APIs; interface endpoints would only buy isolation that is not required",
                )
                .because(format!(
                    "S3 and DynamoDB gateway endpoints cost nothing and keep the bulk of AWS traffic (including ECR image layers, which are served from S3) off the NAT gateway's $0.045/GB processing fee. Interface endpoints for the other {} services would cost {} and are not required: there is no compliance driver to keep AWS API calls off the NAT path.",
                    services.len(),
                    per_month(interface_cost)
                ))
                .reject(
                    "gateway-and-interface",
                    Some(interface_cost),
                    format!(
                        "{} interface endpoints x {az} AZs cost {} for isolation the requirements do not ask for",
                        services.len(),
                        per_month(interface_cost)
                    ),
                )
        }
    }
}
