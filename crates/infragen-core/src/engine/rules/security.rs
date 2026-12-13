//! Security rules: key management and the account security baseline.

use super::per_month;
use crate::engine::Context;
use crate::engine::architecture::{Architecture, KeyStrategy, SecurityTier};
use crate::engine::decision::{Decision, Input};
use crate::engine::registry::Rule;
use crate::layer::Layer;
use crate::pricing::{CostLine, keys, total};
use crate::spec::{AccountStrategy, Compliance};

/// CMK purposes when customer-managed keys are used. One key per data domain keeps key
/// policies (and blast radius) small.
const CMK_PURPOSES: [&str; 3] = ["data", "logs", "backup"];

#[derive(Debug)]
pub struct Encryption;

impl Rule for Encryption {
    fn id(&self) -> &'static str {
        "encryption"
    }
    fn title(&self) -> &'static str {
        "Encryption keys"
    }
    fn question(&self) -> &'static str {
        "Who owns the keys that encrypt data at rest: AWS-managed keys or customer-managed KMS keys?"
    }
    fn options(&self) -> &'static [&'static str] {
        &["aws-managed", "cmk"]
    }
    fn reads(&self) -> &'static [Input] {
        &[Input::Compliance, Input::Accounts]
    }

    fn decide(&self, ctx: &Context<'_>, arch: &mut Architecture) -> Decision {
        let req = ctx.req;
        let p = ctx.prices;
        let cmk_lines: Vec<CostLine> = vec![
            p.usage(
                Layer::SecurityBaseline,
                "kms",
                &format!("Customer-managed keys ({})", CMK_PURPOSES.join(", ")),
                CMK_PURPOSES.len() as f64,
                keys::KMS_KEY_MONTH,
            ),
            p.usage(
                Layer::SecurityBaseline,
                "kms",
                "KMS requests (10k), with S3 bucket keys",
                100.0,
                keys::KMS_REQUESTS,
            ),
        ];
        let cmk_cost = total(&cmk_lines);
        let d = Decision::new(self.id(), self.title())
            .note("Everything is encrypted at rest either way: RDS/Aurora, EBS, S3 (SSE), SQS, CloudWatch Logs, Secrets Manager, backups. TLS is enforced in transit.");
        if req.compliance.is_regulated() {
            arch.keys = Some(KeyStrategy::CustomerManaged);
            arch.cmk_purposes = CMK_PURPOSES.iter().map(|s| (*s).to_owned()).collect();
            let mut d = d
                .choose("cmk", format!("Customer-managed KMS keys per data domain ({})", CMK_PURPOSES.join(", ")))
                .driver(
                    Input::Compliance,
                    req.compliance,
                    match req.compliance {
                        Compliance::Pci => "PCI DSS 3.6/3.7 require documented key management with separation of key custodians from key users",
                        _ => "regulated data needs key policies you control, an audit trail of every decrypt, and the ability to crypto-shred",
                    },
                )
                .because("One CMK per data domain (data stores, logs, backups) with automatic yearly rotation. Key policies separate key administrators from key users, every decrypt is logged in CloudTrail, and disabling a key renders its data unreadable (crypto-shredding).")
                .costs(cmk_lines)
                .reject(
                    "aws-managed",
                    Some(0.0),
                    "AWS managed keys cannot have custom key policies, cannot be shared across accounts (e.g. a backup vault account), and cannot be disabled to crypto-shred",
                )
                .risk("Deleting or disabling a key makes its data unrecoverable: keys get a 30-day deletion window and Terraform prevent_destroy.");
            if req.accounts == AccountStrategy::Multi {
                d = d.driver(
                    Input::Accounts,
                    "multi",
                    "cross-account backup copies require customer-managed keys",
                );
            }
            d
        } else {
            arch.keys = Some(KeyStrategy::AwsManaged);
            d.choose("aws-managed", "AWS managed keys (aws/rds, aws/s3, ...)")
                .driver(
                    Input::Compliance,
                    req.compliance,
                    "encryption at rest is required, key ownership is not; AWS managed keys are free and rotate automatically",
                )
                .because(format!(
                    "With compliance profile `{}`, the requirement is that data is encrypted at rest, not who controls the key. AWS managed keys do that at no cost and with no key policy to maintain.",
                    req.compliance
                ))
                .reject(
                    "cmk",
                    Some(cmk_cost),
                    format!(
                        "~{} plus key policies to own; buys separation of duties and crypto-shredding the requirements do not ask for",
                        per_month(cmk_cost)
                    ),
                )
        }
    }
}

#[derive(Debug)]
pub struct SecurityBaseline;

impl Rule for SecurityBaseline {
    fn id(&self) -> &'static str {
        "security-baseline"
    }
    fn title(&self) -> &'static str {
        "Account security baseline"
    }
    fn question(&self) -> &'static str {
        "Which account-level detective and preventive controls should be enabled?"
    }
    fn options(&self) -> &'static [&'static str] {
        &["foundational", "standard", "compliance"]
    }
    fn reads(&self) -> &'static [Input] {
        &[
            Input::Compliance,
            Input::Budget,
            Input::Accounts,
            Input::Environments,
        ]
    }
    fn depends_on(&self) -> &'static [&'static str] {
        &["encryption"]
    }

    fn decide(&self, ctx: &Context<'_>, arch: &mut Architecture) -> Decision {
        let req = ctx.req;
        let p = ctx.prices;
        let pol = ctx.policy;
        let owns = req.accounts == AccountStrategy::Multi || req.primary;
        let tier = if req.compliance.any() {
            SecurityTier::Compliance
        } else if ctx.lean() {
            SecurityTier::Foundational
        } else {
            SecurityTier::Standard
        };
        let standards: Vec<String> = match req.compliance {
            Compliance::Pci => vec![
                "pci-dss-v4.0.1".into(),
                "aws-foundational-security-best-practices".into(),
            ],
            Compliance::Soc2 | Compliance::HipaaLike => vec![
                "aws-foundational-security-best-practices".into(),
                "cis-aws-foundations-benchmark-v3.0.0".into(),
            ],
            Compliance::None => vec![],
        };
        let sec = &mut arch.security;
        sec.tier = tier;
        sec.manage_account_controls = owns;
        sec.guardduty = tier != SecurityTier::Foundational;
        sec.config = tier == SecurityTier::Compliance;
        sec.security_hub = tier == SecurityTier::Compliance;
        sec.standards = standards.clone();

        let trail = p.usage(
            Layer::SecurityBaseline,
            "cloudtrail",
            "CloudTrail logs in S3 (GB)",
            2.0,
            keys::CLOUDTRAIL_S3_GB_MONTH,
        );
        let guardduty = vec![
            p.usage(
                Layer::SecurityBaseline,
                "guardduty",
                "GuardDuty CloudTrail events (M)",
                pol.cloudtrail_million_events_per_month,
                keys::GUARDDUTY_EVENTS,
            ),
            p.usage(
                Layer::SecurityBaseline,
                "guardduty",
                "GuardDuty VPC flow/DNS logs (GB)",
                pol.flow_dns_gb_per_month,
                keys::GUARDDUTY_FLOW_GB,
            ),
        ];
        let config = vec![
            p.usage(
                Layer::SecurityBaseline,
                "config",
                "AWS Config configuration items",
                pol.config_items_per_month,
                keys::CONFIG_ITEM,
            ),
            p.usage(
                Layer::SecurityBaseline,
                "config",
                "AWS Config rule evaluations",
                pol.config_evaluations_per_month,
                keys::CONFIG_EVALUATION,
            ),
            p.usage(
                Layer::SecurityBaseline,
                "security-hub",
                "Security Hub checks",
                pol.securityhub_checks_per_month,
                keys::SECURITYHUB_CHECK,
            ),
        ];
        let gd_cost = total(&guardduty);
        let cfg_cost = total(&config);

        let d = Decision::new(self.id(), self.title());
        if !owns {
            return d
                .choose(tier.slug(), format!("{tier} controls, managed once by {}", req.primary_env))
                .driver(
                    Input::Accounts,
                    "single",
                    format!("account-wide services (one GuardDuty detector and Config recorder per account and region) are owned by the {} environment's layer", req.primary_env),
                )
                .driver(Input::Environments, &req.primary_env, "the primary environment owns account-level controls")
                .because("All environments share one AWS account, so CloudTrail, GuardDuty, Config and Security Hub are enabled once (in the primary environment). This layer only creates environment-scoped keys.")
                .minor();
        }

        let mut lines = vec![trail];
        let mut d = d.because("Always on: a multi-region CloudTrail trail with log file validation into an encrypted, versioned bucket; IAM Access Analyzer; S3 Block Public Access at account level; EBS encryption by default.");
        match tier {
            SecurityTier::Compliance => {
                lines.extend(guardduty);
                lines.extend(config);
                d = d
                    .choose("compliance", format!("CloudTrail, GuardDuty, AWS Config and Security Hub ({})", standards.join(", ")))
                    .driver(
                        Input::Compliance,
                        req.compliance,
                        "audits need continuous configuration history, threat detection and control evidence",
                    )
                    .because(format!(
                        "For `{}` the account records every configuration change (AWS Config), detects threats (GuardDuty) and scores controls continuously (Security Hub with {}). That is the evidence an auditor asks for, produced automatically.",
                        req.compliance,
                        standards.join(" and ")
                    ));
            }
            SecurityTier::Standard => {
                lines.extend(guardduty);
                d = d
                    .choose("standard", "CloudTrail, Access Analyzer and GuardDuty")
                    .driver(
                        Input::Compliance,
                        "none",
                        "no audit evidence required, so Config/Security Hub are left out; GuardDuty stays as cheap threat detection",
                    )
                    .because(format!(
                        "GuardDuty (~{}) detects leaked credentials, crypto-mining and unusual API calls, the incidents that hurt small teams most. Config and Security Hub (~{}) mainly produce audit evidence, which nobody is asking for yet.",
                        per_month(gd_cost),
                        per_month(cfg_cost)
                    ))
                    .reject("compliance", Some(gd_cost + cfg_cost + total(&lines[..1])), "AWS Config and Security Hub produce audit evidence the requirements do not ask for")
                    .reject("foundational", Some(total(&lines[..1])), format!("saves ~{} but loses detection of compromised credentials", per_month(gd_cost)));
            }
            SecurityTier::Foundational => {
                d = d
                    .choose("foundational", "CloudTrail, Access Analyzer, account-level guardrails")
                    .driver(
                        Input::Budget,
                        format!("${:.0}", req.budget_usd),
                        format!("GuardDuty (~{}) did not fit the budget after NFR-driven costs", per_month(gd_cost)),
                    )
                    .reject("standard", Some(gd_cost + total(&lines)), "GuardDuty does not fit the budget")
                    .risk("No managed threat detection: compromised credentials are only visible in CloudTrail. Enable GuardDuty as soon as the budget allows.");
            }
        }
        d.costs(lines)
    }
}
