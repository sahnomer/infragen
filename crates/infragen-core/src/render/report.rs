//! Human-readable terminal report.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::engine::{AvailabilityStatus, EnvPlan, Feasibility, Plan, Posture};
use crate::layer::Layer;
use crate::pricing::{usd, usd_delta};

use super::table::Table;

/// The full report: primary environment in detail, other environments as deltas.
pub fn render(plan: &Plan) -> String {
    let mut out = String::new();
    let p = &plan.prices;
    let _ = writeln!(out, "infragen plan: {}", plan.project);
    if let Some(r) = &plan.request {
        let _ = writeln!(out, "Request: {r}");
    }
    let _ = writeln!(
        out,
        "Prices: table v{} as of {} ({}{})",
        p.version,
        p.as_of,
        p.currency,
        if p.approximate {
            ", APPROXIMATE list prices"
        } else {
            ""
        }
    );
    for a in &plan.accepted {
        let _ = writeln!(
            out,
            "Accepted deviation ({}): {} [{}]",
            a.env,
            a.option
                .changes
                .iter()
                .map(|c| c.describe())
                .collect::<Vec<_>>()
                .join("; "),
            a.option.id
        );
    }
    let primary = plan.primary();
    out.push('\n');
    env_section(&mut out, primary, None);
    for env in plan.environments.iter().filter(|e| !e.primary) {
        out.push('\n');
        env_section(&mut out, env, Some(primary));
    }
    out.push('\n');
    let mut t = Table::new(["Environment", "Monthly", "Budget", "Status"]);
    for e in &plan.environments {
        t.row([
            e.env.clone(),
            usd(e.monthly_usd),
            usd(e.requirements.budget_usd),
            status_word(&e.feasibility).to_owned(),
        ]);
    }
    let _ = writeln!(out, "Summary (approximate, {} list prices)", p.as_of);
    out.push_str(&t.render());
    if !plan.is_feasible() {
        let _ = writeln!(
            out,
            "\nNot generating Terraform for an infeasible plan. Choose an option with `--accept-option <id>`."
        );
    }
    out
}

fn status_word(f: &Feasibility) -> &'static str {
    match f {
        Feasibility::Feasible {
            posture: Posture::Preferred,
            ..
        } => "ok",
        Feasibility::Feasible {
            posture: Posture::Lean,
            ..
        } => "ok (lean)",
        Feasibility::Infeasible { .. } => "INFEASIBLE",
    }
}

fn env_section(out: &mut String, env: &EnvPlan, primary: Option<&EnvPlan>) {
    let r = &env.requirements;
    let _ = writeln!(
        out,
        "== {}{} ==  {} | RTO {} min | RPO {} min | compliance {} | budget {}",
        env.env,
        if env.primary { " (primary)" } else { "" },
        r.availability,
        r.rto_minutes,
        r.rpo_minutes,
        r.compliance,
        usd(r.budget_usd)
    );
    feasibility(out, env);
    let a = &env.availability;
    if !a.components.is_empty() {
        let _ = writeln!(
            out,
            "Availability: request-path SLA product {:.3}% vs target {}% [{}] ({})",
            a.composite_pct,
            a.target_pct,
            match a.status {
                AvailabilityStatus::Met => "met",
                AvailabilityStatus::Tight => "tight",
                AvailabilityStatus::Unmet => "UNMET",
            },
            a.components
                .iter()
                .map(|c| format!("{} {}%", c.name, c.sla_pct))
                .collect::<Vec<_>>()
                .join(" x ")
        );
    }

    match primary {
        None => {
            out.push('\n');
            let mut t = Table::new([
                "Decision",
                "Chosen",
                "$/month",
                "vs cheapest alt",
                "Driven by",
            ]);
            for d in &env.decisions {
                t.row([
                    d.id.to_owned(),
                    d.chosen.clone(),
                    usd(d.monthly_usd),
                    d.cost_delta_usd
                        .map(usd_delta)
                        .unwrap_or_else(|| "-".into()),
                    d.drivers
                        .iter()
                        .map(|dr| format!("{}={}", dr.input, dr.value))
                        .collect::<Vec<_>>()
                        .join(", "),
                ]);
            }
            out.push_str(&t.render());
            out.push('\n');
            for d in env.decisions.iter().filter(|d| d.significant) {
                let _ = writeln!(out, "* {}: {}", d.id, d.summary);
            }
            out.push('\n');
            let mut by_layer: BTreeMap<Layer, f64> = BTreeMap::new();
            for l in &env.cost {
                *by_layer.entry(l.layer).or_default() += l.monthly_usd;
            }
            let _ = writeln!(out, "Cost by layer:");
            let mut t = Table::new(["Layer", "$/month"]);
            for (layer, v) in by_layer {
                t.row([layer.to_string(), usd(v)]);
            }
            t.row(["total".to_owned(), usd(env.monthly_usd)]);
            out.push_str(&t.render());
        }
        Some(primary) => {
            let diffs: Vec<String> = env
                .decisions
                .iter()
                .filter_map(|d| {
                    let p = primary.decision(d.id)?;
                    (p.chosen != d.chosen)
                        .then(|| format!("{}: {} (primary: {})", d.id, d.chosen, p.chosen))
                })
                .collect();
            if diffs.is_empty() {
                let _ = writeln!(out, "Same decisions as {}; sized down.", primary.env);
            } else {
                let _ = writeln!(out, "Differs from {}:", primary.env);
                for d in diffs {
                    let _ = writeln!(out, "  - {d}");
                }
            }
            let _ = writeln!(out, "Monthly estimate: {}", usd(env.monthly_usd));
        }
    }
    for w in &env.warnings {
        let _ = writeln!(out, "warning: {w}");
    }
}

fn feasibility(out: &mut String, env: &EnvPlan) {
    match &env.feasibility {
        Feasibility::Feasible {
            budget_usd,
            monthly_usd,
            posture,
        } => {
            let _ = writeln!(
                out,
                "Feasibility: OK, {} of {} per month{}",
                usd(*monthly_usd),
                usd(*budget_usd),
                if *posture == Posture::Lean {
                    " (lean posture: discretionary extras dropped to fit the budget, NFRs intact)"
                } else {
                    ""
                }
            );
        }
        Feasibility::Infeasible {
            budget_usd,
            minimum_compliant_usd,
            shortfall_usd,
            reasons,
            options,
        } => {
            let _ = writeln!(
                out,
                "INFEASIBLE: the cheapest design that meets every NFR costs ~{}/month, the budget is {} (short {}).",
                usd(*minimum_compliant_usd),
                usd(*budget_usd),
                usd(*shortfall_usd)
            );
            let _ = writeln!(out, "Why:");
            for r in reasons {
                let _ = writeln!(out, "  - {r}");
            }
            let _ = writeln!(out, "Options (re-run with --accept-option <id>):");
            let mut t = Table::new(["Option", "$/month", "Fits", "Changes", "Resulting design"]);
            for o in options {
                t.row([
                    o.id.clone(),
                    usd(o.monthly_usd),
                    if o.fits_budget { "yes" } else { "no" }.to_owned(),
                    o.changes
                        .iter()
                        .map(|c| c.describe())
                        .collect::<Vec<_>>()
                        .join("; "),
                    o.outcome.join(", "),
                ]);
            }
            out.push_str(&t.render());
        }
    }
}
