use d9_flow_server::{domain::Workflow, runs::{RunInput, RunPatch}, skills::Skill, storage::Store};
use serde_json::json;

fn skill() -> Skill {
    serde_json::from_value(json!({"id":"custom-skill","name":"Review evidence","instructions":"Check evidence.","active":true})).unwrap()
}

#[test]
fn curated_catalog_is_valid_unique_and_has_pinned_sources() {
    use std::collections::HashSet;
    let skills = d9_flow_server::skills::builtins();
    assert_eq!(skills.len(), 55);
    assert_eq!(skills.iter().map(|s| &s.id).collect::<HashSet<_>>().len(), skills.len());
    assert_eq!(skills.iter().map(|s| s.name.to_lowercase()).collect::<HashSet<_>>().len(), skills.len());
    for item in &skills { assert!(d9_flow_server::skills::valid(item), "Invalid skill: {}", item.id); }
    let curated: Vec<_> = skills.iter().filter(|s| !s.category.is_empty()).collect();
    assert_eq!(curated.len(), 52);
    assert!(curated.iter().all(|s| s.source_url.starts_with("https://github.com/") && s.source_revision.len() == 40 && s.source_license == "MIT"));
    let categories: HashSet<_> = curated.iter().map(|s| s.category.as_str()).collect();
    assert_eq!(categories.len(), 4);
}

#[test]
fn new_builtin_does_not_overwrite_or_reclassify_existing_custom_skill() {
    let data = tempfile::tempdir().unwrap();
    let item = json!({"id":"builtin-risk-test-strategy","name":"Personal test strategy","instructions":"Keep my guidance.","active":true,"version":7,"isBuiltIn":false});
    std::fs::write(data.path().join("skills.json"), json!([item]).to_string()).unwrap();
    let store = Store::open(data.path()).unwrap();
    let item = store.skills().unwrap().into_iter().find(|s| s.id == "builtin-risk-test-strategy").unwrap();
    assert_eq!(item.instructions, "Keep my guidance.");
    assert!(!item.is_built_in);
    assert_eq!(item.version, 7);
}
fn flow(ids: serde_json::Value) -> Workflow {
    serde_json::from_value(json!({"id":"skill-flow","name":"Skill flow","steps":[{"id":"task","type":"agent","name":"Review","agentId":"ba-analyst","skillIds":ids}],"connections":[]})).unwrap()
}

#[test]
fn selected_skill_is_frozen_for_runs_and_catalog_edits_are_guarded() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let store = Store::open_with_repository_root(data.path(), Some(root.path().into())).unwrap();
    let created = store.save_skill(skill(), None).unwrap();
    assert_eq!(created.version, 1);
    store.save(flow(json!(["custom-skill"])), None).unwrap();
    assert!(store.delete_skill("custom-skill").is_err());
    let input: RunInput = serde_json::from_value(json!({"source":"Manual","ticket":"SKILL-1","ticketText":"Review the supplied task.","projectRoot":root.path().to_string_lossy(),"mode":"FullFlow","workflowId":"skill-flow"})).unwrap();
    let run = store.create_run(input.clone()).unwrap();
    assert_eq!(run["workflowSnapshot"]["steps"][0]["skillSnapshots"][0]["instructions"], "Check evidence.");
    assert_eq!(run["workflowSnapshot"]["steps"][0]["skillSnapshots"][0]["version"], 1);
    let mut changed = created.clone(); changed.instructions = "Updated guidance.".into();
    let changed = store.save_skill(changed, Some("custom-skill")).unwrap();
    assert_eq!(changed.version, 2);
    assert!(store.save_skill(created, Some("custom-skill")).is_err());
    let key = run["ticketKey"].as_str().unwrap();
    let patch: RunPatch = serde_json::from_value(json!({"customPrompt":"new note"})).unwrap();
    let updated = store.update_run(key, patch).unwrap();
    assert_eq!(updated["workflowSnapshot"], run["workflowSnapshot"]);
    let mut inactive = changed; inactive.active = false;
    store.save_skill(inactive, Some("custom-skill")).unwrap();
    let mut next = input; next.ticket = "SKILL-2".into();
    assert!(store.create_run(next).is_err());
    drop(store);
    let reopened = Store::open_with_repository_root(data.path(), Some(root.path().into())).unwrap();
    assert_eq!(reopened.run(key).unwrap()["workflowSnapshot"], run["workflowSnapshot"]);
    assert!(!reopened.skills().unwrap().iter().find(|s| s.id == "custom-skill").unwrap().active);
}

#[test]
fn skill_selections_reject_invalid_or_untrusted_snapshots() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    assert!(store.save(flow(json!(["missing"])), None).is_err());
    assert!(store.save(flow(json!(["builtin-test-cases", "builtin-test-cases"])), None).is_err());
    assert!(store.save(flow(json!(["builtin-test-cases", "builtin-requirements", "builtin-content-draft", "missing"])), None).is_err());
    let mut forged = flow(json!([])); forged.steps[0].skill_snapshots.push(skill());
    assert!(store.save(forged, None).is_err());
    let builtin = store.skills().unwrap().into_iter().find(|s| s.is_built_in).unwrap();
    assert!(store.delete_skill(&builtin.id).is_err());
    let mut forged_source = builtin.clone(); forged_source.source_url = "https://github.com/other/source".into();
    assert!(store.save_skill(forged_source, Some(&builtin.id)).is_err());
    let mut edited = builtin; edited.instructions = "Overwrite built-in".into();
    let id = edited.id.clone(); assert!(store.save_skill(edited, Some(&id)).is_err());
}

#[test]
fn custom_skill_attribution_survives_reopening_and_builtin_attribution_is_protected() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    let mut item = skill();
    item.source_notice = "Copyright and license notice".into();
    store.save_skill(item, None).unwrap();
    let mut builtin = store.skills().unwrap().into_iter().find(|s| s.is_built_in).unwrap();
    let id = builtin.id.clone();
    builtin.source_notice = "Altered attribution".into();
    assert!(store.save_skill(builtin, Some(&id)).is_err());
    drop(store);
    let reopened = Store::open(data.path()).unwrap();
    assert_eq!(reopened.skills().unwrap().into_iter().find(|s| s.id == "custom-skill").unwrap().source_notice, "Copyright and license notice");
}
