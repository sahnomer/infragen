//! `infragen`: requirements in, explained architecture and layered Terraform out.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context as _, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use infragen_core::engine::{Engine, Plan, Policy};
use infragen_core::pricing::PriceTable;
use infragen_core::render::{adr, cost, explain, mermaid, report};
use infragen_core::spec::{self, InfraSpec};
use infragen_terraform::brownfield;

/// Exit code when the requirements cannot be met within budget.
const EXIT_INFEASIBLE: u8 = 2;

#[derive(Debug, Parser)]
#[command(
    name = "infragen",
    version,
    about = "One request, many correct architectures: turns infrastructure intent into explained decisions and layered Terraform"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Format {
    Text,
    Json,
}

#[derive(Debug, clap::Args)]
struct EngineArgs {
    /// Price table (JSON) instead of the embedded, dated one.
    #[arg(long)]
    prices: Option<PathBuf>,
    /// Engine policy thresholds (YAML) instead of the defaults.
    #[arg(long)]
    policy: Option<PathBuf>,
    /// Accept a remediation option offered for an infeasible plan.
    #[arg(long = "accept-option", value_name = "ID")]
    accept_option: Option<String>,
    /// Date stamped into ADRs (YYYY-MM-DD, default: today).
    #[arg(long)]
    date: Option<String>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Validate an infra.yaml and report errors and warnings.
    Validate { spec: PathBuf },
    /// Print the JSON Schema for infra.yaml.
    Schema {
        /// Write to a file instead of stdout.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Decide the architecture: report, ADRs, diagram and cost estimate.
    Plan {
        spec: PathBuf,
        /// Also write docs (adr/, architecture.md, cost.md, plan.json) here.
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
        #[command(flatten)]
        engine: EngineArgs,
    },
    /// Generate layered Terraform (modules/, live/<env>/<layer>/, bootstrap/, CI).
    Generate {
        spec: PathBuf,
        #[arg(long)]
        out: PathBuf,
        /// Skip docs/ (ADRs, diagram, cost estimate).
        #[arg(long)]
        no_docs: bool,
        #[command(flatten)]
        engine: EngineArgs,
    },
    /// Explain a decision rule: its inputs and reasoning (for a spec, if given).
    Explain {
        decision: String,
        #[arg(long)]
        spec: Option<PathBuf>,
        /// Environment to explain (default: the primary).
        #[arg(long)]
        env: Option<String>,
        #[command(flatten)]
        engine: EngineArgs,
    },
    /// List the decision rules, in evaluation order, with the inputs they read.
    Rules,
    /// Adopt existing resources: import {} blocks, skeletons per layer, findings.
    Import {
        /// Offline inventory (aws.json, `service:Operation` shapes).
        #[arg(long, conflicts_with = "live")]
        fixture: Option<PathBuf>,
        /// Discover live through the AWS SDK (not implemented: never calls AWS).
        #[arg(long)]
        live: bool,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
    },
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<ExitCode> {
    match cli.command {
        Command::Validate { spec } => validate(&spec),
        Command::Schema { out } => {
            let schema = serde_json::to_string_pretty(&spec::json_schema())? + "\n";
            match out {
                Some(path) => write(&path, &schema)?,
                None => print!("{schema}"),
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Plan {
            spec,
            out,
            format,
            engine,
        } => plan_cmd(&spec, out.as_deref(), format, &engine),
        Command::Generate {
            spec,
            out,
            no_docs,
            engine,
        } => generate_cmd(&spec, &out, no_docs, &engine),
        Command::Explain {
            decision,
            spec,
            env,
            engine,
        } => explain_cmd(&decision, spec.as_deref(), env.as_deref(), &engine),
        Command::Rules => {
            let registry = infragen_core::engine::rules::standard();
            let ordered = registry.ordered().map_err(|e| anyhow::anyhow!("{e}"))?;
            for rule in ordered {
                println!("{:<20} {}", rule.id(), rule.question());
                println!("{:<20} options: {}", "", rule.options().join(" | "));
                println!(
                    "{:<20} reads:   {}\n",
                    "",
                    rule.reads()
                        .iter()
                        .map(|i| i.path())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            Ok(ExitCode::SUCCESS)
        }
        Command::Import {
            fixture,
            live,
            out,
            format,
        } => import_cmd(fixture.as_deref(), live, out.as_deref(), format),
    }
}

fn validate(path: &Path) -> Result<ExitCode> {
    match InfraSpec::load(path) {
        Ok(loaded) => {
            for w in &loaded.warnings {
                println!("{w}");
            }
            println!(
                "{}: valid ({} environment(s), {} warning(s))",
                path.display(),
                loaded.spec.environments.len(),
                loaded.warnings.len()
            );
            Ok(ExitCode::SUCCESS)
        }
        Err(spec::SpecError::Invalid { report }) => {
            print!("{report}");
            println!("{}: {} error(s)", path.display(), report.errors().count());
            Ok(ExitCode::FAILURE)
        }
        Err(e) => Err(e.into()),
    }
}

/// Loads, plans and (optionally) accepts a remediation option.
fn load_and_plan(path: &Path, args: &EngineArgs) -> Result<(InfraSpec, Plan, Engine)> {
    let loaded = InfraSpec::load(path)?;
    for w in &loaded.warnings {
        eprintln!("{w}");
    }
    let prices = match &args.prices {
        Some(p) => PriceTable::load(p)?,
        None => PriceTable::embedded(),
    };
    let policy = match &args.policy {
        Some(p) => Policy::load(p)?,
        None => Policy::default(),
    };
    let engine = Engine::new(prices, policy);
    let plan = engine.plan(&loaded.spec)?;
    match &args.accept_option {
        Some(id) => {
            let (spec, plan) = engine
                .accept(&loaded.spec, &plan, id)
                .with_context(|| format!("accepting option `{id}`"))?;
            Ok((spec, plan, engine))
        }
        None => Ok((loaded.spec, plan, engine)),
    }
}

fn plan_cmd(
    path: &Path,
    out: Option<&Path>,
    format: Format,
    args: &EngineArgs,
) -> Result<ExitCode> {
    let (_, plan, _) = load_and_plan(path, args)?;
    match format {
        Format::Text => print!("{}", report::render(&plan)),
        Format::Json => println!("{}", serde_json::to_string_pretty(&plan)?),
    }
    if let Some(dir) = out {
        let date = args.date.clone().unwrap_or_else(today);
        for f in adr::render_all(&plan, &date) {
            write(&dir.join("adr").join(&f.file_name), &f.content)?;
        }
        write(
            &dir.join("architecture.md"),
            &mermaid::markdown(plan.primary(), &plan.project),
        )?;
        write(&dir.join("cost.md"), &cost::markdown(&plan))?;
        write(
            &dir.join("plan.json"),
            &(serde_json::to_string_pretty(&plan)? + "\n"),
        )?;
        eprintln!(
            "wrote ADRs, architecture.md, cost.md and plan.json to {}",
            dir.display()
        );
    }
    Ok(if plan.is_feasible() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(EXIT_INFEASIBLE)
    })
}

fn generate_cmd(path: &Path, out: &Path, no_docs: bool, args: &EngineArgs) -> Result<ExitCode> {
    let (spec, plan, _) = load_and_plan(path, args)?;
    if !plan.is_feasible() {
        print!("{}", report::render(&plan));
        eprintln!(
            "error: refusing to generate Terraform that silently violates the requirements or the budget; pick an option with --accept-option <id>"
        );
        return Ok(ExitCode::from(EXIT_INFEASIBLE));
    }
    let opts = infragen_terraform::Options {
        date: args.date.clone().unwrap_or_else(today),
        docs: !no_docs,
    };
    let output = infragen_terraform::generate(&spec, &plan, &opts)?;
    output.write_to(out)?;
    let roots = output.root_modules();
    println!(
        "generated {} files ({} root modules) in {}",
        output.files.len(),
        roots.len(),
        out.display()
    );
    for env in &plan.environments {
        println!("  {:<10} ~${:.0}/month", env.env, env.monthly_usd);
    }
    println!(
        "next: read {}/README.md, then apply bootstrap/ once and let CI do the rest",
        out.display()
    );
    Ok(ExitCode::SUCCESS)
}

fn explain_cmd(
    id: &str,
    spec: Option<&Path>,
    env: Option<&str>,
    args: &EngineArgs,
) -> Result<ExitCode> {
    let registry = infragen_core::engine::rules::standard();
    let Some(rule) = registry.get(id) else {
        let ids: Vec<&str> = registry.iter().map(|r| r.id()).collect();
        bail!("unknown decision `{id}`; known: {}", ids.join(", "));
    };
    let text = match spec {
        None => explain::explain(rule, None),
        Some(path) => {
            let (_, plan, _) = load_and_plan(path, args)?;
            let env_plan = match env {
                Some(name) => plan
                    .env(name)
                    .with_context(|| format!("no environment `{name}`"))?,
                None => plan.primary(),
            };
            explain::explain(rule, Some(env_plan))
        }
    };
    print!("{text}");
    Ok(ExitCode::SUCCESS)
}

fn import_cmd(
    fixture: Option<&Path>,
    live: bool,
    out: Option<&Path>,
    format: Format,
) -> Result<ExitCode> {
    let inventory: Box<dyn brownfield::Inventory> = match (fixture, live) {
        (Some(path), _) => Box::new(brownfield::FixtureInventory::from_path(path)?),
        (None, true) => Box::new(brownfield::LiveInventory::default()),
        (None, false) => {
            bail!("pass --fixture <aws.json> (or --live, which is not implemented yet)")
        }
    };
    let snapshot = inventory.snapshot()?;
    let plan = brownfield::import::plan(&snapshot);
    match format {
        Format::Json => println!("{}", serde_json::to_string_pretty(&plan.findings)?),
        Format::Text => {
            println!(
                "{}: {} resource(s) to adopt in account {} ({})",
                inventory.source(),
                plan.resources.len(),
                plan.account_id,
                plan.region
            );
            for layer in infragen_core::layer::Layer::ALL {
                let n = plan.count(layer);
                if n > 0 {
                    println!("  {:<18} {n}", layer.as_str());
                }
            }
            println!("\nfindings:");
            for f in &plan.findings {
                println!(
                    "  [{:<8}] {:<11} {}: {}",
                    f.severity, f.kind, f.resource, f.message
                );
            }
        }
    }
    if let Some(dir) = out {
        let output = brownfield::import::render(&plan, &inventory.source());
        output.write_to(dir)?;
        eprintln!(
            "wrote import/ ({} files) to {}",
            output.files.len(),
            dir.display()
        );
    }
    let critical = plan
        .findings
        .iter()
        .any(|f| f.severity == brownfield::Severity::Critical);
    Ok(if critical {
        ExitCode::from(3)
    } else {
        ExitCode::SUCCESS
    })
}

fn write(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("creating {}", parent.display()))?;
    }
    std::fs::write(path, content).with_context(|| format!("writing {}", path.display()))
}

/// Today's date (UTC) as YYYY-MM-DD, without a date-time dependency.
fn today() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (y, m, d) = civil_from_days((secs / 86_400) as i64);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Howard Hinnant's days-from-civil inverse.
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(20_797), (2026, 12, 10));
    }

    #[test]
    fn cli_parses() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }
}
