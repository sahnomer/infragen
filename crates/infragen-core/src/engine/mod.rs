//! The decision engine.
//!
//! For each environment the engine runs every registered [`Rule`] in dependency order. Rules
//! read the environment's effective requirements, write their part of the [`Architecture`]
//! and return a [`Decision`] record. Then the engine checks the budget:
//!
//! 1. **Preferred posture**: what an architect would recommend with a comfortable budget.
//! 2. **Lean posture** (only if (1) is over budget): every discretionary extra is dropped,
//!    but no NFR is weakened.
//! 3. **Infeasible** (only if (2) is still over budget): the budget cannot pay for the NFRs.
//!    The engine re-plans with relaxed requirements and proposes concrete options (each with
//!    its cost) instead of silently violating either the budget or the NFRs.

pub mod architecture;
pub mod availability;
pub mod decision;
pub mod policy;
pub mod registry;
pub mod rules;
pub mod sizing;

use std::collections::BTreeMap;

use serde::Serialize;

use crate::pricing::{CostLine, PriceInfo, PriceTable, Pricer};
use crate::spec::{Availability, EnvRequirements, InfraSpec};

pub use architecture::Architecture;
pub use availability::{AvailabilityEstimate, AvailabilityStatus};
pub use decision::{Alternative, Decision, DecisionLink, Driver, Input};
pub use policy::Policy;
pub use registry::{Parity, RegistryError, Rule, RuleRegistry};

/// How hard the engine is squeezing for cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Posture {
    Preferred,
    Lean,
}

/// What a rule sees while deciding.
#[derive(Debug)]
pub struct Context<'a> {
    pub req: &'a EnvRequirements,
    pub prices: Pricer<'a>,
    pub policy: &'a Policy,
    pub posture: Posture,
    decided: &'a BTreeMap<&'static str, String>,
    pinned: Option<&'a BTreeMap<&'static str, String>>,
}

impl Context<'_> {
    /// Option chosen by an earlier rule in this environment.
    pub fn chosen(&self, id: &str) -> Option<&str> {
        self.decided.get(id).map(String::as_str)
    }

    /// Option the primary environment chose, for [`Parity::Pinned`] rules in other
    /// environments. `None` in the primary environment itself.
    pub fn pinned(&self, id: &str) -> Option<&str> {
        self.pinned.and_then(|p| p.get(id)).map(String::as_str)
    }

    pub fn lean(&self) -> bool {
        self.posture == Posture::Lean
    }
}

#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    #[error(transparent)]
    Registry(#[from] RegistryError),
    #[error("rule `{rule}` cited `{input}` as a driver but does not declare it in reads()")]
    UndeclaredInput { rule: String, input: Input },
    #[error("rule `{rule}` returned a decision with id `{got}`")]
    WrongId { rule: String, got: String },
    #[error("rule `{rule}` returned an option `{option}` it does not declare")]
    UnknownOption { rule: String, option: String },
    #[error("no remediation option `{0}` in this plan")]
    UnknownRemediation(String),
}

/// A requirement change proposed to make the design affordable.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "field", rename_all = "snake_case")]
pub enum Change {
    Availability {
        from: Availability,
        to: Availability,
    },
    RpoMinutes {
        from: u32,
        to: u32,
    },
    RtoMinutes {
        from: u32,
        to: u32,
    },
    DropRegionalDr,
    Budget {
        from: f64,
        to: f64,
    },
}

impl Change {
    fn slug(&self) -> String {
        match self {
            Self::Availability { to, .. } => format!("availability-{}", to.percent()),
            Self::RpoMinutes { to, .. } => format!("rpo-{to}m"),
            Self::RtoMinutes { to, .. } => format!("rto-{to}m"),
            Self::DropRegionalDr => "drop-regional-dr".to_owned(),
            Self::Budget { to, .. } => format!("raise-budget-to-{to:.0}"),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Availability { from, to } => format!("availability {from} -> {to}"),
            Self::RpoMinutes { from, to } => format!("RPO {from} min -> {to} min"),
            Self::RtoMinutes { from, to } => format!("RTO {from} min -> {to} min"),
            Self::DropRegionalDr => {
                "drop the regional DR objective (restore from backups instead)".to_owned()
            }
            Self::Budget { from, to } => format!("budget ${from:.0} -> ${to:.0} per month"),
        }
    }

    fn apply(&self, req: &mut EnvRequirements) {
        match *self {
            Self::Availability { to, .. } => req.availability = to,
            Self::RpoMinutes { to, .. } => req.rpo_minutes = to,
            Self::RtoMinutes { to, .. } => req.rto_minutes = to,
            Self::DropRegionalDr => req.regional_dr = None,
            Self::Budget { to, .. } => req.budget_usd = to,
        }
    }

    /// Applies the change to the spec: top-level fields for the primary environment,
    /// overrides for the others.
    pub fn apply_to_spec(&self, spec: &mut InfraSpec, env: &str) {
        let primary = spec.primary_env().name == env;
        let Some(e) = spec.environments.iter_mut().find(|e| e.name == env) else {
            return;
        };
        match *self {
            Self::Availability { to, .. } if primary => {
                spec.nfr.availability = to;
                e.availability = None;
            }
            Self::Availability { to, .. } => e.availability = Some(to),
            Self::RpoMinutes { to, .. } if primary => {
                spec.nfr.rpo_minutes = to;
                e.rpo_minutes = None;
            }
            Self::RpoMinutes { to, .. } => e.rpo_minutes = Some(to),
            Self::RtoMinutes { to, .. } if primary => {
                spec.nfr.rto_minutes = to;
                e.rto_minutes = None;
            }
            Self::RtoMinutes { to, .. } => e.rto_minutes = Some(to),
            Self::DropRegionalDr => spec.nfr.regional_dr = None,
            Self::Budget { to, .. } if primary => {
                spec.budget.monthly_usd = to;
                e.monthly_budget_usd = None;
            }
            Self::Budget { to, .. } => e.monthly_budget_usd = Some(to),
        }
    }
}

/// One way out of an infeasible plan.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RemediationOption {
    /// Stable id for `--accept-option`.
    pub id: String,
    pub changes: Vec<Change>,
    pub monthly_usd: f64,
    pub fits_budget: bool,
    /// What the relaxed design looks like, in decision terms.
    pub outcome: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum Feasibility {
    Feasible {
        budget_usd: f64,
        monthly_usd: f64,
        posture: Posture,
    },
    /// The cheapest design that meets every NFR is over budget.
    Infeasible {
        budget_usd: f64,
        minimum_compliant_usd: f64,
        shortfall_usd: f64,
        reasons: Vec<String>,
        options: Vec<RemediationOption>,
    },
}

impl Feasibility {
    pub fn is_feasible(&self) -> bool {
        matches!(self, Self::Feasible { .. })
    }

    /// Remediation options (empty when feasible).
    pub fn options(&self) -> &[RemediationOption] {
        match self {
            Self::Feasible { .. } => &[],
            Self::Infeasible { options, .. } => options,
        }
    }
}

/// The plan for one environment.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EnvPlan {
    pub env: String,
    pub primary: bool,
    pub requirements: EnvRequirements,
    pub posture: Posture,
    pub decisions: Vec<Decision>,
    pub architecture: Architecture,
    pub cost: Vec<CostLine>,
    pub monthly_usd: f64,
    pub feasibility: Feasibility,
    pub availability: AvailabilityEstimate,
    pub warnings: Vec<String>,
}

impl EnvPlan {
    pub fn decision(&self, id: &str) -> Option<&Decision> {
        self.decisions.iter().find(|d| d.id == id)
    }
}

/// A remediation option the user accepted (recorded in the ADRs).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AcceptedOption {
    pub env: String,
    pub option: RemediationOption,
}

/// The full plan: one [`EnvPlan`] per environment, primary first.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Plan {
    pub project: String,
    pub request: Option<String>,
    pub primary_env: String,
    pub prices: PriceInfo,
    pub environments: Vec<EnvPlan>,
    pub accepted: Vec<AcceptedOption>,
}

impl Plan {
    pub fn primary(&self) -> &EnvPlan {
        self.environments
            .iter()
            .find(|e| e.primary)
            .expect("plans always contain the primary environment")
    }

    pub fn env(&self, name: &str) -> Option<&EnvPlan> {
        self.environments.iter().find(|e| e.env == name)
    }

    pub fn is_feasible(&self) -> bool {
        self.environments
            .iter()
            .all(|e| e.feasibility.is_feasible())
    }

    /// Finds a remediation option by id (in the given environment, or any).
    pub fn find_option(
        &self,
        id: &str,
        env: Option<&str>,
    ) -> Option<(&EnvPlan, &RemediationOption)> {
        self.environments
            .iter()
            .filter(|e| env.is_none_or(|n| n == e.env))
            .find_map(|e| match &e.feasibility {
                Feasibility::Infeasible { options, .. } => {
                    options.iter().find(|o| o.id == id).map(|o| (e, o))
                }
                Feasibility::Feasible { .. } => None,
            })
    }
}

/// Result of running every rule once.
#[derive(Debug, Clone)]
struct Run {
    decisions: Vec<Decision>,
    architecture: Architecture,
    total: f64,
}

/// The decision engine: a rule registry, a price table and a policy.
#[derive(Debug)]
pub struct Engine {
    registry: RuleRegistry,
    prices: PriceTable,
    policy: Policy,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new(PriceTable::embedded(), Policy::default())
    }
}

impl Engine {
    /// The standard rule set with the given prices and policy.
    pub fn new(prices: PriceTable, policy: Policy) -> Self {
        Self::with_registry(rules::standard(), prices, policy)
    }

    pub fn with_registry(registry: RuleRegistry, prices: PriceTable, policy: Policy) -> Self {
        Self {
            registry,
            prices,
            policy,
        }
    }

    pub fn registry(&self) -> &RuleRegistry {
        &self.registry
    }

    pub fn prices(&self) -> &PriceTable {
        &self.prices
    }

    pub fn policy(&self) -> &Policy {
        &self.policy
    }

    /// Plans every environment: the primary first, then the others with pinned decisions
    /// inherited from it.
    pub fn plan(&self, spec: &InfraSpec) -> Result<Plan, EngineError> {
        let mut reqs = spec.requirements();
        reqs.sort_by_key(|r| !r.primary);
        let mut envs = Vec::with_capacity(reqs.len());
        let mut pins: Option<BTreeMap<&'static str, String>> = None;
        for req in reqs {
            let env = self.plan_env(req, pins.as_ref())?;
            if env.primary {
                pins = Some(self.pins_from(&env));
            }
            envs.push(env);
        }
        // Report in declaration order.
        let order: Vec<&str> = spec.environments.iter().map(|e| e.name.as_str()).collect();
        envs.sort_by_key(|e| order.iter().position(|n| *n == e.env));
        Ok(Plan {
            project: spec.project.clone(),
            request: spec.request.clone(),
            primary_env: spec.primary_env().name.clone(),
            prices: self.prices.info(),
            environments: envs,
            accepted: Vec::new(),
        })
    }

    /// Applies a remediation option to the spec and re-plans.
    pub fn accept(
        &self,
        spec: &InfraSpec,
        plan: &Plan,
        option_id: &str,
    ) -> Result<(InfraSpec, Plan), EngineError> {
        let (env, option) = plan
            .find_option(option_id, None)
            .ok_or_else(|| EngineError::UnknownRemediation(option_id.to_owned()))?;
        let mut relaxed = spec.clone();
        for change in &option.changes {
            change.apply_to_spec(&mut relaxed, &env.env);
        }
        let mut replanned = self.plan(&relaxed)?;
        replanned.accepted = plan.accepted.clone();
        replanned.accepted.push(AcceptedOption {
            env: env.env.clone(),
            option: option.clone(),
        });
        Ok((relaxed, replanned))
    }

    /// The primary environment's choices. [`Parity::Pinned`] rules must follow them;
    /// per-environment rules may consult them (e.g. to keep the same engine family).
    fn pins_from(&self, env: &EnvPlan) -> BTreeMap<&'static str, String> {
        env.decisions
            .iter()
            .map(|d| (d.id, d.chosen.clone()))
            .collect()
    }

    fn plan_env(
        &self,
        req: EnvRequirements,
        pins: Option<&BTreeMap<&'static str, String>>,
    ) -> Result<EnvPlan, EngineError> {
        let preferred = self.run(&req, Posture::Preferred, pins)?;
        let (run, posture, feasibility) = if preferred.total <= req.budget_usd {
            let f = Feasibility::Feasible {
                budget_usd: req.budget_usd,
                monthly_usd: preferred.total,
                posture: Posture::Preferred,
            };
            (preferred, Posture::Preferred, f)
        } else {
            let lean = self.run(&req, Posture::Lean, pins)?;
            if lean.total <= req.budget_usd {
                let f = Feasibility::Feasible {
                    budget_usd: req.budget_usd,
                    monthly_usd: lean.total,
                    posture: Posture::Lean,
                };
                (lean, Posture::Lean, f)
            } else {
                let options = self.remediations(&req, pins, &lean)?;
                let f = Feasibility::Infeasible {
                    budget_usd: req.budget_usd,
                    minimum_compliant_usd: lean.total,
                    shortfall_usd: lean.total - req.budget_usd,
                    reasons: infeasibility_reasons(&lean),
                    options,
                };
                (lean, Posture::Lean, f)
            }
        };
        let mut warnings = Vec::new();
        if !self.prices.multiplier(&req.region).1 {
            warnings.push(format!(
                "region {} is not in the price table; costs use the default multiplier {}",
                req.region, self.prices.default_region_multiplier
            ));
        }
        let availability = availability::estimate(&run.architecture, req.availability);
        match availability.status {
            AvailabilityStatus::Met => {}
            AvailabilityStatus::Tight => warnings.push(format!(
                "every component meets {} on its own, but the SLA product of the request path is {:.3}%: no headroom",
                req.availability, availability.composite_pct
            )),
            AvailabilityStatus::Unmet => warnings.push(format!(
                "a request-path component is below {} (weakest: {})",
                req.availability,
                availability
                    .weakest()
                    .map(|c| format!("{} at {}%", c.name, c.sla_pct))
                    .unwrap_or_default()
            )),
        }
        let cost: Vec<CostLine> = run.decisions.iter().flat_map(|d| d.cost.clone()).collect();
        Ok(EnvPlan {
            env: req.env.clone(),
            primary: req.primary,
            posture,
            monthly_usd: run.total,
            decisions: run.decisions,
            architecture: run.architecture,
            cost,
            feasibility,
            availability,
            warnings,
            requirements: req,
        })
    }

    fn run(
        &self,
        req: &EnvRequirements,
        posture: Posture,
        pins: Option<&BTreeMap<&'static str, String>>,
    ) -> Result<Run, EngineError> {
        let mut arch = Architecture::default();
        let mut decided: BTreeMap<&'static str, String> = BTreeMap::new();
        let mut decisions = Vec::new();
        for rule in self.registry.ordered()? {
            let ctx = Context {
                req,
                prices: self.prices.for_region(&req.region),
                policy: &self.policy,
                posture,
                decided: &decided,
                pinned: pins,
            };
            let mut d = rule.decide(&ctx, &mut arch);
            if d.id != rule.id() {
                return Err(EngineError::WrongId {
                    rule: rule.id().to_owned(),
                    got: d.id.to_owned(),
                });
            }
            if let Some(bad) = d
                .drivers
                .iter()
                .find(|dr| !rule.reads().contains(&dr.input))
            {
                return Err(EngineError::UndeclaredInput {
                    rule: rule.id().to_owned(),
                    input: bad.input,
                });
            }
            if !rule.options().contains(&d.chosen.as_str()) {
                return Err(EngineError::UnknownOption {
                    rule: rule.id().to_owned(),
                    option: d.chosen.clone(),
                });
            }
            d.depends_on = rule
                .depends_on()
                .iter()
                .filter_map(|id| {
                    decided.get(id).map(|c| DecisionLink {
                        id: (*id).to_owned(),
                        chosen: c.clone(),
                    })
                })
                .collect();
            d.finalize();
            decided.insert(rule.id(), d.chosen.clone());
            decisions.push(d);
        }
        let total = decisions.iter().map(|d| d.monthly_usd).sum();
        Ok(Run {
            decisions,
            architecture: arch,
            total,
        })
    }

    /// Relaxed variants of the requirements, each re-planned in the lean posture.
    fn remediations(
        &self,
        req: &EnvRequirements,
        pins: Option<&BTreeMap<&'static str, String>>,
        lean: &Run,
    ) -> Result<Vec<RemediationOption>, EngineError> {
        // Each dimension is relaxed only to values that change the architecture: RPO 5 min is
        // where point-in-time recovery suffices, RTO 15 min is where Aurora's fast failover
        // stops being mandatory, RTO 60 min where a restore fits.
        let mut availability = vec![None];
        let mut level = req.availability;
        while let Some(lower) = level.step_down() {
            availability.push(Some(Change::Availability {
                from: req.availability,
                to: lower,
            }));
            level = lower;
        }
        let mut rpo = vec![None];
        rpo.extend(
            [5, 60]
                .into_iter()
                .filter(|v| *v > req.rpo_minutes)
                .map(|to| {
                    Some(Change::RpoMinutes {
                        from: req.rpo_minutes,
                        to,
                    })
                }),
        );
        let mut rto = vec![None];
        rto.extend(
            [15, 60]
                .into_iter()
                .filter(|v| *v > req.rto_minutes)
                .map(|to| {
                    Some(Change::RtoMinutes {
                        from: req.rto_minutes,
                        to,
                    })
                }),
        );
        let mut dr = vec![None];
        if req.regional_dr.is_some() {
            dr.push(Some(Change::DropRegionalDr));
        }

        // (option, how far it relaxes each dimension)
        let mut options: Vec<(RemediationOption, [usize; 4])> = Vec::new();
        for (ai, a) in availability.iter().enumerate() {
            for (pi, p) in rpo.iter().enumerate() {
                for (ti, t) in rto.iter().enumerate() {
                    for (di, d) in dr.iter().enumerate() {
                        let changes: Vec<Change> =
                            [a, p, t, d].into_iter().flatten().cloned().collect();
                        if changes.is_empty() {
                            continue;
                        }
                        let mut relaxed = req.clone();
                        for c in &changes {
                            c.apply(&mut relaxed);
                        }
                        let run = self.run(&relaxed, Posture::Lean, pins)?;
                        if run.total + 1.0 >= lean.total {
                            continue; // relaxing this does not save money
                        }
                        let id = changes
                            .iter()
                            .map(Change::slug)
                            .collect::<Vec<_>>()
                            .join("+");
                        options.push((
                            RemediationOption {
                                id,
                                outcome: outcome_summary(&run.decisions),
                                fits_budget: run.total <= req.budget_usd,
                                monthly_usd: run.total,
                                changes,
                            },
                            [ai, pi, ti, di],
                        ));
                    }
                }
            }
        }
        // Smallest relaxation first, then cheapest.
        options.sort_by(|(a, va), (b, vb)| {
            let (da, db) = (va.iter().sum::<usize>(), vb.iter().sum::<usize>());
            da.cmp(&db).then(a.monthly_usd.total_cmp(&b.monthly_usd))
        });
        // An option is dominated when another one relaxes no dimension further and costs no
        // more: it gives up more for nothing.
        let mut picked: Vec<(RemediationOption, [usize; 4])> = Vec::new();
        for (o, v) in options {
            let dominated = picked.iter().any(|(p, pv)| {
                p.monthly_usd <= o.monthly_usd + 1.0 && pv.iter().zip(&v).all(|(x, y)| x <= y)
            });
            if !dominated {
                picked.push((o, v));
            }
        }
        // Up to three options that fit, plus the closest ones that do not (to show the gap).
        let (fit, unfit): (Vec<_>, Vec<_>) = picked
            .into_iter()
            .map(|(o, _)| o)
            .partition(|o| o.fits_budget);
        let mut picked: Vec<RemediationOption> = fit.into_iter().take(3).collect();
        picked.extend(unfit.into_iter().take(5 - picked.len().max(2)));
        let mut options = picked;
        let raise_to = (lean.total / 10.0).ceil() * 10.0;
        options.insert(
            0,
            RemediationOption {
                id: Change::Budget {
                    from: req.budget_usd,
                    to: raise_to,
                }
                .slug(),
                changes: vec![Change::Budget {
                    from: req.budget_usd,
                    to: raise_to,
                }],
                monthly_usd: lean.total,
                fits_budget: true,
                outcome: outcome_summary(&lean.decisions),
            },
        );
        Ok(options)
    }
}

/// The decisions that matter most for cost, as `id=chosen`.
fn outcome_summary(decisions: &[Decision]) -> Vec<String> {
    const KEY: [&str; 5] = [
        "az-layout",
        "compute-platform",
        "nat-egress",
        "database",
        "backup-dr",
    ];
    decisions
        .iter()
        .filter(|d| KEY.contains(&d.id))
        .map(|d| format!("{}={}", d.id, d.chosen))
        .collect()
}

/// The most expensive NFR-driven decisions, phrased as reasons.
fn infeasibility_reasons(run: &Run) -> Vec<String> {
    let mut by_cost: Vec<&Decision> = run
        .decisions
        .iter()
        .filter(|d| d.monthly_usd > 1.0)
        .collect();
    by_cost.sort_by(|a, b| b.monthly_usd.total_cmp(&a.monthly_usd));
    let mut reasons = Vec::new();
    for d in by_cost.into_iter().take(3) {
        let drivers: Vec<String> = d
            .drivers
            .iter()
            .filter(|dr| dr.input != Input::Budget)
            .map(|dr| format!("{}={}", dr.input, dr.value))
            .collect();
        reasons.push(format!(
            "{} = {} (~${:.0}/month), required by {}",
            d.id,
            d.chosen,
            d.monthly_usd,
            if drivers.is_empty() {
                "baseline needs".to_owned()
            } else {
                drivers.join(", ")
            }
        ));
    }
    reasons
}
