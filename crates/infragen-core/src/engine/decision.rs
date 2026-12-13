//! The decision record: what was chosen, why, what else was considered, and what it costs.

use std::fmt;

use serde::Serialize;

use crate::pricing::{CostLine, total};

/// A requirement a rule can read. Rules declare the inputs they read up front
/// ([`super::Rule::reads`]); a decision may only cite declared inputs as drivers, which the
/// engine enforces. That makes "which requirement drove this?" a checkable property.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(into = "&'static str")]
pub enum Input {
    WorkloadSet,
    WorkloadType,
    TrafficShape,
    TrafficRps,
    PeakRps,
    Exposure,
    InternetEgress,
    MaxDuration,
    WorkloadSize,
    StoreEngine,
    StoreSize,
    ReadRatio,
    Availability,
    Rto,
    Rpo,
    Compliance,
    DataResidency,
    RegionalDr,
    Budget,
    TeamKubernetes,
    TeamSize,
    Accounts,
    Environments,
    Region,
    AzPin,
}

impl Input {
    /// Path of the input in `infra.yaml`.
    pub fn path(self) -> &'static str {
        match self {
            Self::WorkloadSet => "workloads",
            Self::WorkloadType => "workloads.type",
            Self::TrafficShape => "workloads.traffic.shape",
            Self::TrafficRps => "workloads.traffic.rps",
            Self::PeakRps => "workloads.traffic.peak_rps",
            Self::Exposure => "workloads.exposure",
            Self::InternetEgress => "workloads.internet_egress",
            Self::MaxDuration => "workloads.max_duration_seconds",
            Self::WorkloadSize => "workloads.cpu",
            Self::StoreEngine => "data_stores.engine",
            Self::StoreSize => "data_stores.size_gb",
            Self::ReadRatio => "data_stores.read_ratio",
            Self::Availability => "nfr.availability",
            Self::Rto => "nfr.rto_minutes",
            Self::Rpo => "nfr.rpo_minutes",
            Self::Compliance => "nfr.compliance",
            Self::DataResidency => "nfr.data_residency",
            Self::RegionalDr => "nfr.regional_dr",
            Self::Budget => "budget.monthly_usd",
            Self::TeamKubernetes => "team.runs_kubernetes",
            Self::TeamSize => "team.size",
            Self::Accounts => "org.accounts",
            Self::Environments => "environments",
            Self::Region => "region",
            Self::AzPin => "environments.az_count",
        }
    }
}

impl From<Input> for &'static str {
    fn from(i: Input) -> Self {
        i.path()
    }
}

impl fmt::Display for Input {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.path())
    }
}

/// A requirement that pushed the decision towards the chosen option.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Driver {
    pub input: Input,
    /// The value as the engine saw it, e.g. `99.95%` or `spiky (50x)`.
    pub value: String,
    /// How the value influenced the outcome.
    pub effect: String,
}

/// An option that was considered and rejected.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Alternative {
    pub option: String,
    /// Estimated monthly cost on the same basis as the chosen option, when comparable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monthly_usd: Option<f64>,
    pub rejected_because: String,
}

/// An earlier decision this one built on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DecisionLink {
    pub id: String,
    pub chosen: String,
}

/// One architectural decision.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Decision {
    /// Stable id, equal to the rule id (e.g. `compute-platform`).
    pub id: &'static str,
    pub title: String,
    /// Chosen option slug (e.g. `ecs-fargate`).
    pub chosen: String,
    /// One-line outcome.
    pub summary: String,
    /// Paragraphs of reasoning.
    pub rationale: Vec<String>,
    pub drivers: Vec<Driver>,
    /// Filled in by the engine from the rule's declared dependencies.
    pub depends_on: Vec<DecisionLink>,
    pub alternatives: Vec<Alternative>,
    /// Cost lines of the chosen option.
    pub cost: Vec<CostLine>,
    pub monthly_usd: f64,
    /// Chosen option minus the cheapest alternative considered (negative: chosen is cheaper).
    pub cost_delta_usd: Option<f64>,
    /// Monthly cost of the chosen option on the comparison basis, when it differs from
    /// `monthly_usd` (e.g. compute compared including its front door).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comparable_usd: Option<f64>,
    pub risks: Vec<String>,
    /// Extra facts (sizing, per-environment notes).
    pub notes: Vec<String>,
    /// Significant decisions get an ADR.
    pub significant: bool,
}

impl Decision {
    pub fn new(id: &'static str, title: impl Into<String>) -> Self {
        Self {
            id,
            title: title.into(),
            chosen: String::new(),
            summary: String::new(),
            rationale: Vec::new(),
            drivers: Vec::new(),
            depends_on: Vec::new(),
            alternatives: Vec::new(),
            cost: Vec::new(),
            monthly_usd: 0.0,
            cost_delta_usd: None,
            comparable_usd: None,
            risks: Vec::new(),
            notes: Vec::new(),
            significant: true,
        }
    }

    pub fn choose(mut self, option: impl Into<String>, summary: impl Into<String>) -> Self {
        self.chosen = option.into();
        self.summary = summary.into();
        self
    }

    pub fn because(mut self, paragraph: impl Into<String>) -> Self {
        self.rationale.push(paragraph.into());
        self
    }

    pub fn driver(
        mut self,
        input: Input,
        value: impl fmt::Display,
        effect: impl Into<String>,
    ) -> Self {
        self.drivers.push(Driver {
            input,
            value: value.to_string(),
            effect: effect.into(),
        });
        self
    }

    pub fn reject(
        mut self,
        option: impl Into<String>,
        monthly_usd: Option<f64>,
        reason: impl Into<String>,
    ) -> Self {
        self.alternatives.push(Alternative {
            option: option.into(),
            monthly_usd,
            rejected_because: reason.into(),
        });
        self
    }

    pub fn cost(mut self, line: CostLine) -> Self {
        self.cost.push(line);
        self
    }

    pub fn costs(mut self, lines: impl IntoIterator<Item = CostLine>) -> Self {
        self.cost.extend(lines);
        self
    }

    pub fn comparable(mut self, usd: f64) -> Self {
        self.comparable_usd = Some(usd);
        self
    }

    pub fn risk(mut self, risk: impl Into<String>) -> Self {
        self.risks.push(risk.into());
        self
    }

    pub fn note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    pub fn minor(mut self) -> Self {
        self.significant = false;
        self
    }

    /// Computes totals; called by the engine once the rule returns.
    pub(crate) fn finalize(&mut self) {
        self.monthly_usd = total(&self.cost);
        let basis = self.comparable_usd.unwrap_or(self.monthly_usd);
        self.cost_delta_usd = self
            .alternatives
            .iter()
            .filter_map(|a| a.monthly_usd)
            .min_by(f64::total_cmp)
            .map(|cheapest| basis - cheapest);
    }

    /// Whether `input` is among the drivers.
    pub fn driven_by(&self, input: Input) -> bool {
        self.drivers.iter().any(|d| d.input == input)
    }
}
