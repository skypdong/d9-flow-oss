//! Persisted DTOs and workflow graph rules ported from WorkflowCatalogService.cs.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

pub const MAX_STEPS: usize = 200;
pub const MAX_CONNECTIONS: usize = 500;
pub const MAX_NAME_LENGTH: usize = 120;
pub const MAX_INSTRUCTION_LENGTH: usize = 4000;
pub const MAX_COORDINATE: f64 = 1_000_000.0;
const MAX_ID_LENGTH: usize = 100;
const STEP_TYPES: [&str; 6] = ["start", "jira", "agent", "custom", "review", "end"];

/**

* Existing workflow JSON contract; canvas view objects never enter storage.

*/
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Workflow {
    /**
     * Stable identity retained across edits.
     */
    pub id: String,
    /**
     * Display name entered by the user.
     */
    pub name: String,
    /**
     * Server-assigned creation timestamp.
     */
    pub created_at: String,
    /**
     * Server-assigned last-change timestamp.
     */
    pub updated_at: String,
    /**
     * Ordered task definitions.
     */
    pub steps: Vec<Step>,
    /**
     * Directed links between tasks.
     */
    pub connections: Vec<Connection>,
}

/**

* Editable task content, assignment metadata, and signed canvas coordinates.

*/
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Step {
    /**
     * Stable identity retained across edits.
     */
    pub id: String,
    #[serde(rename = "type")]
    /**
     * Runner-compatible task type.
     */
    pub kind: String,
    /**
     * Display name entered by the user.
     */
    pub name: String,
    /**
     * User-defined task instructions.
     */
    pub instructions: String,
    /**
     * Stable agent identity, retained for the next migration phase.
     */
    pub agent_id: String,
    /**
     * Legacy role lookup metadata.
     */
    pub agent_role: String,
    /// Manually selected catalog identities; absent on older workflows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skill_ids: Vec<String>,
    /// Server-captured immutable skill versions on a run, never accepted on workflow saves.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skill_snapshots: Vec<crate::skills::Skill>,
    /**
     * Signed horizontal canvas coordinate.
     */
    pub x: f64,
    /**
     * Signed vertical canvas coordinate.
     */
    pub y: f64,
}

/**

* A directed link supporting both fan-out and multiple incoming connections.

*/
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Connection {
    /**
     * Source step identity.
     */
    pub from: String,
    /**
     * Target step identity.
     */
    pub to: String,
}

/**

* Accepts only portable identifiers; identifiers are never treated as file paths.

*/
pub fn valid_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_ID_LENGTH
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/**

 * Builds a case-insensitive name key without changing the displayed spelling.

 */
pub fn name_key(value: &str) -> String {
    value.trim().to_uppercase()
}

/**
 * Compares trimmed workflow names with the legacy .NET 8 ordinal casing rules.
 * Each character maps to at most one character, so distinct saved spellings stay distinct.
 */
pub(crate) fn workflow_names_equal(left: &str, right: &str) -> bool {
    left.trim()
        .chars()
        .map(uppercase_workflow_name_character)
        .eq(right.trim().chars().map(uppercase_workflow_name_character))
}

/**
 * Applies one-to-one uppercase mappings from the legacy Windows catalog baseline.
 * Rust's pinned toolchain includes newer Unicode pairs and full uppercase expansions.
 */
fn uppercase_workflow_name_character(character: char) -> char {
    const GREEK_EXTENDED_CASE_OFFSET: u32 = 8;
    const GREEK_IOTA_SUBSCRIPT_CASE_OFFSET: u32 = 9;
    match character {
        // The Greek forms have a simple uppercase even when full uppercase expands to two letters.
        '\u{1f80}'..='\u{1f87}' | '\u{1f90}'..='\u{1f97}' | '\u{1fa0}'..='\u{1fa7}' => {
            char::from_u32(u32::from(character) + GREEK_EXTENDED_CASE_OFFSET).unwrap_or(character)
        }
        '\u{1fb3}' | '\u{1fc3}' | '\u{1ff3}' => {
            char::from_u32(u32::from(character) + GREEK_IOTA_SUBSCRIPT_CASE_OFFSET)
                .unwrap_or(character)
        }
        // These newer case pairs are distinct under the legacy Windows .NET 8 baseline.
        '\u{019b}'
        | '\u{0264}'
        | '\u{0277}'
        | '\u{027c}'
        | '\u{1c8a}'
        | '\u{a7cd}'
        | '\u{a7cf}'
        | '\u{a7d3}'
        | '\u{a7d5}'
        | '\u{a7db}'
        | '\u{ab4b}'..='\u{ab4c}'
        | '\u{10d70}'..='\u{10d85}'
        | '\u{16ebb}'..='\u{16ed3}'
        | '\u{1df41}'
        | '\u{1df49}'
        | '\u{1df4b}'
        | '\u{1df4e}'
        | '\u{1df52}'
        | '\u{1df69}'
        | '\u{1df6b}'
        | '\u{1df6d}'
        | '\u{1df6f}'
        | '\u{1df73}'
        | '\u{1df75}'
        | '\u{1df77}'
        | '\u{1df79}'
        | '\u{1df7b}'
        | '\u{1df7d}'
        | '\u{1df7f}' => character,
        _ => {
            let mut uppercase = character.to_uppercase();
            let first = uppercase.next().unwrap_or(character);
            // Ordinal casing keeps non-ASCII characters distinct from ASCII characters.
            if uppercase.next().is_some() || (!character.is_ascii() && first.is_ascii()) {
                character
            } else {
                first
            }
        }
    }
}

/**

* Normalizes editable text and rejects malformed, oversized, or cyclic graphs.

*/
pub fn validate(mut workflow: Workflow) -> Result<Workflow, String> {
    workflow.name = workflow.name.trim().to_owned();
    if !valid_id(&workflow.id) {
        return Err("Workflow identifier is invalid.".into());
    }
    if workflow.name.is_empty() || workflow.name.encode_utf16().count() > MAX_NAME_LENGTH {
        return Err("Workflow name must contain 1 to 120 characters.".into());
    }
    if workflow.steps.is_empty() || workflow.steps.len() > MAX_STEPS {
        return Err(format!("A workflow must contain 1 to {MAX_STEPS} steps."));
    }
    if workflow.connections.len() > MAX_CONNECTIONS {
        return Err(format!(
            "A workflow can contain at most {MAX_CONNECTIONS} connections."
        ));
    }
    let mut ids = HashSet::new();
    let mut total_skills = 0;
    for step in &mut workflow.steps {
        step.name = step.name.trim().to_owned();
        if !valid_id(&step.id) || !ids.insert(step.id.clone()) {
            return Err("Workflow steps need unique, valid identifiers.".into());
        }
        if !STEP_TYPES.contains(&step.kind.as_str()) {
            return Err("Workflow step has an unsupported type.".into());
        }
        total_skills += step.skill_ids.len();
        let unique_skills: HashSet<_> = step.skill_ids.iter().collect();
        if step.skill_ids.len() > crate::skills::MAX_STEP_SKILLS || unique_skills.len() != step.skill_ids.len()
            || step.skill_ids.iter().any(|id| !valid_id(id))
            || (!matches!(step.kind.as_str(), "agent" | "custom") && !step.skill_ids.is_empty()) {
            return Err("Choose up to three distinct skills on each agent task.".into());
        }
        if step.name.is_empty() || step.name.encode_utf16().count() > MAX_NAME_LENGTH {
            return Err("Each workflow step needs a name of at most 120 characters.".into());
        }
        if step.instructions.encode_utf16().count() > MAX_INSTRUCTION_LENGTH {
            return Err(format!(
                "Step instructions exceed {MAX_INSTRUCTION_LENGTH} characters."
            ));
        }
        if !step.x.is_finite()
            || !step.y.is_finite()
            || step.x.abs() > MAX_COORDINATE
            || step.y.abs() > MAX_COORDINATE
        {
            return Err("A workflow step has an invalid canvas position.".into());
        }
    }
    if total_skills > crate::skills::MAX_WORKFLOW_SKILLS { return Err("A workflow can select at most 30 skills across its steps.".into()); }
    let steps: HashMap<_, _> = workflow
        .steps
        .iter()
        .map(|step| (step.id.as_str(), step))
        .collect();
    let mut incoming: HashMap<&str, usize> = steps.keys().map(|id| (*id, 0)).collect();
    let mut outgoing: HashMap<&str, Vec<&str>> = steps.keys().map(|id| (*id, Vec::new())).collect();
    let mut unique = HashSet::new();
    for link in &workflow.connections {
        let (Some(source), Some(target)) =
            (steps.get(link.from.as_str()), steps.get(link.to.as_str()))
        else {
            return Err("Workflow connections must reference existing steps.".into());
        };
        if source.id == target.id {
            return Err("A step cannot connect to itself.".into());
        }
        if source.kind == "end" || target.kind == "start" {
            return Err("Finish steps cannot have outgoing links and Start steps cannot have incoming links.".into());
        }
        if !unique.insert((link.from.as_str(), link.to.as_str())) {
            return Err("Workflow contains a duplicate connection.".into());
        }
        *incoming
            .get_mut(link.to.as_str())
            .expect("validated target") += 1;
        outgoing
            .get_mut(link.from.as_str())
            .expect("validated source")
            .push(link.to.as_str());
    }
    let mut ready: VecDeque<_> = incoming
        .iter()
        .filter(|(_, count)| **count == 0)
        .map(|(id, _)| *id)
        .collect();
    let mut visited = 0;
    while let Some(id) = ready.pop_front() {
        visited += 1;
        for target in &outgoing[id] {
            let count = incoming.get_mut(target).expect("validated target");
            *count -= 1;
            if *count == 0 {
                ready.push_back(*target);
            }
        }
    }
    if visited != workflow.steps.len() {
        return Err("Workflow connections cannot contain a cycle.".into());
    }
    Ok(workflow)
}
