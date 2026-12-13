//! Scenario-catalog regression tests: `scenarios/architecture/web-app-with-db`.
//!
//! One request ("a public web API with a Postgres database and background jobs"), six sets
//! of constraints. For every variant the engine must choose the expected options, cite the
//! expected requirements as drivers, and NOT cite the planted red herrings.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use infragen_core::engine::{Engine, Feasibility, Plan};
use infragen_core::spec::InfraSpec;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Expected {
    scenario: String,
    variant: String,
    root_cause_category: String,
    must_cite_evidence: Vec<String>,
    expected_feasibility: String,
    expected_decisions: BTreeMap<String, String>,
    #[serde(default)]
    expected_drivers: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    red_herring_inputs: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Deserialize)]
struct ScenarioManifest {
    id: String,
    category: String,
    consumers: Vec<String>,
    variants: Vec<VariantManifest>,
}

#[derive(Debug, Deserialize)]
struct VariantManifest {
    id: String,
}

fn scenario_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scenarios/architecture/web-app-with-db")
        .canonicalize()
        .expect("scenario directory exists")
}

fn manifest() -> ScenarioManifest {
    let text = std::fs::read_to_string(scenario_dir().join("scenario.yaml")).unwrap();
    serde_yaml_ng::from_str(&text).unwrap()
}

fn load(variant: &str) -> (Expected, InfraSpec, Plan) {
    let dir = scenario_dir().join("fixtures").join(variant);
    let expected: Expected =
        serde_json::from_str(&std::fs::read_to_string(dir.join("expected.json")).unwrap())
            .unwrap_or_else(|e| panic!("{variant}: bad expected.json: {e}"));
    let loaded = InfraSpec::load(&dir.join("requirements.yaml"))
        .unwrap_or_else(|e| panic!("{variant}: {e}"));
    let plan = Engine::default()
        .plan(&loaded.spec)
        .unwrap_or_else(|e| panic!("{variant}: {e}"));
    (expected, loaded.spec, plan)
}

#[test]
fn manifest_declares_infragen_and_every_variant_has_fixtures() {
    let m = manifest();
    assert_eq!(m.id, "web-app-with-db");
    assert_eq!(m.category, "architecture");
    assert!(m.consumers.contains(&"infragen".to_owned()));
    assert_eq!(m.variants.len(), 6);
    for v in &m.variants {
        let dir = scenario_dir().join("fixtures").join(&v.id);
        assert!(dir.join("requirements.yaml").is_file(), "{}", v.id);
        assert!(dir.join("expected.json").is_file(), "{}", v.id);
    }
}

#[test]
fn every_variant_is_the_same_request() {
    // One request, many architectures: workloads and data model must not differ in kind.
    for v in manifest().variants {
        let (_, spec, _) = load(&v.id);
        assert!(
            spec.request.as_deref().unwrap().contains("Postgres"),
            "{}",
            v.id
        );
        assert!(
            spec.workloads
                .iter()
                .any(|w| w.name == "api" && w.is_http()),
            "{}",
            v.id
        );
        assert!(
            spec.workloads
                .iter()
                .any(|w| w.name == "jobs" && w.is_async()),
            "{}",
            v.id
        );
        assert!(
            spec.data_stores
                .iter()
                .any(|d| d.name == "main" && d.engine.is_relational()),
            "{}",
            v.id
        );
    }
}

#[test]
fn decisions_match_expected_per_variant() {
    for v in manifest().variants {
        let (expected, _, plan) = load(&v.id);
        assert_eq!(expected.scenario, "web-app-with-db");
        assert_eq!(expected.variant, v.id);
        let primary = plan.primary();
        for (id, want) in &expected.expected_decisions {
            let d = primary
                .decision(id)
                .unwrap_or_else(|| panic!("{}: no decision `{id}`", v.id));
            assert_eq!(&d.chosen, want, "{}: decision `{id}`", v.id);
        }
    }
}

#[test]
fn cited_drivers_are_correct_and_red_herrings_are_ignored() {
    for v in manifest().variants {
        let (expected, _, plan) = load(&v.id);
        let primary = plan.primary();
        let drivers_of = |id: &str| -> Vec<&'static str> {
            primary
                .decision(id)
                .unwrap_or_else(|| panic!("{}: no decision `{id}`", v.id))
                .drivers
                .iter()
                .map(|d| d.input.path())
                .collect()
        };
        for (id, wanted) in &expected.expected_drivers {
            let got = drivers_of(id);
            for w in wanted {
                assert!(
                    got.contains(&w.as_str()),
                    "{}: `{id}` should cite {w}, cites {got:?}",
                    v.id
                );
            }
        }
        for (id, herrings) in &expected.red_herring_inputs {
            let got = drivers_of(id);
            for h in herrings {
                assert!(
                    !got.contains(&h.as_str()),
                    "{}: `{id}` must not be driven by the red herring {h} (cites {got:?})",
                    v.id
                );
            }
        }
    }
}

#[test]
fn must_cite_evidence_appears_in_the_reasoning() {
    for v in manifest().variants {
        let (expected, _, plan) = load(&v.id);
        let primary = plan.primary();
        let mut cited: Vec<&str> = primary
            .decisions
            .iter()
            .flat_map(|d| d.drivers.iter().map(|dr| dr.input.path()))
            .collect();
        if !primary.feasibility.is_feasible() {
            cited.push("budget.monthly_usd");
        }
        for e in &expected.must_cite_evidence {
            assert!(cited.contains(&e.as_str()), "{}: nothing cites {e}", v.id);
        }
    }
}

#[test]
fn feasibility_matches_and_infeasible_plans_offer_priced_options() {
    for v in manifest().variants {
        let (expected, spec, plan) = load(&v.id);
        let primary = plan.primary();
        match expected.expected_feasibility.as_str() {
            "feasible" => assert!(plan.is_feasible(), "{}: {:?}", v.id, primary.feasibility),
            "infeasible" => {
                let Feasibility::Infeasible {
                    options,
                    shortfall_usd,
                    minimum_compliant_usd,
                    budget_usd,
                    ..
                } = &primary.feasibility
                else {
                    panic!("{}: expected an infeasible plan", v.id);
                };
                assert!(*shortfall_usd > 0.0);
                assert!(minimum_compliant_usd > budget_usd);
                // The first option keeps every NFR and raises the budget.
                assert!(options[0].id.starts_with("raise-budget"));
                // At least one option relaxes NFRs to fit the budget.
                let fitting = options
                    .iter()
                    .find(|o| o.fits_budget && !o.id.starts_with("raise-budget"))
                    .unwrap_or_else(|| panic!("{}: no relaxation fits the budget", v.id));
                let (_, accepted) = Engine::default().accept(&spec, &plan, &fitting.id).unwrap();
                assert!(
                    accepted.is_feasible(),
                    "{}: accepting {} must be feasible",
                    v.id,
                    fitting.id
                );
                assert_eq!(accepted.accepted.len(), 1);
                assert_eq!(accepted.accepted[0].option.id, fitting.id);
            }
            other => panic!("{}: unknown expected_feasibility {other}", v.id),
        }
    }
}

#[test]
fn variants_have_distinct_architectures() {
    // The whole point: the same request yields different answers. (An infeasible variant's
    // answer is "no design within budget", so it is excluded.)
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for v in manifest().variants {
        let (expected, _, plan) = load(&v.id);
        if expected.expected_feasibility == "infeasible" {
            continue;
        }
        let p = plan.primary();
        let key = [
            "compute-platform",
            "nat-egress",
            "database",
            "edge",
            "encryption",
            "backup-dr",
        ]
        .iter()
        .map(|id| p.decision(id).unwrap().chosen.clone())
        .collect::<Vec<_>>()
        .join("/");
        if let Some(other) = seen.insert(key.clone(), v.id.clone()) {
            panic!("{} and {other} produced the same architecture {key}", v.id);
        }
        assert!(!expected.root_cause_category.is_empty());
    }
}

#[test]
fn non_primary_environments_keep_platform_parity() {
    for v in manifest().variants {
        let (_, _, plan) = load(&v.id);
        let platform = &plan.primary().decision("compute-platform").unwrap().chosen;
        for env in &plan.environments {
            assert_eq!(
                &env.decision("compute-platform").unwrap().chosen,
                platform,
                "{}/{}",
                v.id,
                env.env
            );
        }
    }
}
