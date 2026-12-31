use super::*;
use crate::agent_control::catalog::Model;
use std::fs;

#[test]
fn projected_project_values_never_change_the_catalog_or_leak_between_projects() {
    let dir = std::env::temp_dir().join(format!(
        "herdr-options-{}",
        crate::platform::new_start_token().unwrap()
    ));
    fs::create_dir(&dir).unwrap();
    let base = Catalog(
        ["one/a", "two/b"]
            .into_iter()
            .enumerate()
            .map(|(i, id)| Model {
                id: id.to_owned(),
                efforts: vec!["low".into(), "high".into()],
                is_default: i == 0,
                ..Default::default()
            })
            .collect(),
    );
    fs::create_dir(dir.join(".pi")).unwrap();
    let settings = dir.join(".pi/settings.json");
    fs::write(&settings,r#"{"defaultProvider":"two","defaultModel":"b","defaultThinkingLevel":"high","irrelevant":"hidden"}"#).unwrap();
    let p = panel(&base, "pi", &dir);
    assert_eq!(p["model"]["default"], "two/b");
    assert_eq!(p["effort"]["default"], "high");
    assert!(!p.to_string().contains("hidden"));
    fs::write(
        &settings,
        r#"{"defaultProvider":"missing","defaultModel":"b"}"#,
    )
    .unwrap();
    assert!(panel(&base, "pi", &dir)["model"].get("default").is_none());
    fs::remove_file(&settings).unwrap();
    assert_eq!(panel(&base, "pi", &dir)["model"]["default"], "one/a");
    fs::create_dir(dir.join(".claude")).unwrap();
    fs::write(
        dir.join(".claude/settings.json"),
        r#"{"model":"one/a","effortLevel":"low"}"#,
    )
    .unwrap();
    fs::write(
        dir.join(".claude/settings.local.json"),
        r#"{"model":"two/b","effortLevel":"high"}"#,
    )
    .unwrap();
    let p = panel(&base, "cc101", &dir);
    assert_eq!(p["model"]["current"], "two/b");
    assert_eq!(p["effort"]["current"], "high");
    fs::remove_dir_all(dir).unwrap();
}
