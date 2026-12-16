# infragen

**Describe what your system needs. infragen decides how to build it on AWS, explains why, prices it,
and generates layered Terraform that passes `terraform validate`.**

infragen is a Rust CLI that works like a senior cloud architect:

1. **Reads intent, not resources.** `infra.yaml` states workloads, data stores, availability, RTO/RPO,
   compliance, budget, environments, org constraints and the team's Kubernetes maturity. It is versioned,
   validated with helpful errors, and has a JSON Schema for editor completion.
2. **Decides, with reasons.** A registry of rules makes 14 decisions (compute, AZs, NAT, database tier,
   cache, edge/WAF, keys, VPC endpoints, backup/DR, observability, security baseline, state layout, wiring).
   Every decision records the chosen option, the rejected alternatives and why, the requirements that drove
   it, the monthly cost delta and the risks accepted.
3. **Refuses to lie.** When the budget cannot meet the NFRs, the plan says so, shows the cheapest compliant
   design, and offers priced trade-offs (raise the budget, or relax a specific NFR). Terraform is generated
   only after one is accepted, and the acceptance becomes an ADR.
4. **Generates code a reviewer can trust.** `modules/` plus `live/<env>/<layer>/`, one state per layer, S3
   native locking, SSM wiring, secure defaults, GitHub Actions with OIDC, bootstrap, and per-layer READMEs.
   Every scenario's output passes `terraform fmt -check` and `terraform validate`.
5. **Adopts what already exists.** `infragen import` turns an inventory into Terraform 1.5+ `import {}`
   blocks and resource skeletons in the same layer layout, and flags unsafe and drift-prone settings.

infragen never calls AWS. Brownfield discovery runs from a recorded fixture behind an `Inventory` trait;
generated code is checked with `init -backend=false` and `validate` only.

## One request, many correct architectures

The shared [scenario catalog](scenarios/SCHEMA.md)'s theme is *one symptom, many root causes*. For an architecture tool it becomes **one
request, many correct answers**. Every variant below asks for the same thing ("a public web API with a
Postgres database and background jobs"). The constraints differ, so the right architecture differs:

| Variant | What changes | infragen decides (prod) | ~$/month |
|---|---|---|---|
| `startup-low-budget` | 99.5%, RPO 60 min, $300 | ECS Fargate, 2 AZ, **one shared NAT**, **RDS single-AZ** + PITR, ALB, AWS managed keys | 148 |
| `high-availability` | 99.95%, RTO 15 min, RPO 1 min | **3 AZ**, NAT per AZ, **Aurora Multi-AZ**, ALB + WAF, AWS Backup **cross-region copies** | 1,960 |
| `regulated-pci` | PCI, EU residency, multi-account | **CMKs**, WAF, **interface endpoints**, Config + Security Hub PCI DSS, Vault Lock, RDS Multi-AZ | 1,104 |
| `spiky-event-traffic` | 2 -> 100 rps bursts | **Lambda** + API Gateway HTTP API, **Aurora Serverless v2 behind RDS Proxy** | 365 |
| `team-runs-kubernetes` | 7 services, team runs k8s | **EKS** (Graviton, Pod Identity), managed Prometheus, RDS Multi-AZ | 2,689 |
| `contradictory-requirements` | 99.99%, RPO 0, $150 | **Infeasible**: cheapest compliant design is $869. Options: raise budget to $870, or e.g. 99.5% + RTO 15 min for $139 | - |

Each variant also plants a red herring that must **not** drive the decision. For example, the PCI team
knows Kubernetes, but two services do not justify a cluster (`team.runs_kubernetes` must not appear among
the compute decision's drivers). The scenario tests assert this.

```text
$ infragen explain database --spec .../startup-low-budget/requirements.yaml
[prod] chosen: rds-single-az  (rds-single-az for main (postgres))
Driven by:
  - nfr.availability = 99.5%: the single-AZ RDS SLA (99.5%) meets the target
  - nfr.rpo_minutes = 60 min: point-in-time recovery (5-minute granularity) meets the RPO
  - nfr.rto_minutes = 240 min: restoring 20 GB takes ~20 min, inside the RTO
Rejected:
  - rds-multi-az (~$30/month): doubles instance and storage cost for a standby that 99.5% with RPO 60 min does not require
  - aurora-multi-az (~$416/month): its strengths (≈30 s failover, 6-way storage, up to 15 readers) are not required ...
```

## Architecture

```mermaid
flowchart LR
    spec[/"infra.yaml<br/>(schema v1)"/] --> parse["spec: parse + validate<br/>serde, deny_unknown_fields,<br/>contradiction checks"]
    parse --> eff["EnvRequirements<br/>per-env overrides applied,<br/>traffic scaled"]
    eff --> engine
    subgraph engine["Decision engine"]
        reg["RuleRegistry<br/>topological order by depends_on"] --> rules["Rules: id, options, reads(), depends_on, parity<br/>decide(ctx, &mut Architecture) -> Decision"]
        rules --> check{"budget?"}
        check -- "over" --> lean["re-run in Lean posture"]
        lean -- "still over" --> remed["Infeasible: search NFR relaxations<br/>-> priced RemediationOptions"]
    end
    prices[("price table<br/>v2026.12, dated, approximate")] --> engine
    policy[("policy thresholds<br/>(YAML, overridable)")] --> engine
    engine --> plan["Plan: decisions + Architecture<br/>+ cost lines per env"]
    plan --> report["terminal report"]
    plan --> adr["MADR ADRs"]
    plan --> mmd["Mermaid diagram"]
    plan --> cost["cost.md per env / layer / component"]
    plan --> gen["Terraform generator"]
    gen --> tree["modules/ + live/env/layer/<br/>bootstrap/ + CI + .tflint.hcl"]
    fixture[/"aws.json fixture"/] --> inv["Inventory trait<br/>(FixtureInventory, LiveInventory stub)"]
    inv --> imp["import: import {} blocks,<br/>skeletons per layer, findings"]
```

Three crates:

| Crate | Responsibility |
|---|---|
| `infragen-core` | Spec model and validation, decision engine and rules, pricing, availability math, renderers (report, ADR, Mermaid, cost, explain). No I/O beyond reading files. |
| `infragen-terraform` | Generator (static, pre-validated HCL fragments + a `terraform fmt`-exact HCL writer for tfvars/backends), CI workflow, READMEs, brownfield import. |
| `infragen-cli` | The `infragen` binary (clap). |

**Engine guarantees, enforced at runtime:** a rule can only cite drivers it declared in `reads()`; it can
only choose one of its declared `options()`; the decision id equals the rule id; rules run in dependency
order (cycles and unknown dependencies are registry errors). Rules marked `Parity::Pinned` (compute
platform, state layout, wiring) are decided for the primary environment and inherited by the others, so
dev runs the same platform as prod at a smaller size.

## Quickstart

```bash
cd infragen
cargo build --release
alias infragen=./target/release/infragen

infragen validate examples/infra.yaml
infragen plan examples/infra.yaml --out plan/          # report + plan/adr/*.md, architecture.md, cost.md, plan.json
infragen generate examples/infra.yaml --out infra/     # layered Terraform + docs/
infragen explain compute-platform --spec examples/infra.yaml
infragen rules                                          # every rule, its options and inputs

# One request, six answers:
for v in scenarios/architecture/web-app-with-db/fixtures/*/; do infragen plan "$v/requirements.yaml"; done

# Infeasible on purpose: exit code 2, priced options; then accept one.
infragen plan scenarios/architecture/web-app-with-db/fixtures/contradictory-requirements/requirements.yaml
infragen generate scenarios/architecture/web-app-with-db/fixtures/contradictory-requirements/requirements.yaml \
  --out infra/ --accept-option availability-99.5+rto-15m

# Brownfield: adopt console-built resources (exit 3 when there are critical findings).
infragen import --fixture examples/brownfield/aws.json --out adopted/

# Prove the generated Terraform is valid (needs terraform; downloads providers/modules, never calls AWS).
scripts/validate-generated.sh
```

## The intent spec

`examples/infra.yaml` documents every field; `schema/infra.schema.json` (from `infragen schema`) gives
editor completion via `# yaml-language-server: $schema=...`.

| Section | Fields |
|---|---|
| `workloads[]` | `type` (container-service, serverless-api, worker, batch, static-site), `cpu`, `memory_mb`, `exposure` (public/internal), `traffic` (`shape`: steady/spiky/scheduled, `rps`, `peak_rps`), `internet_egress`, `max_duration_seconds`, `port` |
| `data_stores[]` | `engine` (postgres, mysql, redis, dynamodb, s3), `size_gb`, `read_ratio` |
| `nfr` | `availability` (99.5/99.9/99.95/99.99), `rto_minutes`, `rpo_minutes`, `compliance` (none/soc2/pci/hipaa-like), `data_residency`, optional `regional_dr` |
| `budget` | `monthly_usd` |
| `environments[]` | `name`, `cidr`, `primary`, `account_id`, overrides: `availability`, `rto_minutes`, `rpo_minutes`, `compliance`, `monthly_budget_usd`, `traffic_scale`, `az_count` |
| `org` | `name`, `naming` (`{org}-{project}-{env}-{component}`), `mandatory_tags`, `accounts` (single/multi), `github_repository` |
| `team` | `runs_kubernetes`, `size` |

Validation catches contradictions before any design work, with the path and a hint:

```text
error: workloads[0].traffic.peak_rps: spiky traffic needs peak_rps
  hint: the burst size decides between scale-to-zero and pre-provisioned capacity
error: environments[1].cidr: 10.10.0.0/17 overlaps environments[0] (10.10.0.0/16); overlapping VPCs cannot be peered or attached to a Transit Gateway
error: environments[1].az_count: RPO 0 needs synchronous replication to a second AZ, but az_count is 1
  hint: raise az_count to 2, or accept an RPO of 5 minutes (point-in-time recovery)
```

Other checks: Fargate CPU/memory combinations, residency must include the home region and the DR region,
ELB names within 32 characters after naming expansion, RFC 1918 CIDRs between /16 and /22, one primary
environment, distinct account ids in multi-account setups, public workers, and more.

## Decisions

| Rule | Options | Reads (abridged) |
|---|---|---|
| `az-layout` | 1-az, 2-az, 3-az | availability, RPO, `az_count` override |
| `compute-platform` | lambda, ecs-fargate, eks (none without compute workloads) | traffic shape/burst, duration, service count, team k8s maturity, availability |
| `async-jobs` | none, sqs-with-dlq, eventbridge-scheduler, sqs-and-scheduler | worker/batch workloads, durations |
| `nat-egress` | none, single, per-az | egress needs, availability, budget posture |
| `database` | rds-single-az, rds-multi-az, aurora-single-instance, aurora-multi-az, aurora-serverless-v2, dynamodb | engine, size, read ratio, traffic, availability, RTO, RPO |
| `cache` | none, elasticache-valkey, elasticache-serverless | read QPS, read ratio, redis stores |
| `edge` | alb, alb-waf, internal-alb, api-gateway-http, api-gateway-rest-waf, cloudfront-* combinations | exposure, compliance, availability, compute |
| `encryption` | aws-managed, cmk | compliance |
| `vpc-endpoints` | gateway-only, gateway-and-interface | compliance, egress, engines |
| `backup-dr` | native-pitr, aws-backup, aws-backup-cross-region, warm-standby | availability, RPO, `regional_dr`, residency, compliance |
| `observability` | cloudwatch-baseline, cloudwatch-enhanced, managed-prometheus | availability, compliance, compute |
| `security-baseline` | foundational, standard, compliance | compliance, account strategy |
| `state-layout` | per-env-per-layer (alternatives such as one state per env are recorded as rejected) | environments, accounts |
| `cross-layer-wiring` | ssm-parameters, remote-state | accounts |

Notable behaviours:

- **Availability is checked, not assumed.** The request-path composite of published SLAs (ALB x compute x
  database) is compared with the target. "Tight" and "unmet" results are reported as risks, not hidden.
- **Lambda is ruled out at 99.95%+**: the API Gateway and Lambda SLAs chain to 99.90%.
- **Alarm thresholds come from the SLO.** The 5xx alarm fires at a 14.4x burn rate of the monthly error
  budget (2% of the budget in an hour).
- **Postures.** The engine first designs the *preferred* architecture. If that is over budget, it retries a
  *lean* posture that still meets every NFR (e.g. a single NAT gateway when availability allows it). If
  that still does not fit, it searches combinations of relaxations (availability steps, RPO 5/60 min,
  RTO 15/60 min, dropping regional DR), keeps only those that save money, removes dominated ones, and
  presents the smallest relaxations that fit next to the raise-the-budget option.
- **Policy is data.** Thresholds such as `eks_min_services`, `lambda_min_burst_factor`, `rps_per_vcpu`
  and `cache_min_read_qps` live in `Policy` and can be overridden with `--policy policy.yaml`.

Adding a rule means implementing `Rule` (id, options, reads, depends_on, `decide`) and registering it in
`engine::rules::standard()`. The registry orders it, the engine checks its drivers and options, and the
renderers and `explain` pick it up automatically.

## Outputs

### `infragen plan`

Terminal report (decisions, drivers, cost delta vs cheapest alternative, availability check, per-env
differences, infeasibility options), plus with `--out`: MADR 4 ADRs (`adr/NNNN-<decision>.md` with drivers,
options, consequences, cost table, pros/cons, other environments), `architecture.md` (Mermaid),
`cost.md` (per environment, per layer, per component, with the price table version and date) and
`plan.json`. Exit code 2 when infeasible.

### `infragen generate`

```text
infra/
  bootstrap/<account>/       state bucket (versioned, encrypted, TLS-only) + GitHub OIDC plan/apply roles
  modules/                   network (terraform-aws-modules/vpc 6.9.0), eks (terraform-aws-modules/eks 21.30.2),
                             rds, aurora, rds-proxy, cache, sqs-queue, backup, kms-keys, security-baseline,
                             alb, waf, api-gateway, static-site, ecs-cluster, ecs-service, lambda-function,
                             observability, ssm-outputs, state-bucket, github-oidc
  live/<env>/<layer>/        security-baseline -> network -> data -> edge -> platform -> observability
    backend.tf               S3 backend, key <env>/<layer>/terraform.tfstate, use_lockfile = true (no DynamoDB)
    providers.tf             default_tags (mandatory org tags + Layer), allowed_account_ids
    main.tf variables.tf outputs.tf versions.tf
    terraform.tfvars         the decisions, as values
    README.md                decisions behind the layer, SSM inputs/outputs, placeholders to fill
  docs/                      ADRs, architecture.md, cost.md
  .github/workflows/terraform.yml
  .tflint.hcl
```

Design choices:

- **Static HCL, generated values.** Layer code is assembled from fragments under
  `crates/infragen-terraform/assets` that are validated once. Everything environment-specific is in
  `terraform.tfvars`, written by an HCL writer that reproduces `terraform fmt` alignment exactly. Reviewing
  an environment means reading a few small tfvars files.
- **Edge before platform.** ECS services register with target groups that must already be attached to a
  listener, so the edge layer owns the ALB and target groups and the platform layer attaches to them.
- **SSM wiring** (`/<org>/<project>/<env>/<layer>/<key>`), justified in its own ADR. Consumers need
  `ssm:GetParameter` on one path rather than read access to another layer's whole state.
- **Single vs multi-account.** In a shared account only the primary environment manages account singletons
  (CloudTrail, GuardDuty, Config, Security Hub). With one account per environment, each gets its own
  bootstrap and baseline.
- **Secure by default.** Encryption at rest everywhere (CMKs when the encryption ADR says so). TLS enforced on
  databases, queues and buckets. Databases and caches sit in isolated subnets with no internet route and accept
  only workload security groups. Master passwords live in Secrets Manager (`manage_master_user_password`), never
  in state. IMDSv2 is required with hop limit 1. Each workload has one least-privilege role with scoped
  statements. Default security groups are locked down and VPC flow logs are on.
- **CI.** fmt, validate, and tflint run on every PR, followed by a plan per environment and layer posted as a
  PR comment. On merge, apply runs per environment in order, gated by GitHub Environment approvals. AWS access
  uses OIDC roles (plan roles read-only; apply roles may only manage IAM roles with the project's name
  prefixes). There are no static keys.

### `infragen import`

The `Inventory` trait returns a typed `Snapshot` built from AWS API response shapes. `FixtureInventory`
reads an `aws.json` file whose keys are `service:Operation`, the same convention as the
[scenario catalog](scenarios/SCHEMA.md). `LiveInventory` is a stub. The importer then does three things:

- It groups resources by `Environment` tag and layer into `import/<env>/<layer>/`, the same layout as `live/`.
  Untagged resources go to `unassigned` and are flagged.
- It emits `import {}` blocks with each type's id format (for example `cluster/service` for ECS, the queue URL
  for SQS, `sgr-` ids for security group rules), plus skeletons that reference each other inside a scope.
- It flags **unsafe** settings: a public or unencrypted database, SSH or Postgres open to `0.0.0.0/0`,
  IMDSv1, a bucket without a public access block, no CloudTrail, a deprecated Lambda runtime, plain HTTP
  listeners, and more. It also flags **drift-prone** settings: unmanaged master passwords (`ignore_changes`),
  autoscaled ECS counts, Lambda code deployed by pipelines, provisioned DynamoDB capacity, aws-auth
  ConfigMap authentication, and the default tags the first apply will add.

The generated import directories also pass `terraform validate`.

## Validation results

`scripts/validate-generated.sh` generates every scenario variant, the documented example and the brownfield
import. It runs `terraform fmt -check -recursive`, then `terraform init -backend=false` and
`terraform validate` on every root module, serially by default (`JOBS=n` to parallelise; many concurrent
AWS provider processes can time out their plugin handshake on a laptop). Pass variant names to check a subset.

Last run (Terraform 1.17.3, hashicorp/aws 6.75.0): `fmt -check` was clean, and **105/105 root modules passed `init` +
`validate`**. That covers all six variants (the contradictory one with an accepted option), the example, bootstraps
and the brownfield import. Earlier parallel runs failed only with AWS provider plugin start-up timeouts, never with
HCL errors. tflint and plan are left to CI, because plan needs credentials. The same check is
wired into `cargo test` as an ignored test:
`cargo test -p infragen-terraform -- --ignored`.

## Scenarios covered

The fixtures live in
[`scenarios/architecture/web-app-with-db`](scenarios/architecture/web-app-with-db/scenario.yaml)
(`consumers: [infragen]`), a copy of one scenario from a larger shared catalog (format in
[`scenarios/SCHEMA.md`](scenarios/SCHEMA.md)). Each variant has a `requirements.yaml` and an `expected.json` with the catalog
fields plus `expected_decisions`, `expected_drivers`, `red_herring_inputs` and `expected_feasibility`.

| Variant | Expected architecture (`root_cause_category`) | Red herring it must ignore |
|---|---|---|
| `startup-low-budget` | `ecs-fargate-single-nat-rds-single-az` | residency allows us-west-2; 3x diurnal peak is not "spiky" |
| `high-availability` | `multi-az-aurora-per-az-nat-cross-region-backup` | the big budget could buy a warm standby nobody asked for |
| `regulated-pci` | `pci-segmented-cmk-waf-private-endpoints` | the team runs Kubernetes |
| `spiky-event-traffic` | `lambda-aurora-serverless-v2` | 99.9% (met by every platform); DynamoDB would be cheaper |
| `team-runs-kubernetes` | `eks-multi-service-platform` | SOC 2 drives audit controls, not EKS vs ECS |
| `contradictory-requirements` | `infeasible-budget-for-nfrs` | a single-AZ database would fit the budget and silently break RPO 0 |

`crates/infragen-core/tests/scenarios.rs` asserts, for every variant:

- the expected decisions;
- the cited drivers;
- that red-herring inputs drive nothing;
- that `must_cite_evidence` appears in the reasoning;
- the expected feasibility, and that accepting a fitting option yields a feasible plan;
- that the feasible variants produce pairwise different architectures;
- that non-primary environments keep platform parity.

`crates/infragen-terraform/tests` cover the following:

- the generated layout and state isolation;
- that every `terraform.tfvars` matches its layer's declared variables;
- decisions flowing into tfvars;
- secure defaults;
- CI and OIDC;
- single- vs multi-account baselines;
- refusal to generate for an infeasible plan;
- the brownfield fixture.

## Development

```bash
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test                                   # unit, scenario, generator, import and CLI tests; no AWS, no terraform
scripts/validate-generated.sh                # terraform fmt/init/validate on everything generated
infragen schema --out schema/infra.schema.json   # after changing the spec model (a test checks it is current)
```

## Roadmap

These are stubbed or not yet implemented:

- **Live brownfield discovery** (`LiveInventory`) through the AWS SDK with a read-only role. Today it only
  runs from fixtures. Security group rules, Lambda code and ECS network configuration still need
  `terraform plan -generate-config-out` to complete the skeletons.
- **Warm standby / multi-region active.** The `warm-standby` backup option is priced and explained, but the
  cross-region replica (Aurora Global Database) and Route 53 failover are not generated yet.
- **Internal service-to-service traffic on ECS** (Service Connect). Today only services behind the
  front door get a load balancer.
- **EKS workloads.** Terraform creates the cluster, node group, Pod Identity roles and ALB target groups.
  Helm and GitOps manifests, including the AWS Load Balancer Controller TargetGroupBinding, are not generated.
- **Mock-provider plans** (`terraform test` with `mock_provider`) to check tfvars values against
  resource logic without credentials.
- **More engines and edges**: OpenSearch, MSK, CloudFront in front of the API with a global WAF, and
  ElastiCache data tiering.
- **Price table refresh** from the AWS Price List API. Today the table is versioned and dated by hand.
- **Policy-as-code gate** on the generated plan (for example conftest/OPA) in CI.

## License

[MIT](LICENSE)
