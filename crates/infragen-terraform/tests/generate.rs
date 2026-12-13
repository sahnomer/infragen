//! Generator tests over the scenario catalog: layout, wiring, secure defaults, CI, and that
//! every `terraform.tfvars` matches the variables its layer declares.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use infragen_core::engine::{Engine, Plan};
use infragen_core::spec::InfraSpec;
use infragen_terraform::{GenerateError, Options, Output, generate};

const VARIANTS: [&str; 6] = [
    "startup-low-budget",
    "high-availability",
    "regulated-pci",
    "spiky-event-traffic",
    "team-runs-kubernetes",
    "contradictory-requirements",
];

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scenarios/architecture/web-app-with-db/fixtures")
}

fn planned(variant: &str) -> (InfraSpec, Plan) {
    let spec = InfraSpec::load(&fixtures().join(variant).join("requirements.yaml"))
        .unwrap()
        .spec;
    let engine = Engine::default();
    let plan = engine.plan(&spec).unwrap();
    if plan.is_feasible() {
        return (spec, plan);
    }
    // Accept the smallest relaxation that fits the budget.
    let option = plan
        .primary()
        .feasibility
        .options()
        .iter()
        .find(|o| o.fits_budget && !o.id.starts_with("raise-budget"))
        .expect("a fitting option")
        .id
        .clone();
    engine.accept(&spec, &plan, &option).unwrap()
}

fn generated(variant: &str) -> Output {
    let (spec, plan) = planned(variant);
    generate(&spec, &plan, &Options::default()).unwrap()
}

/// `variable "x" {` blocks -> whether they have a default.
fn declared_variables(hcl: &str) -> BTreeMap<String, bool> {
    let mut vars = BTreeMap::new();
    let mut current: Option<(String, i32, bool)> = None;
    for line in hcl.lines() {
        if current.is_none() {
            if let Some(rest) = line.strip_prefix("variable \"") {
                let name = rest.split('"').next().unwrap().to_owned();
                current = Some((name, 0, false));
            } else {
                continue;
            }
        }
        let (name, depth, has_default) = current.as_mut().unwrap();
        if *depth == 1 && line.trim_start().starts_with("default ") {
            *has_default = true;
        }
        *depth += line.matches('{').count() as i32 - line.matches('}').count() as i32;
        if *depth == 0 {
            vars.insert(name.clone(), *has_default);
            current = None;
        }
    }
    vars
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn tfvars_keys(tfvars: &str) -> BTreeSet<String> {
    tfvars
        .lines()
        .filter(|l| l.starts_with(|c: char| c.is_ascii_lowercase()))
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_owned)
        .collect()
}

#[test]
fn every_variant_generates_all_layers_with_isolated_state() {
    for v in VARIANTS {
        let out = generated(v);
        let roots = out.root_modules();
        assert!(
            roots
                .iter()
                .any(|r| r.ends_with("bootstrap/shared") || r.starts_with("bootstrap")),
            "{v}"
        );
        for root in roots.iter().filter(|r| r.starts_with("live")) {
            let backend = &out
                .get(&format!("{}/backend.tf", root.display()))
                .unwrap()
                .content;
            assert!(
                backend.contains("use_lockfile = true"),
                "{v}: {}",
                root.display()
            );
            assert!(!backend.contains("dynamodb_table"), "{v}");
            let parts: Vec<_> = root
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            assert!(
                backend.contains(&format!(
                    "key          = \"{}/{}/terraform.tfstate\"",
                    parts[1], parts[2]
                )),
                "{v}"
            );
            assert!(out.get(&format!("{}/README.md", root.display())).is_some());
        }
        let prod_layers: BTreeSet<String> = roots
            .iter()
            .filter(|r| r.starts_with("live/prod"))
            .map(|r| r.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        for layer in [
            "security-baseline",
            "network",
            "data",
            "edge",
            "platform",
            "observability",
        ] {
            assert!(
                prod_layers.contains(layer),
                "{v}: prod lacks {layer}: {prod_layers:?}"
            );
        }
    }
}

#[test]
fn tfvars_match_declared_variables() {
    for v in VARIANTS {
        let out = generated(v);
        for root in out
            .root_modules()
            .into_iter()
            .filter(|r| r.starts_with("live"))
        {
            let vars = declared_variables(
                &out.get(&format!("{}/variables.tf", root.display()))
                    .unwrap()
                    .content,
            );
            let keys = tfvars_keys(
                &out.get(&format!("{}/terraform.tfvars", root.display()))
                    .unwrap()
                    .content,
            );
            for k in &keys {
                assert!(
                    vars.contains_key(k),
                    "{v} {}: tfvars sets undeclared `{k}`",
                    root.display()
                );
            }
            for (name, has_default) in &vars {
                assert!(
                    *has_default || keys.contains(name),
                    "{v} {}: required variable `{name}` not set",
                    root.display()
                );
            }
        }
    }
}

#[test]
fn decisions_flow_into_tfvars() {
    // Compare with whitespace collapsed: alignment depends on neighbouring attributes.
    let tfvars = |v: &str, layer: &str| {
        squash(
            &generated(v)
                .get(&format!("live/prod/{layer}/terraform.tfvars"))
                .unwrap()
                .content,
        )
    };
    // Startup: one shared NAT gateway, RDS single-AZ, ECS.
    assert!(tfvars("startup-low-budget", "network").contains("nat_strategy = \"single\""));
    assert!(tfvars("startup-low-budget", "data").contains("multi_az = false"));
    assert!(tfvars("startup-low-budget", "platform").contains("platform = \"ecs-fargate\""));
    // HA: three AZs, Aurora, cross-region backup copies.
    assert!(tfvars("high-availability", "network").contains("az_count = 3"));
    let ha_data = tfvars("high-availability", "data");
    assert!(ha_data.contains("aurora_clusters"));
    assert!(ha_data.contains("dr_region"));
    // PCI: customer managed keys and Security Hub PCI DSS.
    let pci = tfvars("regulated-pci", "security-baseline");
    assert!(pci.contains("cmk_purposes = [\"data\", \"logs\", \"backup\"]"));
    assert!(pci.contains("pci-dss/v/4.0.1"));
    // Spiky: Lambda behind an HTTP API, Aurora Serverless v2 behind RDS Proxy.
    let spiky_platform = generated("spiky-event-traffic");
    assert!(
        spiky_platform
            .get("live/prod/platform/versions.tf")
            .unwrap()
            .content
            .contains("hashicorp/archive")
    );
    assert!(tfvars("spiky-event-traffic", "edge").contains("protocol = \"HTTP\""));
    assert!(tfvars("spiky-event-traffic", "data").contains("proxy = true"));
    // Kubernetes: EKS.
    assert!(tfvars("team-runs-kubernetes", "platform").contains("eks = {"));
}

#[test]
fn secure_defaults_are_in_the_modules() {
    let out = generated("team-runs-kubernetes");
    let file = |p: &str| out.get(p).unwrap_or_else(|| panic!("{p}")).content.clone();
    assert!(file("modules/rds/main.tf").contains("publicly_accessible    = false"));
    assert!(file("modules/rds/main.tf").contains("manage_master_user_password   = true"));
    assert!(file("modules/rds/main.tf").contains("storage_encrypted     = true"));
    assert!(file("modules/eks/main.tf").contains("http_tokens                 = \"required\""));
    assert!(
        file("modules/network/main.tf").contains("create_database_nat_gateway_route      = false")
    );
    assert!(file("modules/state-bucket/main.tf").contains("aws:SecureTransport"));
    assert!(file("live/prod/network/providers.tf").contains("allowed_account_ids"));
    assert!(file("modules/eks/main.tf").contains("version = \"21.30.2\""));
    assert!(file("modules/network/main.tf").contains("version = \"6.9.0\""));
}

#[test]
fn ci_uses_oidc_and_environment_approvals() {
    let out = generated("high-availability");
    let wf = &out.get(".github/workflows/terraform.yml").unwrap().content;
    assert!(wf.contains("id-token: write"));
    assert!(wf.contains("aws-actions/configure-aws-credentials"));
    assert!(!wf.to_lowercase().contains("aws_access_key_id"));
    assert!(wf.contains("terraform fmt -check -recursive"));
    assert!(wf.contains("tflint --recursive"));
    // Applies run per environment in order, each behind its GitHub Environment.
    let dev = wf.find("apply-dev:").unwrap();
    let staging = wf.find("apply-staging:").unwrap();
    let prod = wf.find("apply-prod:").unwrap();
    assert!(dev < staging && staging < prod);
    assert!(wf.contains("environment: prod"));
    assert!(wf.contains("needs: [static-checks, apply-staging]"));
    assert!(out.get(".tflint.hcl").is_some());
    // It is valid YAML with the expected jobs.
    let parsed: serde_yaml_ng::Value =
        serde_yaml_ng::from_str(wf).expect("workflow parses as YAML");
    let jobs = parsed["jobs"].as_mapping().unwrap();
    for job in [
        "static-checks",
        "plan",
        "apply-dev",
        "apply-staging",
        "apply-prod",
    ] {
        assert!(jobs.contains_key(job), "{job}");
    }
}

#[test]
fn single_account_secondary_envs_do_not_manage_account_controls() {
    let out = generated("startup-low-budget");
    let dev = &out
        .get("live/dev/security-baseline/terraform.tfvars")
        .unwrap()
        .content;
    let prod = &out
        .get("live/prod/security-baseline/terraform.tfvars")
        .unwrap()
        .content;
    assert!(dev.contains("manage_account_controls = false"));
    assert!(prod.contains("manage_account_controls = true"));
    // Multi-account: every environment owns its account's controls and gets its own bootstrap.
    let pci = generated("regulated-pci");
    assert!(
        pci.get("live/dev/security-baseline/terraform.tfvars")
            .unwrap()
            .content
            .contains("manage_account_controls = true")
    );
    assert!(
        pci.get("bootstrap/dev/main.tf").is_some() && pci.get("bootstrap/prod/main.tf").is_some()
    );
}

#[test]
fn infeasible_plans_are_refused() {
    let spec = InfraSpec::load(&fixtures().join("contradictory-requirements/requirements.yaml"))
        .unwrap()
        .spec;
    let plan = Engine::default().plan(&spec).unwrap();
    assert!(matches!(
        generate(&spec, &plan, &Options::default()),
        Err(GenerateError::Infeasible(_))
    ));
}

#[test]
fn docs_are_written_with_the_terraform() {
    let out = generated("contradictory-requirements");
    assert!(out.get("docs/adr/0000-accepted-deviation.md").is_some());
    assert!(out.get("docs/adr/README.md").is_some());
    assert!(
        out.get("docs/architecture.md")
            .unwrap()
            .content
            .contains("```mermaid")
    );
    assert!(
        out.get("docs/cost.md")
            .unwrap()
            .content
            .contains("Approximate")
    );
}

/// Runs `terraform fmt -check` and `init -backend=false && validate` on every generated root
/// module (needs terraform and registry access; never calls AWS).
#[test]
#[ignore = "needs terraform and network access to the registry; run scripts/validate-generated.sh"]
fn generated_terraform_validates() {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/validate-generated.sh");
    let status = std::process::Command::new("bash")
        .arg(script)
        .status()
        .expect("bash");
    assert!(status.success());
}
