use accord_core::Kb;
const MINI: &str = include_str!("fixtures/mini-bundle.json");

#[test]
fn test_embedded_loads() {
    let kb = Kb::embedded();
    assert_eq!(kb.profile("default").len(), 176);
    assert!(!kb.sonar_rules_ui.is_empty() && !kb.tidy_checks_ui.is_empty());
}

#[test]
fn test_rejects_wrong_schema_version() {
    let bad = MINI.replace("\"schema_version\":1", "\"schema_version\":2");
    assert!(Kb::from_json(&bad).is_err());
    assert_eq!(Kb::from_json(MINI).unwrap().profile("default"), vec!["cpp:S1"]);
}
