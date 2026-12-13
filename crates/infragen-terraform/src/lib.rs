//! Layered Terraform generation and brownfield import for infragen.
//!
//! Output layout:
//!
//! ```text
//! <out>/
//!   modules/<name>/                 thin, opinionated wrappers (community modules pinned)
//!   live/<env>/<layer>/             one root module + state per environment and layer
//!   bootstrap/<account>/            state bucket + GitHub OIDC roles (local state)
//!   docs/                           ADRs, architecture diagram, cost estimate
//!   .github/workflows/terraform.yml fmt / validate / tflint / plan on PR, apply on merge
//!   .tflint.hcl
//! ```

pub mod brownfield;
mod ci;
mod docs;
pub mod hcl;
pub mod layers;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use include_dir::{Dir, include_dir};
use infragen_core::engine::Plan;
use infragen_core::layer::Layer;
use infragen_core::spec::InfraSpec;

use crate::hcl::{Body, Value};
use crate::layers::{EnvContext, LayerPlan};

static ASSETS: Dir<'static> = include_dir!("$CARGO_MANIFEST_DIR/assets");

/// Generation failures.
#[derive(Debug, thiserror::Error)]
pub enum GenerateError {
    #[error(
        "the plan is infeasible: {0}. Re-run with --accept-option <id> to accept one of the proposed trade-offs"
    )]
    Infeasible(String),
    #[error("missing embedded asset {0}")]
    MissingAsset(String),
    #[error("cannot write {path}: {source}")]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// A file to write, relative to the output directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedFile {
    pub path: PathBuf,
    pub content: String,
}

/// Everything `infragen generate` produces.
#[derive(Debug, Clone, Default)]
pub struct Output {
    pub files: Vec<GeneratedFile>,
}

impl Output {
    fn add(&mut self, path: impl Into<PathBuf>, content: impl Into<String>) {
        self.files.push(GeneratedFile {
            path: path.into(),
            content: content.into(),
        });
    }

    pub fn get(&self, path: &str) -> Option<&GeneratedFile> {
        self.files.iter().find(|f| f.path == Path::new(path))
    }

    /// Root module directories (each needs its own `terraform init`).
    pub fn root_modules(&self) -> Vec<PathBuf> {
        let mut dirs: BTreeSet<PathBuf> = BTreeSet::new();
        for f in &self.files {
            if f.path.file_name().is_some_and(|n| n == "backend.tf")
                && let Some(parent) = f.path.parent()
            {
                dirs.insert(parent.to_path_buf());
            }
        }
        dirs.into_iter().collect()
    }

    pub fn write_to(&self, dir: &Path) -> Result<(), GenerateError> {
        for f in &self.files {
            let path = dir.join(&f.path);
            let write = || -> std::io::Result<()> {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&path, &f.content)
            };
            write().map_err(|source| GenerateError::Write {
                path: path.clone(),
                source,
            })?;
        }
        Ok(())
    }
}

/// Generation options.
#[derive(Debug, Clone)]
pub struct Options {
    /// Date stamped into ADRs.
    pub date: String,
    /// Also write ADRs, the diagram and the cost estimate under `docs/`.
    pub docs: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            date: "1970-01-01".into(),
            docs: true,
        }
    }
}

/// Generates the Terraform tree for a feasible (or accepted) plan.
pub fn generate(spec: &InfraSpec, plan: &Plan, opts: &Options) -> Result<Output, GenerateError> {
    if !plan.is_feasible() {
        let env = plan
            .environments
            .iter()
            .find(|e| !e.feasibility.is_feasible())
            .map_or("", |e| e.env.as_str());
        return Err(GenerateError::Infeasible(format!(
            "environment `{env}` cannot meet its NFRs within budget"
        )));
    }
    let mut out = Output::default();
    let mut used_modules: BTreeSet<String> =
        ["state-bucket", "github-oidc"].map(str::to_owned).into();
    let mut env_layers: Vec<(String, Vec<Layer>)> = Vec::new();

    for env in &plan.environments {
        let ctx = EnvContext::new(env);
        let layers = ctx.layers();
        env_layers.push((env.env.clone(), layers.iter().map(|l| l.layer).collect()));
        for layer in &layers {
            let dir = format!("live/{}/{}", env.env, layer.layer);
            for (name, content) in assemble(&ctx, layer)? {
                used_modules.extend(module_refs(&content));
                out.add(format!("{dir}/{name}"), content);
            }
            out.add(
                format!("{dir}/README.md"),
                docs::layer_readme(&ctx, layer, &layers),
            );
        }
    }

    for module in &used_modules {
        let dir = ASSETS
            .get_dir(format!("modules/{module}"))
            .ok_or_else(|| GenerateError::MissingAsset(format!("modules/{module}")))?;
        for file in dir.files() {
            let name = file
                .path()
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            out.add(
                format!("modules/{module}/{name}"),
                file.contents_utf8().unwrap_or_default(),
            );
        }
    }

    for (group, envs) in bootstrap_groups(plan) {
        out.add(format!("bootstrap/{group}/main.tf"), bootstrap(spec, &envs));
        out.add(format!("bootstrap/{group}/backend.tf"), local_backend());
    }

    out.add(
        ".github/workflows/terraform.yml",
        ci::workflow(spec, plan, &env_layers),
    );
    out.add(".tflint.hcl", ci::TFLINT);
    out.add(".gitignore", GITIGNORE);
    out.add("README.md", docs::root_readme(spec, plan, &env_layers));

    if opts.docs {
        use infragen_core::render::{adr, cost, mermaid};
        for f in adr::render_all(plan, &opts.date) {
            out.add(format!("docs/adr/{}", f.file_name), f.content);
        }
        out.add(
            "docs/architecture.md",
            mermaid::markdown(plan.primary(), &plan.project),
        );
        out.add("docs/cost.md", cost::markdown(plan));
    }
    Ok(out)
}

/// Builds the files of one live layer from its fragments.
fn assemble(
    ctx: &EnvContext<'_>,
    layer: &LayerPlan,
) -> Result<Vec<(String, String)>, GenerateError> {
    let mut main = String::new();
    let mut variables = asset("layers/_shared/base/variables.tf")?;
    let mut outputs = String::new();
    for frag in &layer.fragments {
        for (kind, buf) in [
            ("main.tf", &mut main),
            ("variables.tf", &mut variables),
            ("outputs.tf", &mut outputs),
        ] {
            if let Some(file) = ASSETS.get_file(format!("layers/{frag}/{kind}")) {
                let text = file.contents_utf8().unwrap_or_default();
                if !buf.is_empty() {
                    buf.push('\n');
                }
                if kind == "main.tf" {
                    buf.push_str(&format!(
                        "# --- {frag} {}\n",
                        "-".repeat(70usize.saturating_sub(frag.len()))
                    ));
                }
                buf.push_str(text);
            }
        }
    }
    let mut versions = asset("layers/_shared/base/versions.tf")?;
    if layer.needs_archive_provider {
        versions = versions.replace(
            "      version = \"~> 6.0\"\n    }\n",
            "      version = \"~> 6.0\"\n    }\n    archive = {\n      source  = \"hashicorp/archive\"\n      version = \"~> 2.7\"\n    }\n",
        );
    }
    let mut files = vec![
        ("versions.tf".to_owned(), versions),
        (
            "providers.tf".to_owned(),
            asset("layers/_shared/base/providers.tf")?,
        ),
        ("backend.tf".to_owned(), backend(ctx, layer.layer)),
        ("main.tf".to_owned(), main),
        ("variables.tf".to_owned(), variables),
        ("terraform.tfvars".to_owned(), layer.tfvars.to_file()),
    ];
    if !outputs.is_empty() {
        files.push(("outputs.tf".to_owned(), outputs));
    }
    Ok(files)
}

fn asset(path: &str) -> Result<String, GenerateError> {
    ASSETS
        .get_file(path)
        .and_then(|f| f.contents_utf8())
        .map(str::to_owned)
        .ok_or_else(|| GenerateError::MissingAsset(path.to_owned()))
}

/// Module names referenced as `source = "../../../modules/<name>"`.
fn module_refs(hcl: &str) -> Vec<String> {
    hcl.lines()
        .filter_map(|l| l.split("/modules/").nth(1))
        .filter_map(|rest| rest.split('"').next())
        .map(str::to_owned)
        .collect()
}

fn backend(ctx: &EnvContext<'_>, layer: Layer) -> String {
    Body::new()
        .comment("One state per environment and layer; S3 native locking (no DynamoDB table).")
        .block(
            "terraform",
            &[],
            Body::new().block(
                "backend",
                &["s3"],
                Body::new()
                    .attr("bucket", ctx.state_bucket.as_str())
                    .attr(
                        "key",
                        format!("{}/{}/terraform.tfstate", ctx.env.env, layer),
                    )
                    .attr("region", ctx.region.as_str())
                    .attr("encrypt", true)
                    .attr("use_lockfile", true),
            ),
        )
        .to_file()
}

fn local_backend() -> String {
    Body::new()
        .comment(
            "Bootstrap creates the state bucket, so it starts with local state. After the first",
        )
        .comment(
            "apply, move this state into the bucket: replace this block with an s3 backend and",
        )
        .comment("run `terraform init -migrate-state`.")
        .block(
            "terraform",
            &[],
            Body::new().block("backend", &["local"], Body::new()),
        )
        .to_file()
}

/// Accounts that need a bootstrap: one per distinct account (single-account: `shared`).
fn bootstrap_groups(plan: &Plan) -> Vec<(String, Vec<&infragen_core::engine::EnvPlan>)> {
    let mut groups: Vec<(String, Vec<&infragen_core::engine::EnvPlan>)> = Vec::new();
    for env in &plan.environments {
        let account = &env.requirements.account_id;
        if let Some((_, envs)) = groups
            .iter_mut()
            .find(|(_, envs)| &envs[0].requirements.account_id == account)
        {
            envs.push(env);
        } else {
            groups.push((String::new(), vec![env]));
        }
    }
    let single = groups.len() == 1;
    for (name, envs) in &mut groups {
        *name = if single {
            "shared".into()
        } else {
            envs.iter()
                .map(|e| e.env.as_str())
                .collect::<Vec<_>>()
                .join("-")
        };
    }
    groups
}

fn bootstrap(spec: &InfraSpec, envs: &[&infragen_core::engine::EnvPlan]) -> String {
    let first = envs[0];
    let ctx = EnvContext::new(first);
    let tags: Vec<(String, Value)> = ctx
        .tags
        .iter()
        .filter(|(k, _)| k != "Environment")
        .map(|(k, v)| (k.clone(), Value::str(v)))
        .chain([("Layer".to_owned(), Value::str("bootstrap"))])
        .collect();
    let env_names: Vec<String> = envs.iter().map(|e| e.env.clone()).collect();
    let prefixes: Vec<String> = envs
        .iter()
        .map(|e| e.requirements.name_prefix.clone())
        .collect();
    Body::new()
        .comment(&format!(
            "Bootstrap for account {} ({}): Terraform state bucket and GitHub OIDC roles.",
            ctx.account_id,
            env_names.join(", ")
        ))
        .comment(
            "Apply once, by hand, with administrator credentials; everything else runs from CI.",
        )
        .block(
            "terraform",
            &[],
            Body::new()
                .attr("required_version", ">= 1.10, < 2.0")
                .blank()
                .block(
                    "required_providers",
                    &[],
                    Body::new().attr(
                        "aws",
                        Value::object([
                            ("source", Value::str("hashicorp/aws")),
                            ("version", Value::str("~> 6.0")),
                        ]),
                    ),
                ),
        )
        .blank()
        .block(
            "provider",
            &["aws"],
            Body::new()
                .attr("region", ctx.region.as_str())
                .attr("allowed_account_ids", Value::strs([ctx.account_id.clone()]))
                .blank()
                .block(
                    "default_tags",
                    &[],
                    Body::new().attr("tags", Value::Object(tags)),
                ),
        )
        .blank()
        .block(
            "module",
            &["state_bucket"],
            Body::new()
                .attr("source", "../../modules/state-bucket")
                .blank()
                .attr("bucket_name", ctx.state_bucket.as_str()),
        )
        .blank()
        .block(
            "module",
            &["github_oidc"],
            Body::new()
                .attr("source", "../../modules/github-oidc")
                .blank()
                .attr("repository", spec.org.github_repository())
                .attr("project", format!("{}-{}", ctx.org, ctx.project))
                .attr("environments", Value::strs(env_names))
                .attr("role_name_prefixes", Value::strs(prefixes))
                .attr("state_bucket_arn", Value::raw("module.state_bucket.arn")),
        )
        .blank()
        .block(
            "output",
            &["state_bucket"],
            Body::new().attr("value", Value::raw("module.state_bucket.bucket")),
        )
        .blank()
        .block(
            "output",
            &["plan_role_arns"],
            Body::new().attr("value", Value::raw("module.github_oidc.plan_role_arns")),
        )
        .blank()
        .block(
            "output",
            &["apply_role_arns"],
            Body::new().attr("value", Value::raw("module.github_oidc.apply_role_arns")),
        )
        .to_file()
}

const GITIGNORE: &str = "\
.terraform/
*.tfstate
*.tfstate.*
tfplan
*.tfplan
crash.log
.placeholder-*.zip
";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_refs_are_extracted() {
        let refs = module_refs(
            "  source = \"../../../modules/network\"\n  x = 1\n  source   = \"../../../modules/ssm-outputs\"\n",
        );
        assert_eq!(refs, vec!["network", "ssm-outputs"]);
    }

    #[test]
    fn every_fragment_referenced_by_layers_exists() {
        for frag in [
            "_shared/kms",
            "_shared/network",
            "security-baseline/main",
            "network/main",
            "data/rds",
            "data/aurora",
            "data/cache",
            "data/dynamodb",
            "data/buckets",
            "data/queues",
            "data/backup",
            "edge/alb",
            "edge/api-gateway",
            "edge/waf",
            "edge/static-site",
            "platform/common",
            "platform/ecs",
            "platform/lambda",
            "platform/eks",
            "observability/main",
        ] {
            assert!(
                ASSETS.get_file(format!("layers/{frag}/main.tf")).is_some()
                    || ASSETS
                        .get_file(format!("layers/{frag}/variables.tf"))
                        .is_some(),
                "{frag}"
            );
        }
    }
}
