//! Agent definitions and model capabilities ported from AgentCatalogService.

use crate::domain::{MAX_NAME_LENGTH, name_key, valid_id};
use serde::{Deserialize, Serialize};

pub const MAX_AGENTS: usize = 200;
const MAX_TEXT: usize = 40_000;
const MAX_PATHS: usize = 100;
const MAX_PATH_LENGTH: usize = 500;
pub const DEFAULT_AGENT_ID: &str = "ba-analyst";

/// A saved routing preference, not proof of authentication or execution authority.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum AgentProvider {
    #[default] Codex, OpenaiApi, AnthropicApi, GeminiApi, GroqApi, MistralApi,
    DeepseekApi, OpenrouterApi, XaiApi, ClaudeCli, GeminiCli, CopilotCli, GrokCli,
}
impl AgentProvider {
    pub(crate) fn is_codex(&self) -> bool { *self == Self::Codex }
}

/**
 * User-editable role instructions with a stable workflow identity.
 */
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AgentProfile {
    /**
     * Stable catalog identity used by saved workflows.
     */
    pub id: String,
    /**
     * Display name shown in agent selection.
     */
    pub name: String,
    /**
     * Short description of the role or capability.
     */
    pub description: String,
    /**
     * Reusable background instructions for this role.
     */
    pub context: String,
    /**
     * Responsibilities and boundaries assigned to this role.
     */
    pub scope: String,
    /**
     * Required actions included in the role instructions.
     */
    pub must_do: String,
    /**
     * Actions the role must avoid.
     */
    pub must_not_do: String,
    /**
     * Repository-relative file or folder ownership prefixes.
     */
    pub allowed_paths: Vec<String>,
    /**
     * Server-derived protection for bundled pipeline roles.
     */
    pub is_built_in: bool,
}

/**
 * Saves instructions and execution choices in one atomic catalog record.
 */
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AgentConfiguration {
    /**
     * Role profile saved together with execution preferences.
     */
    pub agent: AgentProfile,
    /**
     * Explicit catalog model, or empty for the Codex default.
     */
    pub model: String,
    /**
     * Supported effort override, or empty for the model default.
     */
    pub reasoning_effort: String,
    /// Absent in legacy data, which always used Codex. This is not a credential.
    #[serde(default, skip_serializing_if = "AgentProvider::is_codex")]
    pub provider: AgentProvider,
    /// Session-local connection reference; never a credential or execution authority.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<String>,
}

/// Preserve the historical representation for Codex, while binding other providers.
pub(crate) fn model_choice(value: &AgentConfiguration) -> serde_json::Value {
    let mut result = serde_json::json!({"model": value.model, "reasoningEffort": value.reasoning_effort});
    if !value.provider.is_codex() {
        result["provider"] = serde_json::to_value(value.provider).expect("provider serialization");
    }
    if let Some(id) = &value.connection_id { result["connectionId"] = serde_json::json!(id); }
    result
}

#[cfg(test)]
mod provider_binding_tests {
    use super::*;
    #[test]
    fn provider_is_part_of_new_approval_settings_without_changing_legacy_settings() {
        let mut agent = AgentConfiguration::default();
        agent.model = "model".into();
        let legacy = model_choice(&agent);
        assert_eq!(legacy, serde_json::json!({"model":"model","reasoningEffort":""}));
        agent.provider = AgentProvider::AnthropicApi;
        let alternate = model_choice(&agent);
        assert_ne!(alternate, legacy);
        assert_eq!(alternate["provider"], "anthropic-api");
    }
}

/**
 * Advertised model-specific capabilities, without account or credential data.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    /**
     * Stable catalog identity used by saved workflows.
     */
    pub id: String,
    /**
     * Display name shown in agent selection.
     */
    pub name: String,
    /**
     * Effort options advertised by this model snapshot.
     */
    pub reasoning_efforts: Vec<ReasoningOption>,
    /**
     * Advertised default effort when no override is selected.
     */
    pub default_reasoning_effort: String,
}

/**
 * Provider-advertised effort label and explanation.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ReasoningOption {
    /**
     * Stable catalog identity used by saved workflows.
     */
    pub id: String,
    /**
     * Short description of the role or capability.
     */
    pub description: String,
}

/**
 * Loads repository-owned built-in prompts without importing personal catalogs.
 */
pub fn builtins() -> Vec<AgentConfiguration> {
    serde_json::from_str(include_str!("../resources/builtin-agents.json"))
        .expect("valid bundled agents")
}

/**
 * Loads the capability snapshot exported through the original app's safe API.
 */
pub fn bundled_models() -> Vec<ModelOption> {
    serde_json::from_str(include_str!("../resources/model-catalog.json"))
        .expect("valid bundled model metadata")
}

/**
 * Retains legacy built-in role lookup while preferring explicit stable identities.
 */
pub fn resolve_id(id: &str, role: &str, agents: &[AgentConfiguration]) -> Option<String> {
    let resolved = if !id.is_empty() {
        id.to_owned()
    } else if role.is_empty() {
        DEFAULT_AGENT_ID.to_owned()
    } else {
        builtins()
            .into_iter()
            .find(|item| item.agent.name == role)?
            .agent
            .id
    };
    agents
        .iter()
        .find(|item| item.agent.id == resolved)
        .map(|item| item.agent.id.clone())
}

/**
 * Applies existing name, instruction, path-scope, and model/effort validation.
 */
pub fn validate(
    mut value: AgentConfiguration,
    previous: Option<&AgentConfiguration>,
    models: &[ModelOption],
) -> Result<AgentConfiguration, String> {
    let agent = &mut value.agent;
    agent.name = agent.name.trim().to_owned();
    if !valid_id(&agent.id)
        || agent.name.is_empty()
        || agent.name.encode_utf16().count() > MAX_NAME_LENGTH
    {
        return Err(
            "An agent needs a valid identifier and a name of at most 120 characters.".into(),
        );
    }
    if [
        &agent.description,
        &agent.context,
        &agent.scope,
        &agent.must_do,
        &agent.must_not_do,
    ]
    .iter()
    .any(|text| text.encode_utf16().count() > MAX_TEXT)
    {
        return Err("Agent instructions must contain at most 40000 characters per field.".into());
    }
    if agent.allowed_paths.len() > MAX_PATHS {
        return Err("Use at most 100 file or folder prefixes.".into());
    }
    let mut paths = Vec::new();
    for source in &agent.allowed_paths {
        let path = source
            .trim()
            .replace('\\', "/")
            .trim_end_matches('/')
            .to_owned();
        if path.is_empty()
            || path.encode_utf16().count() > MAX_PATH_LENGTH
            || path.starts_with('/')
            || path
                .chars()
                .any(|character| character.is_control() || ":*?[]".contains(character))
            || path.split('/').any(|part| matches!(part, "" | "." | ".."))
        {
            return Err("Edit scopes must be relative file or folder prefixes without wildcards, empty segments or parent traversal.".into());
        }
        if !paths
            .iter()
            .any(|item: &String| name_key(item) == name_key(&path))
        {
            paths.push(path);
        }
    }
    agent.allowed_paths = paths;
    agent.is_built_in = builtins().iter().any(|item| item.agent.id == agent.id);
    value.model = value.model.trim().to_owned();
    value.reasoning_effort = value.reasoning_effort.trim().to_owned();
    if value.connection_id.as_ref().is_some_and(|id| id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())) {
        return Err("The provider connection identifier is invalid.".into());
    }
    if !value.provider.is_codex() {
        if value.model.is_empty() || value.model.len() > 100 || !value.model.split('/').all(|part| {
            !part.is_empty() && !part.contains("..") && part.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.:".contains(&c))
        }) {
            return Err("Enter a valid model identifier for the selected provider.".into());
        }
        if !value.reasoning_effort.is_empty() { return Err("Reasoning effort is not configured for this provider.".into()); }
        return Ok(value);
    }
    let model = models.iter().find(|model| model.id == value.model);
    if !value.model.is_empty()
        && model.is_none()
        && previous.is_none_or(|old| old.model != value.model)
    {
        return Err("Choose a model from the available model catalog.".into());
    }
    if !value.reasoning_effort.is_empty()
        && model.is_none_or(|model| {
            !model
                .reasoning_efforts
                .iter()
                .any(|effort| effort.id == value.reasoning_effort)
        })
    {
        return Err("Choose a supported reasoning effort for the selected model, or use Codex default. An explicit catalog model is required.".into());
    }
    Ok(value)
}
