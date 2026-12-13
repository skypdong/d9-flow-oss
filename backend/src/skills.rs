//! User-managed, bounded workflow guidance. Skills never grant execution authority.
use crate::domain::{name_key, valid_id};
use serde::{Deserialize, Serialize};

pub const MAX_SKILLS: usize = 200;
pub const MAX_STEP_SKILLS: usize = 3;
pub const MAX_WORKFLOW_SKILLS: usize = 30;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Skill {
    pub id: String,
    pub name: String,
    pub description: String,
    pub instructions: String,
    pub expected_output: String,
    pub suggested_roles: String,
    pub active: bool,
    pub version: u64,
    pub is_built_in: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub category: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source_url: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source_revision: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source_license: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source_notice: String,
}

pub fn valid(skill: &Skill) -> bool {
    let text = |s: &str, max: usize| s.chars().count() <= max && !s.chars().any(|c| c.is_control() && c != '\n' && c != '\t');
    valid_id(&skill.id) && !name_key(&skill.name).is_empty() && text(&skill.name, 120)
        && text(&skill.description, 500) && !skill.instructions.trim().is_empty()
        && text(&skill.instructions, 3000) && text(&skill.expected_output, 1000)
        && text(&skill.suggested_roles, 200)
        && text(&skill.category, 80) && text(&skill.source_url, 500)
        && text(&skill.source_revision, 64) && text(&skill.source_license, 80) && text(&skill.source_notice, 2500)
}

pub fn builtins() -> Vec<Skill> {
    let mut skills: Vec<Skill> = [
        ("builtin-test-cases", "Create test cases", "Turn requirements into clear test scenarios.", "Identify normal, boundary, and failure scenarios. State preconditions, actions, and expected results. Flag missing information.", "A concise, reviewable test case list.", "QA, Tester"),
        ("builtin-requirements", "Clarify requirements", "Identify requirements and open questions.", "Summarize the requested outcome, acceptance criteria, assumptions, and unanswered questions. Do not invent missing facts.", "Requirements and open questions.", "Business analyst, Product manager"),
        ("builtin-content-draft", "Draft content", "Prepare a draft for a specified audience.", "Identify the intended audience, purpose, and tone. Draft concise content and flag claims that need verification.", "A draft and any verification notes.", "Content creator, Marketer"),
    ].into_iter().map(|(id, name, description, instructions, expected_output, suggested_roles)| Skill {
        id: id.into(), name: name.into(), description: description.into(), instructions: instructions.into(),
        expected_output: expected_output.into(), suggested_roles: suggested_roles.into(), active: true, version: 1, is_built_in: true,
        ..Skill::default()
    }).collect();
    skills.extend(crate::skill_library::curated());
    skills
}
