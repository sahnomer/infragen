//! Cost estimate per environment and component, in Markdown.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use crate::engine::{Feasibility, Plan};
use crate::layer::Layer;
use crate::pricing::usd;

use super::table::Table;

pub fn markdown(plan: &Plan) -> String {
    let p = &plan.prices;
    let mut s = format!("# Monthly cost estimate: {}\n\n", plan.project);
    let _ = writeln!(
        s,
        "> **Approximate.** Price table v{} as of {} ({}). {}\n",
        p.version, p.as_of, p.currency, p.disclaimer
    );
    let mut summary = Table::new(["Environment", "Estimate", "Budget", "Status"]);
    for e in &plan.environments {
        summary.row([
            e.env.clone(),
            usd(e.monthly_usd),
            usd(e.requirements.budget_usd),
            if e.feasibility.is_feasible() {
                "within budget".into()
            } else {
                "INFEASIBLE".into()
            },
        ]);
    }
    s.push_str(&summary.markdown());
    s.push('\n');

    for e in &plan.environments {
        let _ = writeln!(
            s,
            "## {}{}\n",
            e.env,
            if e.primary { " (primary)" } else { "" }
        );
        if let Feasibility::Infeasible {
            minimum_compliant_usd,
            budget_usd,
            reasons,
            options,
            ..
        } = &e.feasibility
        {
            let _ = writeln!(
                s,
                "**Infeasible:** the cheapest design that meets every NFR costs ~{}/month against a {} budget.\n",
                usd(*minimum_compliant_usd),
                usd(*budget_usd)
            );
            for r in reasons {
                let _ = writeln!(s, "- {r}");
            }
            s.push('\n');
            let mut t = Table::new([
                "Option (`--accept-option`)",
                "$/month",
                "Fits budget",
                "Changes",
            ]);
            for o in options {
                t.row([
                    format!("`{}`", o.id),
                    usd(o.monthly_usd),
                    if o.fits_budget { "yes" } else { "no" }.into(),
                    o.changes
                        .iter()
                        .map(|c| c.describe())
                        .collect::<Vec<_>>()
                        .join("; "),
                ]);
            }
            s.push_str(&t.markdown());
            s.push('\n');
        }
        let mut by_layer: BTreeMap<Layer, f64> = BTreeMap::new();
        for l in &e.cost {
            *by_layer.entry(l.layer).or_default() += l.monthly_usd;
        }
        let mut t = Table::new(["Layer", "$/month"]);
        for (layer, v) in &by_layer {
            t.row([layer.to_string(), usd(*v)]);
        }
        t.row(["**total**".into(), format!("**{}**", usd(e.monthly_usd))]);
        s.push_str(&t.markdown());
        s.push('\n');
        let mut t = Table::new(["Layer", "Component", "Item", "$/month", "Basis"]);
        let mut lines = e.cost.clone();
        lines.sort_by(|a, b| {
            a.layer
                .cmp(&b.layer)
                .then(b.monthly_usd.total_cmp(&a.monthly_usd))
        });
        for l in lines.iter().filter(|l| l.monthly_usd >= 0.005) {
            t.row([
                l.layer.to_string(),
                l.component.clone(),
                l.item.clone(),
                format!("{:.2}", l.monthly_usd),
                l.basis.clone(),
            ]);
        }
        s.push_str(&t.markdown());
        s.push('\n');
    }
    s
}
