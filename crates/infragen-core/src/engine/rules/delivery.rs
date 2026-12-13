//! Delivery rules: Terraform state layout and cross-layer wiring.

use crate::engine::Context;
use crate::engine::architecture::Architecture;
use crate::engine::decision::{Decision, Input};
use crate::engine::registry::{Parity, Rule};
use crate::layer::Layer;
use crate::spec::AccountStrategy;

/// State bucket name for an environment's account.
pub fn state_bucket(org: &str, project: &str, account_id: &str, region: &str) -> String {
    format!("{org}-{project}-tfstate-{account_id}-{region}")
}

#[derive(Debug)]
pub struct StateLayout;

impl Rule for StateLayout {
    fn id(&self) -> &'static str {
        "state-layout"
    }
    fn title(&self) -> &'static str {
        "Terraform state layout"
    }
    fn question(&self) -> &'static str {
        "How is Terraform state split and stored?"
    }
    fn options(&self) -> &'static [&'static str] {
        &["per-env-per-layer"]
    }
    fn reads(&self) -> &'static [Input] {
        &[Input::Accounts, Input::Environments, Input::Region]
    }
    fn parity(&self) -> Parity {
        Parity::Pinned
    }

    fn decide(&self, ctx: &Context<'_>, arch: &mut Architecture) -> Decision {
        let req = ctx.req;
        let bucket = state_bucket(&req.org.name, &req.project, &req.account_id, &req.region);
        arch.state.bucket = bucket.clone();
        arch.state.key_pattern = "<env>/<layer>/terraform.tfstate".to_owned();
        let layers: Vec<&str> = Layer::ALL.iter().map(|l| l.as_str()).collect();
        let n_env = req.environments.len();
        Decision::new(self.id(), self.title())
            .choose(
                "per-env-per-layer",
                format!("One state per environment and layer ({} states) in S3 with native locking", n_env * Layer::ALL.len()),
            )
            .driver(
                Input::Environments,
                format!("{n_env} environment(s)"),
                "each environment is isolated; a plan in dev can never touch prod state",
            )
            .driver(
                Input::Accounts,
                req.accounts,
                match req.accounts {
                    AccountStrategy::Single => "one state bucket in the shared account, keys prefixed by environment",
                    AccountStrategy::Multi => "a state bucket in each environment's account: no cross-account state access at all",
                },
            )
            .because(format!(
                "Layers ({}) are applied in that order and each has its own state, so a change to an alarm cannot block (or break) a database change, plans stay fast, and CI roles can be scoped per layer. State lives in `{bucket}` (versioned, KMS-encrypted, TLS-only, public access blocked) under `<env>/<layer>/terraform.tfstate`. Locking uses S3 conditional writes (`use_lockfile = true`, GA since Terraform 1.11), so no DynamoDB lock table is needed.",
                layers.join(" -> ")
            ))
            .reject("single-state-per-env", None, "every plan refreshes every resource; one broken resource blocks all changes; permissions cannot be split by layer")
            .reject("terraform-workspaces", None, "workspaces share one backend and one set of credentials; nothing stops an apply in the wrong workspace, and per-env differences turn into ternaries")
            .reject("terragrunt", None, "solves backend boilerplate with an extra tool and DSL; infragen generates that boilerplate, so plain Terraform stays readable")
            .reject("dynamodb-lock-table", None, "superseded by S3 native locking; the DynamoDB-based locking arguments are deprecated")
            .note("Bootstrap the state bucket and CI roles once with `bootstrap/` (local state), then every layer uses the S3 backend.")
    }
}

#[derive(Debug)]
pub struct CrossLayerWiring;

impl Rule for CrossLayerWiring {
    fn id(&self) -> &'static str {
        "cross-layer-wiring"
    }
    fn title(&self) -> &'static str {
        "Cross-layer wiring"
    }
    fn question(&self) -> &'static str {
        "How do layers consume each other's outputs?"
    }
    fn options(&self) -> &'static [&'static str] {
        &["ssm-parameters", "remote-state"]
    }
    fn reads(&self) -> &'static [Input] {
        &[Input::Accounts]
    }
    fn depends_on(&self) -> &'static [&'static str] {
        &["state-layout"]
    }
    fn parity(&self) -> Parity {
        Parity::Pinned
    }

    fn decide(&self, ctx: &Context<'_>, arch: &mut Architecture) -> Decision {
        let req = ctx.req;
        arch.state.wiring = "ssm-parameters".to_owned();
        let prefix = format!("/{}/{}/{}", req.org.name, req.project, req.env);
        Decision::new(self.id(), self.title())
            .choose("ssm-parameters", format!("Producers publish outputs to SSM Parameter Store under {prefix}/<layer>/<name>"))
            .driver(
                Input::Accounts,
                req.accounts,
                "parameters live in the same account as the resources they describe, so consumers never need cross-account or state-bucket access",
            )
            .because("Each layer publishes the values other layers need (VPC id, subnet ids, security groups, key ARNs, endpoints) as SSM parameters and reads what it needs with `data \"aws_ssm_parameter\"`. The parameter names are an explicit, documented contract between layers. Consumers need `ssm:GetParameter` on one path instead of read access to another layer's entire state file, which can contain secrets.")
            .because("Applications and scripts can read the same parameters, so the contract is not Terraform-only. Standard parameters are free.")
            .reject(
                "remote-state",
                None,
                "terraform_remote_state needs read access to the producer's whole state (including any secrets in it), couples consumers to the backend layout, and offers no contract beyond whatever outputs exist today",
            )
            .reject("tag-based-lookups", None, "data sources filtered by tags are implicit and fail silently (or ambiguously) when tags drift")
            .risk("A consumer plan fails if the producer layer has not been applied yet: apply layers in order (the CI workflow does).")
            .note(format!("Parameter prefix: {prefix}"))
    }
}
