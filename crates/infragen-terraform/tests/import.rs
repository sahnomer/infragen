//! Brownfield import over the recorded fixture `examples/brownfield/aws.json`.

use std::path::Path;

use infragen_core::layer::Layer;
use infragen_terraform::brownfield::{
    FindingKind, FixtureInventory, Inventory, LiveInventory, Severity, import,
};

fn plan() -> import::ImportPlan {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/brownfield/aws.json");
    let snapshot = FixtureInventory::from_path(&path)
        .unwrap()
        .snapshot()
        .unwrap();
    import::plan(&snapshot)
}

fn find<'a>(p: &'a import::ImportPlan, address: &str) -> &'a import::Imported {
    p.resources
        .iter()
        .find(|r| r.address() == address)
        .unwrap_or_else(|| panic!("no {address}"))
}

#[test]
fn resources_are_grouped_into_the_generated_layers() {
    let p = plan();
    assert_eq!(p.account_id, "111122223333");
    assert_eq!(find(&p, "aws_vpc.shop_prod").layer, Layer::Network);
    assert_eq!(
        find(&p, "aws_db_instance.shop_prod_orders").layer,
        Layer::Data
    );
    assert_eq!(
        find(&p, "aws_s3_bucket.shop_prod_assets").layer,
        Layer::Data
    );
    assert_eq!(find(&p, "aws_lb.shop_prod").layer, Layer::Edge);
    assert_eq!(find(&p, "aws_ecs_service.api").layer, Layer::Platform);
    assert_eq!(
        find(&p, "aws_lambda_function.shop_prod_thumbnailer").layer,
        Layer::Platform
    );
    // Environment comes from tags; the staging database lands in its own environment.
    assert_eq!(find(&p, "aws_db_instance.shop_staging").env, "staging");
    assert_eq!(find(&p, "aws_db_instance.shop_prod_orders").env, "prod");
    assert_eq!(find(&p, "aws_sqs_queue.legacy_emails").env, "unassigned");
    // The default VPC and default security group are deliberately not adopted.
    assert!(
        !p.resources
            .iter()
            .any(|r| r.id == "vpc-0default000000001" || r.id == "sg-0def00000000000001")
    );
}

#[test]
fn import_ids_follow_each_resource_types_format() {
    let p = plan();
    assert_eq!(find(&p, "aws_ecs_service.api").id, "shop-prod/api");
    assert_eq!(
        find(&p, "aws_sqs_queue.shop_prod_jobs").id,
        "https://sqs.eu-west-1.amazonaws.com/111122223333/shop-prod-jobs"
    );
    assert_eq!(
        find(&p, "aws_vpc_security_group_ingress_rule.bastion_ingress_22").id,
        "sgr-0000000000000005"
    );
    assert!(
        find(&p, "aws_lb.shop_prod")
            .id
            .starts_with("arn:aws:elasticloadbalancing:")
    );
}

#[test]
fn unsafe_settings_are_flagged_by_severity() {
    let p = plan();
    let has = |sev: Severity, resource: &str, needle: &str| {
        p.findings
            .iter()
            .any(|f| f.severity == sev && f.resource == resource && f.message.contains(needle))
    };
    assert!(has(
        Severity::Critical,
        "aws_db_instance.shop_staging",
        "publicly accessible"
    ));
    assert!(has(
        Severity::Critical,
        "aws_vpc_security_group_ingress_rule.bastion_ingress_22",
        "22-22"
    ));
    assert!(has(
        Severity::Critical,
        "aws_vpc_security_group_ingress_rule.shop_prod_db_ingress_5432",
        "5432"
    ));
    assert!(has(
        Severity::High,
        "aws_db_instance.shop_staging",
        "not encrypted"
    ));
    assert!(has(
        Severity::High,
        "aws_db_instance.shop_prod_orders",
        "1 day(s)"
    ));
    assert!(has(Severity::High, "aws_instance.bastion", "IMDSv1"));
    assert!(has(
        Severity::High,
        "aws_s3_bucket.shop_prod_assets",
        "public access"
    ));
    assert!(has(Severity::High, "account", "CloudTrail"));
    assert!(has(
        Severity::Medium,
        "aws_lambda_function.shop_prod_thumbnailer",
        "python3.8"
    ));
    assert!(has(Severity::Medium, "aws_lb.shop_prod", "plain HTTP"));
    // 443/80 open to the world on the ALB is fine, and is not flagged.
    assert!(
        !p.findings
            .iter()
            .any(|f| f.resource.contains("shop_prod_alb_ingress"))
    );
    // Sorted most severe first.
    assert!(
        p.findings
            .windows(2)
            .all(|w| w[0].severity <= w[1].severity)
    );
}

#[test]
fn drift_prone_settings_are_handled_in_the_skeletons() {
    let p = plan();
    let out = import::render(&p, "test");
    let data = &out.get("import/prod/data/main.tf").unwrap().content;
    assert!(data.contains("ignore_changes = [password, manage_master_user_password]"));
    let platform = &out.get("import/prod/platform/main.tf").unwrap().content;
    assert!(platform.contains("ignore_changes = [desired_count, task_definition]"));
    assert!(
        p.findings.iter().any(|f| f.kind == FindingKind::DriftProne
            && f.resource == "aws_db_instance.shop_prod_orders")
    );
    // The staging DB already uses a Secrets Manager managed password: no password drift.
    assert!(
        !p.findings
            .iter()
            .any(|f| f.kind == FindingKind::DriftProne
                && f.resource == "aws_db_instance.shop_staging")
    );
}

#[test]
fn render_emits_import_blocks_and_references_within_a_scope() {
    let out = import::render(&plan(), "test");
    let imports = &out.get("import/prod/network/imports.tf").unwrap().content;
    assert!(
        imports.contains("import {\n  to = aws_vpc.shop_prod\n  id = \"vpc-0a1b2c3d4e5f60001\"\n}")
    );
    let network = &out.get("import/prod/network/main.tf").unwrap().content;
    assert!(network.contains("vpc_id                  = aws_vpc.shop_prod.id"));
    assert!(
        out.get("import/prod/network/versions.tf")
            .unwrap()
            .content
            .contains("allowed_account_ids = [\"111122223333\"]")
    );
    assert!(
        out.get("import/findings.md")
            .unwrap()
            .content
            .contains("| critical |")
    );
    assert!(out.get("import/README.md").is_some());
}

#[test]
fn live_inventory_is_an_explicit_stub() {
    let err = LiveInventory::default().snapshot().unwrap_err();
    assert!(err.to_string().contains("--fixture"));
}
