use super::*;
use crate::api::schema::LaunchOptionsParams;
use serde_json::json;

fn request(source: &str, model: &str, effort: &str) -> LaunchOptionsParams {
    serde_json::from_value(
        json!({"workspace_id":"test","source":source,"model":model,"effort":effort}),
    )
    .unwrap()
}

#[test]
fn options_are_current_per_model_and_do_not_include_private_fields() {
    let data=br#"[{"provider":"demo","model":"x/y","efforts":["high","bogus"],"key":"private"},
        {"provider":"demo","model":"z","efforts":["low"]},{"provider":"bad","model":"--exec","efforts":[]}]"#;
    let catalog = catalog::pi(data).unwrap();
    let controls = catalog.controls("pi");
    assert_eq!(controls["model"]["options"].as_array().unwrap().len(), 2);
    for bad in ["private", "bogus", "--exec"] {
        assert!(!controls.to_string().contains(bad))
    }
    let p = request("pi", "demo/x/y", "high");
    assert_eq!(
        launch::args(&p, &catalog).unwrap(),
        ["--model", "demo/x/y", "--thinking", "high"]
    );
    for (name, effort) in [
        ("demo/x/y", "low"),
        ("other", "high"),
        ("demo/z", "low;echo"),
        ("demo/z\n", "low"),
    ] {
        assert_eq!(
            launch::args(&request("pi", name, effort), &catalog),
            Err("option_gone")
        );
    }
}

#[test]
fn codex_argv_is_not_shell_syntax_or_a_permission_bypass() {
    let data = json!({"data":[{"model":"visible","displayName":"Visible","hidden":false,"supportedReasoningEfforts":[{"reasoningEffort":"high"}]},
        {"model":"hidden","displayName":"Hidden","hidden":true,"supportedReasoningEfforts":[]}],"nextCursor":null});
    let parse = |v| catalog::codex(serde_json::from_value(v).unwrap());
    let catalog = parse(data.clone()).unwrap();
    let mut bad = data.clone();
    bad["data"][0]["model"] = json!("--bad");
    assert!(parse(bad).is_err());
    let mut partial = data;
    partial["nextCursor"] = json!("next");
    assert!(parse(partial).is_err());
    assert_eq!(catalog.0.len(), 1);
    let mut p = request("codex", "visible", "high");
    p.mode = Some("workspace-write".into());
    assert!(!p.confirm);
    let launch = catalog.launch_controls("codex");
    assert!(launch["mode"]["options"][2].get("risky").is_none());
    assert_eq!(launch["mode"]["current"], catalog::DEFAULT);
    let defaults = request("codex", catalog::DEFAULT, catalog::DEFAULT);
    assert!(launch::args(&defaults, &catalog).unwrap().is_empty());
    assert_eq!(
        launch::args(&p, &catalog).unwrap(),
        [
            "-m",
            "visible",
            "-c",
            "model_reasoning_effort=\"high\"",
            "-s",
            "workspace-write",
            "-a",
            "on-request"
        ]
    );
    p.mode = Some("danger-full-access".into());
    assert_eq!(launch::args(&p, &catalog), Err("option_gone"));
}

#[test]
fn native_menu_metadata_includes_overflow_and_defaults_without_alias_collisions() {
    let data=br#"{"version":"2.1.0","models":[
        {"value":"default","resolvedModel":"example-2","displayName":"Default"},
        {"value":"example","resolvedModel":"example-2","displayName":"Example 2","supportsEffort":true,"supportedEffortLevels":["low","medium"]},
        {"value":"example-1","resolvedModel":"example-1","displayName":"Example 1","overflow":true}
    ]}"#;
    let list = catalog::claude(data).unwrap();
    let c = list.launch_controls("cc101");
    assert_eq!(c["model"]["default"], "example");
    assert_eq!(c["model"]["options"].as_array().unwrap().len(), 2);
    assert_eq!(c["model"]["options"][1]["group"], "More models");
    assert_eq!(
        launch::args(&request("cc101", "example", "low"), &list).unwrap(),
        ["--model", "example", "--effort", "low"]
    );
    assert_eq!(
        launch::args(&request("cc101", "example-1", "low"), &list),
        Err("option_gone")
    );
    assert!(catalog::claude(b"--model <model> (e.g. aliases)").is_err());
    let unversioned = String::from_utf8_lossy(data).replace("Example 2", "Example");
    assert!(catalog::claude(unversioned.as_bytes()).is_err());
    assert!(c.get("mode").is_none());
}

#[test]
fn a_stop_is_confirmed_by_old_and_new_claude_interrupt_rows_only() {
    let screen = |row: &str| format!("❯ hello\n\n{row}\n\n─────\n❯\n─────\n  ⏸ manual mode on");
    let text = "Interrupted · What should Claude do instead?";
    for row in [format!("  ⎿ \u{a0}{text}"), format!("∷ {text}")] {
        assert_eq!(live::interrupt_markers(&screen(&row), "cc101"), 1, "{row}");
        assert_eq!(live::interrupt_markers(&screen(&row), "pi"), 0);
        // An earlier stop must not confirm the next one.
        let twice = format!("{row}\n{}", screen(&row));
        assert_eq!(live::interrupt_markers(&twice, "cc101"), 2);
    }
    for row in [
        text.to_string(),
        format!("● {text}"),
        format!("∷ {text} ok"),
        "∷ Interrupted".into(),
    ] {
        assert_eq!(live::interrupt_markers(&screen(&row), "cc101"), 0, "{row}");
    }
}
