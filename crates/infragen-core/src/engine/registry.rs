//! The [`Rule`] trait and the registry that orders rules by their declared dependencies.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use super::Context;
use super::architecture::Architecture;
use super::decision::{Decision, Input};

/// How a decision behaves across environments.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parity {
    /// Decided per environment from that environment's requirements.
    PerEnvironment,
    /// Decided for the primary environment and inherited by the others (dev/prod parity:
    /// a bug found in staging must be the bug you would have hit in prod).
    Pinned,
}

/// One architectural decision procedure.
///
/// A rule reads [`EnvRequirements`](crate::spec::EnvRequirements) through the context,
/// writes its part of the [`Architecture`], and returns a [`Decision`] record. It must
/// declare every input it may cite as a driver ([`Rule::reads`]) and every earlier decision
/// it builds on ([`Rule::depends_on`]); the registry orders rules accordingly.
pub trait Rule: Send + Sync + fmt::Debug {
    /// Stable id, also the decision id (`compute-platform`).
    fn id(&self) -> &'static str;
    fn title(&self) -> &'static str;
    /// The question this rule answers.
    fn question(&self) -> &'static str;
    /// Options the rule can choose from.
    fn options(&self) -> &'static [&'static str];
    /// Requirements this rule reads.
    fn reads(&self) -> &'static [Input];
    /// Decisions that must be made first.
    fn depends_on(&self) -> &'static [&'static str] {
        &[]
    }
    fn parity(&self) -> Parity {
        Parity::PerEnvironment
    }
    fn decide(&self, ctx: &Context<'_>, arch: &mut Architecture) -> Decision;
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RegistryError {
    #[error("duplicate rule id `{0}`")]
    Duplicate(String),
    #[error("rule `{rule}` depends on unknown rule `{missing}`")]
    UnknownDependency { rule: String, missing: String },
    #[error("dependency cycle among rules: {0:?}")]
    Cycle(Vec<String>),
}

/// An ordered, validated set of rules.
#[derive(Debug, Default)]
pub struct RuleRegistry {
    rules: Vec<Box<dyn Rule>>,
}

impl RuleRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a rule. Ordering is resolved by [`RuleRegistry::ordered`].
    pub fn register(&mut self, rule: impl Rule + 'static) -> &mut Self {
        self.rules.push(Box::new(rule));
        self
    }

    pub fn get(&self, id: &str) -> Option<&dyn Rule> {
        self.rules.iter().find(|r| r.id() == id).map(|r| r.as_ref())
    }

    pub fn iter(&self) -> impl Iterator<Item = &dyn Rule> {
        self.rules.iter().map(|r| r.as_ref())
    }

    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Rules in dependency order (Kahn's algorithm; ties keep registration order, so output
    /// is deterministic).
    pub fn ordered(&self) -> Result<Vec<&dyn Rule>, RegistryError> {
        let mut index: BTreeMap<&str, usize> = BTreeMap::new();
        for (i, r) in self.rules.iter().enumerate() {
            if index.insert(r.id(), i).is_some() {
                return Err(RegistryError::Duplicate(r.id().to_owned()));
            }
        }
        let mut indegree = vec![0usize; self.rules.len()];
        let mut dependents: Vec<Vec<usize>> = vec![Vec::new(); self.rules.len()];
        for (i, r) in self.rules.iter().enumerate() {
            for dep in r.depends_on() {
                let Some(&d) = index.get(dep) else {
                    return Err(RegistryError::UnknownDependency {
                        rule: r.id().to_owned(),
                        missing: (*dep).to_owned(),
                    });
                };
                indegree[i] += 1;
                dependents[d].push(i);
            }
        }
        let mut ready: BTreeSet<usize> = (0..self.rules.len())
            .filter(|&i| indegree[i] == 0)
            .collect();
        let mut out = Vec::with_capacity(self.rules.len());
        while let Some(i) = ready.pop_first() {
            out.push(self.rules[i].as_ref());
            for &j in &dependents[i] {
                indegree[j] -= 1;
                if indegree[j] == 0 {
                    ready.insert(j);
                }
            }
        }
        if out.len() != self.rules.len() {
            let stuck = (0..self.rules.len())
                .filter(|&i| indegree[i] > 0)
                .map(|i| self.rules[i].id().to_owned())
                .collect();
            return Err(RegistryError::Cycle(stuck));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct Fake {
        id: &'static str,
        deps: &'static [&'static str],
    }

    impl Rule for Fake {
        fn id(&self) -> &'static str {
            self.id
        }
        fn title(&self) -> &'static str {
            "fake"
        }
        fn question(&self) -> &'static str {
            "?"
        }
        fn options(&self) -> &'static [&'static str] {
            &["a"]
        }
        fn reads(&self) -> &'static [Input] {
            &[]
        }
        fn depends_on(&self) -> &'static [&'static str] {
            self.deps
        }
        fn decide(&self, _: &Context<'_>, _: &mut Architecture) -> Decision {
            Decision::new(self.id, "fake").choose("a", "a")
        }
    }

    #[test]
    fn orders_by_dependencies() {
        let mut r = RuleRegistry::new();
        r.register(Fake {
            id: "c",
            deps: &["b"],
        })
        .register(Fake { id: "a", deps: &[] })
        .register(Fake {
            id: "b",
            deps: &["a"],
        });
        let ids: Vec<_> = r.ordered().unwrap().iter().map(|r| r.id()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
    }

    #[test]
    fn detects_cycles_unknown_deps_and_duplicates() {
        let mut r = RuleRegistry::new();
        r.register(Fake {
            id: "a",
            deps: &["b"],
        })
        .register(Fake {
            id: "b",
            deps: &["a"],
        });
        assert!(matches!(r.ordered(), Err(RegistryError::Cycle(_))));

        let mut r = RuleRegistry::new();
        r.register(Fake {
            id: "a",
            deps: &["zzz"],
        });
        assert!(matches!(
            r.ordered(),
            Err(RegistryError::UnknownDependency { .. })
        ));

        let mut r = RuleRegistry::new();
        r.register(Fake { id: "a", deps: &[] })
            .register(Fake { id: "a", deps: &[] });
        assert_eq!(
            r.ordered().err(),
            Some(RegistryError::Duplicate("a".into()))
        );
    }
}
