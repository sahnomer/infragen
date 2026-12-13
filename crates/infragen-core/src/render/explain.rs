//! `infragen explain <decision-id>`: the rule, the inputs it reads, and its reasoning.

use std::fmt::Write as _;

use crate::engine::{EnvPlan, Parity, Rule};
use crate::pricing::{usd, usd_delta};

/// Explains a rule; with an environment plan, also the decision it produced there.
pub fn explain(rule: &dyn Rule, env: Option<&EnvPlan>) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "{} ({})", rule.title(), rule.id());
    let _ = writeln!(s, "Question: {}", rule.question());
    let _ = writeln!(s, "Options:  {}", rule.options().join(", "));
    let _ = writeln!(
        s,
        "Reads:    {}",
        rule.reads()
            .iter()
            .map(|i| i.path())
            .collect::<Vec<_>>()
            .join(", ")
    );
    if !rule.depends_on().is_empty() {
        let _ = writeln!(s, "After:    {}", rule.depends_on().join(", "));
    }
    let _ = writeln!(
        s,
        "Parity:   {}",
        match rule.parity() {
            Parity::Pinned =>
                "pinned (decided for the primary environment, inherited by the others)",
            Parity::PerEnvironment => "per environment",
        }
    );
    let Some(env) = env else {
        let _ = writeln!(
            s,
            "\nPass --spec <infra.yaml> to see the decision for a concrete spec."
        );
        return s;
    };
    let Some(d) = env.decision(rule.id()) else {
        return s;
    };
    let _ = writeln!(s, "\n[{}] chosen: {}  ({})", env.env, d.chosen, d.summary);
    if !d.drivers.is_empty() {
        let _ = writeln!(s, "\nDriven by:");
        for dr in &d.drivers {
            let _ = writeln!(s, "  - {} = {}: {}", dr.input, dr.value, dr.effect);
        }
    }
    if !d.depends_on.is_empty() {
        let _ = writeln!(s, "\nBuilds on:");
        for l in &d.depends_on {
            let _ = writeln!(s, "  - {} = {}", l.id, l.chosen);
        }
    }
    let _ = writeln!(s, "\nReasoning:");
    for p in &d.rationale {
        let _ = writeln!(s, "  {p}");
    }
    if !d.alternatives.is_empty() {
        let _ = writeln!(s, "\nRejected:");
        for a in &d.alternatives {
            let cost = a
                .monthly_usd
                .map(|c| format!(" (~{}/month)", usd(c)))
                .unwrap_or_default();
            let _ = writeln!(s, "  - {}{cost}: {}", a.option, a.rejected_because);
        }
    }
    let _ = writeln!(
        s,
        "\nCost: {}/month{}",
        usd(d.monthly_usd),
        d.cost_delta_usd
            .map(|x| format!(" ({} vs cheapest alternative)", usd_delta(x)))
            .unwrap_or_default()
    );
    for l in &d.cost {
        let _ = writeln!(s, "  - {}: {:.2} = {}", l.item, l.monthly_usd, l.basis);
    }
    if !d.risks.is_empty() {
        let _ = writeln!(s, "\nRisks:");
        for r in &d.risks {
            let _ = writeln!(s, "  - {r}");
        }
    }
    if !d.notes.is_empty() {
        let _ = writeln!(s, "\nNotes:");
        for n in &d.notes {
            let _ = writeln!(s, "  - {n}");
        }
    }
    s
}
