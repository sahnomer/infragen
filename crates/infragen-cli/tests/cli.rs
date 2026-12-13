//! End-to-end tests of the `infragen` binary.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn bin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_infragen"))
}

fn fixture(variant: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../scenarios/architecture/web-app-with-db/fixtures")
        .join(variant)
        .join("requirements.yaml")
}

fn run(cmd: &mut Command) -> (i32, String, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = cmd.output().expect("run infragen");
    (
        status.code().unwrap_or(-1),
        String::from_utf8_lossy(&stdout).into_owned(),
        String::from_utf8_lossy(&stderr).into_owned(),
    )
}

#[test]
fn plan_reports_decisions_and_writes_docs() {
    let dir = tempfile::tempdir().unwrap();
    let (code, out, _) = run(bin()
        .arg("plan")
        .arg(fixture("startup-low-budget"))
        .arg("--out")
        .arg(dir.path())
        .args(["--date", "2026-12-10"]));
    assert_eq!(code, 0);
    assert!(out.contains("ecs-fargate") && out.contains("rds-single-az"));
    assert!(dir.path().join("adr/README.md").is_file());
    assert!(dir.path().join("architecture.md").is_file());
    assert!(dir.path().join("cost.md").is_file());
    let adr = std::fs::read_dir(dir.path().join("adr")).unwrap().count();
    assert!(adr > 5, "expected several ADRs, got {adr}");
}

#[test]
fn infeasible_plan_exits_2_until_an_option_is_accepted() {
    let (code, out, _) = run(bin().arg("plan").arg(fixture("contradictory-requirements")));
    assert_eq!(code, 2);
    assert!(out.contains("INFEASIBLE"));
    assert!(out.contains("raise-budget"));

    let dir = tempfile::tempdir().unwrap();
    let (code, _, err) = run(bin()
        .arg("generate")
        .arg(fixture("contradictory-requirements"))
        .arg("--out")
        .arg(dir.path()));
    assert_eq!(code, 2);
    assert!(err.contains("--accept-option"));
    assert!(!dir.path().join("live").exists());

    let (code, _, _) = run(bin()
        .arg("generate")
        .arg(fixture("contradictory-requirements"))
        .arg("--out")
        .arg(dir.path())
        .args(["--accept-option", "availability-99.5+rto-15m"]));
    assert_eq!(code, 0);
    assert!(
        dir.path()
            .join("docs/adr/0000-accepted-deviation.md")
            .is_file()
    );
}

#[test]
fn generate_writes_the_layered_tree() {
    let dir = tempfile::tempdir().unwrap();
    let (code, out, _) = run(bin()
        .arg("generate")
        .arg(fixture("regulated-pci"))
        .arg("--out")
        .arg(dir.path()));
    assert_eq!(code, 0, "{out}");
    for p in [
        "live/prod/network/main.tf",
        "live/prod/security-baseline/terraform.tfvars",
        "live/dev/platform/backend.tf",
        "modules/kms-keys/main.tf",
        "bootstrap/prod/main.tf",
        ".github/workflows/terraform.yml",
        ".tflint.hcl",
        "README.md",
    ] {
        assert!(dir.path().join(p).is_file(), "missing {p}");
    }
}

#[test]
fn explain_prints_rule_inputs_and_reasoning() {
    let (code, out, _) = run(bin().args(["explain", "database"]));
    assert_eq!(code, 0);
    assert!(out.contains("Reads:") && out.contains("nfr.rpo_minutes"));

    let (code, out, _) = run(bin()
        .args(["explain", "compute-platform", "--spec"])
        .arg(fixture("regulated-pci")));
    assert_eq!(code, 0);
    assert!(out.contains("chosen: ecs-fargate"));
    assert!(out.contains("Rejected:") && out.contains("eks"));

    let (code, _, err) = run(bin().args(["explain", "no-such-rule"]));
    assert_ne!(code, 0);
    assert!(err.contains("known:"));
}

#[test]
fn schema_and_validate() {
    let (code, out, _) = run(bin().arg("schema"));
    assert_eq!(code, 0);
    let schema: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(schema["properties"]["nfr"].is_object());

    // The checked-in schema is up to date.
    let checked_in = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/infra.schema.json"),
    )
    .unwrap();
    assert_eq!(
        checked_in, out,
        "schema/infra.schema.json is stale: run `infragen schema --out schema/infra.schema.json`"
    );

    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.yaml");
    let good = std::fs::read_to_string(fixture("startup-low-budget")).unwrap();
    std::fs::write(
        &bad,
        good.replace("rpo_minutes: 60", "rpo_minutes: 0").replace(
            "{ name: prod, cidr: 10.20.0.0/16 }",
            "{ name: prod, cidr: 10.20.0.0/16, az_count: 1 }",
        ),
    )
    .unwrap();
    let (code, out, _) = run(bin().arg("validate").arg(&bad));
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("error"));
}

#[test]
fn import_from_fixture_flags_critical_findings() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/brownfield/aws.json");
    let (code, out, _) = run(bin()
        .arg("import")
        .arg("--fixture")
        .arg(&fixture)
        .arg("--out")
        .arg(dir.path()));
    assert_eq!(code, 3, "critical findings exit 3: {out}");
    assert!(out.contains("[critical"));
    assert!(dir.path().join("import/prod/data/imports.tf").is_file());
    assert!(dir.path().join("import/findings.md").is_file());

    let (code, _, err) = run(bin().args(["import", "--live"]));
    assert_ne!(code, 0);
    assert!(err.contains("not implemented"));
}

#[test]
fn rules_lists_every_decision_in_order() {
    let (code, out, _) = run(bin().arg("rules"));
    assert_eq!(code, 0);
    let az = out.find("az-layout").unwrap();
    let nat = out.find("nat-egress").unwrap();
    assert!(az < nat, "az-layout must be evaluated before nat-egress");
    for id in [
        "compute-platform",
        "database",
        "cache",
        "edge",
        "encryption",
        "vpc-endpoints",
        "backup-dr",
        "observability",
        "security-baseline",
        "state-layout",
        "cross-layer-wiring",
    ] {
        assert!(out.contains(id), "{id}");
    }
}
