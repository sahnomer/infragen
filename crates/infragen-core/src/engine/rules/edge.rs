//! Edge rule: load balancer / API front door, WAF and CloudFront.

use super::{list, per_month};
use crate::engine::Context;
use crate::engine::architecture::{Architecture, ComputePlatform, EdgePlan, Ingress};
use crate::engine::decision::{Decision, Input};
use crate::engine::registry::Rule;
use crate::engine::sizing::{SECONDS_PER_MONTH, alb_lines, average_rps};
use crate::layer::Layer;
use crate::pricing::{CostLine, keys, total};
use crate::spec::{Availability, Compliance, Exposure, WorkloadKind};

/// Managed rule groups + a rate-based rule.
const WAF_RULES: f64 = 5.0;

#[derive(Debug)]
pub struct Edge;

impl Rule for Edge {
    fn id(&self) -> &'static str {
        "edge"
    }
    fn title(&self) -> &'static str {
        "Edge and ingress"
    }
    fn question(&self) -> &'static str {
        "How does traffic enter the system, and what protects the entry point?"
    }
    fn options(&self) -> &'static [&'static str] {
        &[
            "none",
            "alb",
            "alb-waf",
            "internal-alb",
            "cloudfront",
            "cloudfront-waf",
            "cloudfront-alb",
            "cloudfront-alb-waf",
            "api-gateway-http",
            "api-gateway-rest-waf",
            "cloudfront-api-gateway-http",
            "cloudfront-api-gateway-rest-waf",
        ]
    }
    fn reads(&self) -> &'static [Input] {
        &[
            Input::Exposure,
            Input::WorkloadType,
            Input::Compliance,
            Input::Availability,
            Input::TrafficRps,
        ]
    }
    fn depends_on(&self) -> &'static [&'static str] {
        &["compute-platform"]
    }

    fn decide(&self, ctx: &Context<'_>, arch: &mut Architecture) -> Decision {
        let req = ctx.req;
        let p = ctx.prices;
        let public_http: Vec<&str> = req
            .http_workloads()
            .filter(|w| w.exposure == Exposure::Public)
            .map(|w| w.name.as_str())
            .collect();
        let static_sites: Vec<String> = req
            .workloads
            .iter()
            .filter(|w| w.kind == WorkloadKind::StaticSite)
            .map(|w| w.name.clone())
            .collect();
        let has_http = req.http_workloads().next().is_some();
        let internet_facing = !public_http.is_empty();
        let waf_for_compliance = internet_facing && req.compliance.any();
        let waf_for_availability = internet_facing && req.availability >= Availability::P9995;
        let waf = waf_for_compliance || waf_for_availability;
        let lambda = arch.compute() == ComputePlatform::Lambda;
        let ingress = if !has_http {
            Ingress::None
        } else if lambda {
            if waf {
                Ingress::ApiGatewayRest
            } else {
                Ingress::ApiGatewayHttp
            }
        } else {
            Ingress::Alb
        };
        arch.edge = EdgePlan {
            ingress: Some(ingress),
            internet_facing,
            waf,
            cloudfront: !static_sites.is_empty(),
            static_sites: static_sites.clone(),
        };

        // The front door carries public traffic (or internal traffic when nothing is public);
        // service-to-service calls stay on the platform's own networking.
        let avg_rps: f64 = req
            .http_workloads()
            .filter(|w| !internet_facing || w.exposure == Exposure::Public)
            .map(|w| average_rps(w, ctx.policy))
            .sum();
        let requests_m = avg_rps * SECONDS_PER_MONTH / 1e6;
        let waf_lines = vec![
            p.usage(Layer::Edge, "waf", "WAF web ACL", 1.0, keys::WAF_ACL_MONTH),
            p.usage(
                Layer::Edge,
                "waf",
                "WAF rules (managed groups + rate limit)",
                WAF_RULES,
                keys::WAF_RULE_MONTH,
            ),
            p.usage(
                Layer::Edge,
                "waf",
                "WAF requests (M)",
                requests_m,
                keys::WAF_REQUESTS,
            ),
        ];
        let waf_cost = total(&waf_lines);
        let mut lines: Vec<CostLine> = Vec::new();
        if ingress == Ingress::Alb {
            lines.extend(alb_lines(&p, avg_rps, ctx.policy));
        }
        if waf {
            lines.extend(waf_lines);
        }
        if arch.edge.cloudfront {
            lines.push(p.usage(
                Layer::Edge,
                "cloudfront",
                "CloudFront data transfer (GB)",
                50.0 * req.traffic_scale,
                keys::CLOUDFRONT_GB,
            ));
            lines.push(p.usage(
                Layer::Edge,
                "cloudfront",
                "CloudFront HTTPS requests (10k)",
                500.0 * req.traffic_scale,
                keys::CLOUDFRONT_REQUESTS,
            ));
        }

        let slug = arch.edge.slug();
        let mut d = Decision::new(self.id(), self.title()).costs(lines);
        let summary = match ingress {
            Ingress::Alb if internet_facing => {
                "Internet-facing ALB (TLS 1.3 policy, HTTP->HTTPS redirect, access logs)"
            }
            Ingress::Alb => "Internal ALB reachable only from inside the VPC",
            Ingress::ApiGatewayHttp => "API Gateway HTTP API in front of Lambda",
            Ingress::ApiGatewayRest => "API Gateway REST API in front of Lambda (WAF-capable)",
            Ingress::None => "No API entry point",
        };
        d = d.choose(
            slug.clone(),
            if waf {
                format!("{summary}, protected by AWS WAF")
            } else {
                summary.to_owned()
            },
        );

        if internet_facing {
            d = d.driver(
                Input::Exposure,
                format!("public: {}", list(&public_http)),
                "these workloads take traffic from the internet",
            );
        } else if has_http {
            d = d.driver(
                Input::Exposure,
                "internal",
                "no workload is public, so the entry point stays inside the VPC",
            );
        }
        if !static_sites.is_empty() {
            d = d
                .driver(Input::WorkloadType, format!("static-site: {}", list(&static_sites)), "static assets are served from S3 through CloudFront with Origin Access Control")
                .because("Static sites live in a private S3 bucket served by CloudFront through Origin Access Control: the bucket is never public, and assets are cached at the edge.");
        }

        match ingress {
            Ingress::Alb => {
                d = d
                    .because("An Application Load Balancer terminates TLS (ELBSecurityPolicy-TLS13-1-2-2021-06), redirects HTTP to HTTPS, drops invalid header fields and writes access logs to an encrypted bucket. Targets are IP-mode target groups in private subnets; tasks never get public addresses.")
                    .reject("nlb", None, "layer 4 only: no path routing, no WAF, no HTTP health semantics")
                    .reject(
                        "cloudfront-in-front-of-api",
                        None,
                        "API responses are per-user and mostly uncacheable; CloudFront would add a hop and cost (consider it later for global latency or origin cloaking)",
                    );
            }
            Ingress::ApiGatewayHttp => {
                let alb_cost = total(&alb_lines(&p, avg_rps, ctx.policy));
                d = d
                    .because("API Gateway HTTP APIs are the cheapest managed front door for Lambda (per request, no hourly floor), with JWT authorizers, throttling and access logs built in.")
                    .reject("alb-to-lambda", Some(alb_cost), format!("an ALB has a fixed floor of ~{} that idle periods still pay for", per_month(alb_cost)))
                    .reject("api-gateway-rest", None, "3.5x the per-request price; only needed for WAF, usage plans or private APIs");
            }
            Ingress::ApiGatewayRest => {
                d = d.because("AWS WAF cannot be attached to HTTP APIs, so the API uses a REST API (regional endpoint) with the web ACL associated to its stage.");
            }
            Ingress::None => {}
        }

        if waf {
            if waf_for_compliance {
                let why = match req.compliance {
                    Compliance::Pci => {
                        "PCI DSS 6.4.2 requires an automated technical solution that detects and prevents web-based attacks in front of public-facing web applications"
                    }
                    _ => {
                        "the compliance profile expects layer-7 protection and request logging in front of public endpoints"
                    }
                };
                d = d.driver(Input::Compliance, req.compliance, why);
            }
            if waf_for_availability {
                d = d.driver(
                    Input::Availability,
                    req.availability,
                    "application-layer floods are an availability risk; rate-based rules shed them before they reach compute",
                );
            }
            d = d.because(format!(
                "AWS WAF runs the AWS managed rule groups (Common, KnownBadInputs, SQLi, Amazon IP reputation) plus a per-IP rate limit, logging to CloudWatch Logs (~{}).",
                per_month(waf_cost)
            ));
        } else if internet_facing {
            d = d.reject(
                format!("{slug}-waf"),
                Some(waf_cost),
                "no compliance or >=99.95% availability driver; Shield Standard already covers layer 3/4 floods. Add WAF when abuse shows up",
            );
        }
        d
    }
}
