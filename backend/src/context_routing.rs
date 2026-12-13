//! On-demand context routing for generated Full workflow samples.

use serde::Serialize;

pub(crate) const ARTIFACT_PATH: &str = "analysis/b3-context-routing.json";
const SAMPLE_SCHEMA: &str = "b3-context-routing-v1";
const SAMPLE_PHASE: &str = "planning";
const SAMPLE_REVISION: &str = "generated-revision";
const OLD_REVISION: &str = "earlier-generated-revision";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Need {
    KnownFile,
    GitVerification,
    Symbol,
    CrossFileImpact,
}

impl Need {
    /**
     * Orders sources for this request, keeping known files and Git evidence native.
     */
    fn sources(self) -> &'static [Source] {
        match self {
            Self::KnownFile | Self::GitVerification => &[Source::Native],
            Self::Symbol => &[Source::Serena, Source::Native],
            Self::CrossFileImpact => &[Source::CodebaseMemoryMcp, Source::Serena, Source::Native],
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Source {
    Native,
    Serena,
    CodebaseMemoryMcp,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Failure {
    Unavailable,
    StaleIndex,
    IndexRevisionUnknown,
    Timeout,
    NoContext,
}

#[derive(Clone)]
struct GraphIndex {
    revision: Option<String>,
}

impl GraphIndex {
    /**
     * Builds index metadata for a generated revision.
     */
    fn at(revision: &str) -> Self {
        Self {
            revision: Some(revision.into()),
        }
    }
}

#[derive(Clone)]
struct Tools {
    serena: bool,
    codebase_memory: Option<GraphIndex>,
}

/**
 * Supplies phase-local availability and scoped context. The simulator uses only fake adapters.
 */
trait Adapters {
    fn discover(&mut self) -> Tools;
    fn lookup(&mut self, source: Source, need: Need) -> Result<&str, Failure>;
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct Fallback {
    source: Source,
    reason: Failure,
    lookup_attempted: bool,
}

#[derive(Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
enum Resolution {
    Resolved { source: Source, bytes: usize },
    ContextUnavailable,
}

#[derive(Debug, Serialize)]
struct Decision {
    need: Need,
    #[serde(flatten)]
    resolution: Resolution,
    fallbacks: Vec<Fallback>,
}

/**
 * Retains the discovery snapshot for one phase. Each context request still checks index freshness.
 */
#[derive(Default)]
struct PhaseRouter {
    tools: Option<Tools>,
}

impl PhaseRouter {
    /**
     * Skips inactive tools and graphs with missing or stale revision evidence.
     */
    fn skip_reason(
        &self,
        source: Source,
        revision: &str,
        watched_paths_changed: bool,
    ) -> Option<Failure> {
        match source {
            Source::Native => None,
            Source::Serena => (!self.tools.as_ref().is_some_and(|tools| tools.serena))
                .then_some(Failure::Unavailable),
            Source::CodebaseMemoryMcp => {
                let Some(index) = self
                    .tools
                    .as_ref()
                    .and_then(|tools| tools.codebase_memory.as_ref())
                else {
                    return Some(Failure::Unavailable);
                };
                if revision.is_empty() || index.revision.as_deref().is_none_or(str::is_empty) {
                    return Some(Failure::IndexRevisionUnknown);
                }
                (watched_paths_changed || index.revision.as_deref() != Some(revision))
                    .then_some(Failure::StaleIndex)
            }
        }
    }

    /**
     * Uses the first successful scoped result and records each rejected or failed source.
     */
    fn route(
        &mut self,
        adapters: &mut impl Adapters,
        need: Need,
        revision: &str,
        watched_paths_changed: bool,
    ) -> Decision {
        let sources = need.sources();
        if sources.len() > 1 && self.tools.is_none() {
            self.tools = Some(adapters.discover());
        }

        let mut fallbacks = Vec::new();
        for &source in sources {
            if let Some(reason) = self.skip_reason(source, revision, watched_paths_changed) {
                fallbacks.push(Fallback {
                    source,
                    reason,
                    lookup_attempted: false,
                });
                continue;
            }

            let reason = match adapters.lookup(source, need) {
                Ok(context) if !context.trim().is_empty() => {
                    return Decision {
                        need,
                        resolution: Resolution::Resolved {
                            source,
                            bytes: context.len(),
                        },
                        fallbacks,
                    };
                }
                Ok(_) => Failure::NoContext,
                Err(reason) => reason,
            };
            fallbacks.push(Fallback {
                source,
                reason,
                lookup_attempted: true,
            });
        }

        Decision {
            need,
            resolution: Resolution::ContextUnavailable,
            fallbacks,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Scenario {
    name: &'static str,
    discovery_checks: usize,
    lookup_calls: Vec<Source>,
    decisions: Vec<Decision>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SampleArtifact<'a> {
    schema: &'static str,
    sample: bool,
    execution_id: &'a str,
    phase: &'static str,
    scenarios: Vec<Scenario>,
}

struct Fixture {
    name: &'static str,
    tools: Tools,
    needs: &'static [Need],
    watched_paths_changed: bool,
    failures: &'static [(Source, Failure)],
}

impl Fixture {
    /**
     * Creates a generated phase with the two requests that may need MCP routing.
     */
    fn new(name: &'static str, serena: bool, codebase_memory: Option<GraphIndex>) -> Self {
        Self {
            name,
            tools: Tools {
                serena,
                codebase_memory,
            },
            needs: &[Need::Symbol, Need::CrossFileImpact],
            watched_paths_changed: false,
            failures: &[],
        }
    }

    /**
     * Runs the generated requests with fresh discovery state and counts the actual fixture calls.
     */
    fn run(self) -> Scenario {
        let mut adapters = FakeAdapters {
            tools: self.tools,
            failures: self.failures,
            discovery_checks: 0,
            lookup_calls: Vec::new(),
        };
        let mut router = PhaseRouter::default();
        let decisions = self
            .needs
            .iter()
            .map(|&need| {
                router.route(
                    &mut adapters,
                    need,
                    SAMPLE_REVISION,
                    self.watched_paths_changed,
                )
            })
            .collect();
        Scenario {
            name: self.name,
            discovery_checks: adapters.discovery_checks,
            lookup_calls: adapters.lookup_calls,
            decisions,
        }
    }
}

struct FakeAdapters {
    tools: Tools,
    failures: &'static [(Source, Failure)],
    discovery_checks: usize,
    lookup_calls: Vec<Source>,
}

impl Adapters for FakeAdapters {
    /**
     * Returns simulated availability without inspecting host configuration.
     */
    fn discover(&mut self) -> Tools {
        self.discovery_checks += 1;
        self.tools.clone()
    }

    /**
     * Returns generated context or a fixture error without accessing a repository.
     */
    fn lookup(&mut self, source: Source, need: Need) -> Result<&str, Failure> {
        self.lookup_calls.push(source);
        if let Some((_, failure)) = self.failures.iter().find(|(tool, _)| *tool == source) {
            return if *failure == Failure::NoContext {
                Ok("")
            } else {
                Err(*failure)
            };
        }
        Ok(match (source, need) {
            (Source::Serena, _) => "Generated symbol references",
            (Source::CodebaseMemoryMcp, _) => "Generated dependency summary",
            (Source::Native, Need::GitVerification) => "Generated Git evidence",
            (Source::Native, _) => "Generated direct context",
        })
    }
}

/**
 * Exercises the routing matrix with independent fake availability and failure scenarios.
 */
fn sample_scenarios() -> Vec<Scenario> {
    let current_graph = Some(GraphIndex::at(SAMPLE_REVISION));
    let impact = &[Need::CrossFileImpact];
    [
        Fixture {
            needs: &[Need::KnownFile, Need::GitVerification],
            ..Fixture::new("direct-native", true, current_graph.clone())
        },
        Fixture::new("both", true, current_graph.clone()),
        Fixture::new("serena-only", true, None),
        Fixture::new("codebase-memory-only", false, current_graph.clone()),
        Fixture::new("neither", false, None),
        Fixture {
            needs: impact,
            ..Fixture::new("stale-index", true, Some(GraphIndex::at(OLD_REVISION)))
        },
        Fixture {
            needs: impact,
            watched_paths_changed: true,
            ..Fixture::new("changed-paths", false, current_graph.clone())
        },
        Fixture {
            needs: impact,
            ..Fixture::new("unknown-index", true, Some(GraphIndex { revision: None }))
        },
        Fixture {
            needs: impact,
            failures: &[(Source::CodebaseMemoryMcp, Failure::StaleIndex)],
            ..Fixture::new("index-changed-during-lookup", true, current_graph.clone())
        },
        Fixture {
            needs: impact,
            failures: &[
                (Source::CodebaseMemoryMcp, Failure::Timeout),
                (Source::Serena, Failure::Timeout),
            ],
            ..Fixture::new("timeouts", true, current_graph.clone())
        },
        Fixture {
            needs: impact,
            failures: &[
                (Source::CodebaseMemoryMcp, Failure::Unavailable),
                (Source::Serena, Failure::NoContext),
                (Source::Native, Failure::Unavailable),
            ],
            ..Fixture::new("context-unavailable", true, current_graph)
        },
    ]
    .into_iter()
    .map(Fixture::run)
    .collect()
}

/**
 * Serializes the model-free routing evidence for an execution without including any context text.
 */
pub(crate) fn sample_artifact(execution_id: &str) -> serde_json::Result<Vec<u8>> {
    serde_json::to_vec_pretty(&SampleArtifact {
        schema: SAMPLE_SCHEMA,
        sample: true,
        execution_id,
        phase: SAMPLE_PHASE,
        scenarios: sample_scenarios(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /** Checks the four tool states, phase discovery reuse, and the direct path. */
    #[test]
    fn routes_by_need_without_discovering_tools_for_direct_requests() {
        let scenarios = sample_scenarios();
        assert_eq!(scenarios[0].name, "direct-native");
        assert_eq!(scenarios[0].discovery_checks, 0);
        assert_eq!(scenarios[0].lookup_calls, [Source::Native, Source::Native]);
        for (name, expected) in [
            ("both", [Source::Serena, Source::CodebaseMemoryMcp]),
            ("serena-only", [Source::Serena, Source::Serena]),
            (
                "codebase-memory-only",
                [Source::Native, Source::CodebaseMemoryMcp],
            ),
            ("neither", [Source::Native, Source::Native]),
        ] {
            let scenario = scenarios.iter().find(|case| case.name == name).unwrap();
            assert_eq!(scenario.discovery_checks, 1, "{name}");
            assert_eq!(scenario.lookup_calls, expected, "{name}");
            for (decision, source) in scenario.decisions.iter().zip(expected) {
                assert!(
                    matches!(decision.resolution, Resolution::Resolved { source: chosen, bytes } if chosen == source && bytes > 0)
                );
            }
        }
    }

    /** Verifies both early rejection and in-flight failure of stale graph metadata. */
    #[test]
    fn skips_unusable_indexes_and_falls_back_on_a_mismatch() {
        let scenarios = sample_scenarios();
        for (name, reason, source, invoked) in [
            ("stale-index", Failure::StaleIndex, Source::Serena, false),
            ("changed-paths", Failure::StaleIndex, Source::Native, false),
            (
                "unknown-index",
                Failure::IndexRevisionUnknown,
                Source::Serena,
                false,
            ),
            (
                "index-changed-during-lookup",
                Failure::StaleIndex,
                Source::Serena,
                true,
            ),
        ] {
            let scenario = scenarios.iter().find(|case| case.name == name).unwrap();
            let expected = if invoked {
                vec![Source::CodebaseMemoryMcp, source]
            } else {
                vec![source]
            };
            assert_eq!(scenario.lookup_calls, expected, "{name}");
            assert_eq!(
                scenario.decisions[0].fallbacks[0],
                Fallback {
                    source: Source::CodebaseMemoryMcp,
                    reason,
                    lookup_attempted: invoked,
                },
                "{name}"
            );
        }
    }

    /** Tries eligible sources once and leaves the result unavailable when none supply context. */
    #[test]
    fn continues_after_timeouts_and_reports_exhausted_fallbacks() {
        let scenarios = sample_scenarios();
        let timeouts = scenarios
            .iter()
            .find(|case| case.name == "timeouts")
            .unwrap();
        let exhausted = scenarios
            .iter()
            .find(|case| case.name == "context-unavailable")
            .unwrap();
        assert_eq!(
            timeouts.lookup_calls,
            [Source::CodebaseMemoryMcp, Source::Serena, Source::Native]
        );
        assert_eq!(exhausted.lookup_calls, timeouts.lookup_calls);
        assert!(
            timeouts.decisions[0]
                .fallbacks
                .iter()
                .all(|step| step.lookup_attempted && step.reason == Failure::Timeout)
        );
        assert!(matches!(
            timeouts.decisions[0].resolution,
            Resolution::Resolved {
                source: Source::Native,
                ..
            }
        ));
        assert_eq!(
            exhausted.decisions[0].resolution,
            Resolution::ContextUnavailable
        );
        assert_eq!(exhausted.decisions[0].fallbacks.len(), 3);
        assert_eq!(
            exhausted.decisions[0].fallbacks[1].reason,
            Failure::NoContext
        );
    }

    /** Checks that a new phase reevaluates availability for the same need and revision. */
    #[test]
    fn new_phase_rediscovers_available_tools() {
        let mut adapters = FakeAdapters {
            tools: Fixture::new("changing", true, None).tools,
            failures: &[],
            discovery_checks: 0,
            lookup_calls: Vec::new(),
        };
        PhaseRouter::default().route(&mut adapters, Need::Symbol, SAMPLE_REVISION, false);
        adapters.tools.serena = false;
        PhaseRouter::default().route(&mut adapters, Need::Symbol, SAMPLE_REVISION, false);
        assert_eq!(adapters.discovery_checks, 2);
        assert_eq!(adapters.lookup_calls, [Source::Serena, Source::Native]);
    }
}
