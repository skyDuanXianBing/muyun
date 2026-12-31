use super::*;
#[test]
fn only_the_exact_cache_notice_with_the_selected_target_is_eligible() {
    let dialog="─────\n  Switch model?\n  Your next response will be slower and use more tokens\n\n  This conversation is cached for the current model. Switching to Example 7.1 means the full history gets re-read.\n\n  ❯ 1. Yes, switch to Example 7.1\n    2. No, go back\n\n  enter to confirm · esc to cancel";
    assert!(rereads(dialog, "Example 7.1"));
    for other in [
        dialog.replace("Example 7.1", "Other 1.0"),
        dialog.replace("❯ 1.", "1."),
        dialog.replace("Switch model?", "Run command?"),
        format!("{dialog}\nProceed?"),
        dialog.replacen("Example 7.1", "Example 7.2", 1),
    ] {
        assert!(!rereads(&other, "Example 7.1"));
    }
}
#[test]
fn rejected_confirmation_must_read_back_the_unchanged_model() {
    let kept = "❯ /model\n  ⎿  Kept model as Example 7.1\n\n─────\n❯\n─────\n  ⏸ manual mode on";
    assert_eq!(receipt(kept), Some("Kept model as Example 7.1"));
    assert!(receipt(&kept.replace("/model", "/settings")).is_none());
    assert_eq!(mode(kept), Some(2));
    assert_eq!(mode(&format!("{kept}\n─────\nQuestion?")), None);
}
#[test]
fn visible_names_enrich_only_the_matching_advertised_alias() {
    let mut controls = json!({"model":{"options":[{"id":"example","label":"Example 7.1"},{"id":"another","label":"another"}]}});
    current(
        "❯ /model\n  ⎿  Kept model as Example 7.1\n─────\n❯\n─────",
        &mut controls,
    );
    assert_eq!(controls["model"]["current"], "example");
    assert_eq!(controls["model"]["options"][0]["label"], "Example 7.1");
    assert_eq!(controls["model"]["options"][1]["label"], "another");
    assert_eq!(full_name("Unknown with prose"), None);
}
#[test]
fn spending_choices_stay_in_the_terminal_even_if_the_title_changes() {
    let screen="─────\nSwitch to Example 7.1?\nYou don't have usage credits yet.\n❯ No, keep my current model\nSet up usage credits\nUpgrade\nenter to confirm · esc to cancel";
    assert_eq!(dialog_reason(screen, "Example 7.1"), Some("needs_choice"));
    assert_eq!(dialog_reason(screen, "Other 7.1"), Some("needs_choice"));
    assert!(!rereads(screen, "Example 7.1"));
    assert_eq!(
        dialog_reason(&format!("{screen}\n─────\n❯\n─────\nstatus"), "Example 7.1"),
        None
    );
    assert_eq!(
        dialog_reason(
            "─────\nSwitch to Example 7.1?\n· Checking usage credits…\nesc to cancel",
            "Example 7.1"
        ),
        Some("checking")
    );
}
#[test]
fn menu_requires_explicit_session_only_action() {
    let body="─────\n  Select model\n  Your pick is the default for new sessions. For other models, use --model.\n  ❯ 1. Example 1.0 ✔\n  2. Other 1.0\n  ▸   More models\n  ◐ Medium effort (default) ←/→ to adjust\n  ↑/↓ to navigate · s to use this session only · enter to save · esc to cancel";
    assert_eq!(menu(body).unwrap().level, Some(1));
    assert!(menu(&body.replace("s to use this session only", "s to save")).is_none());
    assert!(menu(&format!("{body}\nProceed?")).is_none());
}

#[tokio::test]
async fn completion_belongs_to_the_cursor_not_recap_or_history() {
    use crate::terminal::TerminalRuntime;
    let frame = |command: &str, hints: &str| {
        let body=format!("Recap: ❯ /model  Switch model\r\n─────────\r\n❯\u{a0}{command}\r\n─────────\r\n{hints}\x1b[3;9H");
        let rt = TerminalRuntime::test_with_screen_bytes(150, 16, body.as_bytes());
        rt.composer_observer()().unwrap()
    };
    let good="  ❯ /model     Switch model (currently Example 1.0)\r\n    /another   example\r\n  extra status";
    assert_eq!(
        selected_command(&frame("", good)),
        Err("command_not_painted")
    );
    assert_eq!(
        selected_command(&frame("/model", "")),
        Err("completion_missing")
    );
    assert_eq!(
        selected_command(&frame(
            "/model",
            "\r\n  ❯ /model   Switch\r\n             model"
        )),
        Ok(())
    );
    assert_eq!(selected_command(&frame("/model", good)), Ok(()));
    for invalid in [
        " ❯ /models  Switch model",
        " ❯ /other  Skill\r\n ❯ /model  Switch model",
        " /model  Switch model",
        " ❯ /model  Switch\r\n  model…",
        " ❯ /model  Buy credits",
    ] {
        assert!(selected_command(&frame("/model", invalid)).is_err());
    }
    assert!(selected_command(&frame("/model edited", good)).is_err());
}

#[test]
fn wrapped_picker_can_only_be_cancelled_with_both_anchors() {
    let narrow="──────\n  Select model\n  Your pick is the default\n  for new sessions. For\n  other models, use\n  --model.\n    ↑ 1 more\n  ❯ 2. Example 7.1 ✔ For co\n    mplex work\n    ↓ 4 more\n  ● High effort ←/→ to\n  adjust\n  s to use this session\n  only · enter to save ·\n  esc to cancel";
    assert!(menu(narrow).is_none());
    assert!(cancellable(narrow));
    for changed in [
        narrow.replace("Select model", "Trust folder?"),
        narrow.replace("adjust", "adjust Buy credits"),
        narrow.replace("cancel", "continue"),
        narrow.replace('✔', ""),
    ] {
        assert!(!cancellable(&changed))
    }
}

#[test]
fn expand_is_not_save_and_versions_are_never_prefix_matches() {
    let c = json!({"model":{"options":[
        {"id":"example","label":"Example 5.1","efforts":["low","high","max"]},
        {"id":"old","label":"Example 5","group":"More models","efforts":[]}
    ]}});
    assert_eq!(alias(&c, "Example 5.1 ✔").as_deref(), Some("example"));
    assert_eq!(alias(&c, "Example 5 ✔").as_deref(), Some("old"));
    assert_eq!(alias(&c, "Example 5.2 ✔"), None);
    let top = "─────\nSelect model\nYour pick is the default for new sessions.\n1. Example 5.1 ✔\n";
    let bottom = "↑/↓ to navigate · s to use this session only · enter to save · esc to cancel";
    let collapsed =
        format!("{top}❯ ▸   More models\n↑/↓ to navigate · enter to expand · esc to cancel");
    let initial = format!(
        "{}▸ More models\n● High effort ←/→ to adjust\n{bottom}",
        top.replace("1. Example", "❯ 1. Example")
    );
    let (Stage::Menu(a), Action::Key("down")) = menu(&initial)
        .unwrap()
        .decide(None, &c, "model", "old")
        .unwrap()
    else {
        panic!()
    };
    let (Stage::Menu(b), Action::Key("enter")) = menu(&collapsed)
        .unwrap()
        .decide(a.as_ref(), &c, "model", "old")
        .unwrap()
    else {
        panic!()
    };
    assert!(menu(&collapsed.replace("enter to expand", "enter to save")).is_none());
    assert!(menu(&collapsed)
        .unwrap()
        .decide(b.as_ref(), &c, "model", "old")
        .is_err());
    let expanded = format!(
        "{top}❯ ▾ More models\n2. Example 5\n↑/↓ to navigate · enter to collapse · esc to cancel"
    );
    let (Stage::Menu(d), Action::Key("down")) = menu(&expanded)
        .unwrap()
        .decide(b.as_ref(), &c, "model", "old")
        .unwrap()
    else {
        panic!()
    };
    let chosen = format!(
        "{top}▾ More models\n❯ 2. Example 5\n○ Effort not supported for Example 5\n{bottom}"
    );
    assert!(
        matches!(menu(&chosen).unwrap().decide(d.as_ref(),&c,"model","old"),Ok((Stage::Applied{effort,..},Action::Key("s"))) if effort.is_empty())
    );
    let (Stage::Menu(e), Action::Key("right")) = menu(&initial)
        .unwrap()
        .decide(None, &c, "effort", "max")
        .unwrap()
    else {
        panic!()
    };
    let max=initial.replace("● High effort ←/→ to adjust","◈ Max effort ←/→ to adjust\nMay use excessive tokens resulting in long response times or overthinking. Use sparingly for the hardest tasks.");
    assert!(
        matches!(menu(&max).unwrap().decide(e.as_ref(),&c,"effort","max"),Ok((Stage::Applied{effort,..},Action::Key("s"))) if effort=="max")
    );
    assert!(menu(&max.replace("May use", "Buy credits to use")).is_none());
}

#[test]
fn only_an_active_decision_blocks_the_editor_and_no_details_are_needed() {
    for body in [
        "Purchase usage credits",
        "Upgrade to proceed",
        "Sign in to continue",
        "Save as default",
        "Set as default for new sessions",
    ] {
        let modal =
            format!("─────\nSwitch to Example 7?\n{body}\n❯ No\nenter to confirm · esc to cancel");
        assert!(model_choice(&modal));
        assert!(!model_choice(&format!("{modal}\n─────\n❯\n─────\nstatus")));
        assert!(!rereads(&modal, "Example 7"));
    }
    let other =
        "─────\nSwitch to Example 7?\nTry later?\n❯ 1. Yes\nenter to confirm · esc to cancel";
    assert_eq!(dialog_reason(other, "Example 7"), Some("unexpected_dialog"));
    assert!(!model_choice(other));
    let partial = "─────\nSwitch to Example 7?\nChecking usage credits…\nesc to cancel";
    assert!(model_choice(partial));
    assert!(!model_choice(
        "─────\nSelect model\nYour pick is the default for new sessions.\nesc to cancel"
    ));
}

#[test]
fn model_only_receipt_keeps_effort_only_for_the_exact_version() {
    use crate::agent_control::catalog::{Catalog, Model};
    let catalog = Catalog(vec![Model {
        id: "example".into(),
        label: Some("Example 5.6".into()),
        resolved: Some("claude-example-5-6".into()),
        efforts: vec!["low".into(), "high".into()],
        ..Default::default()
    }]);
    let read = |pid, source: &str, effort: &str| {
        let mut controls = catalog.controls("cc101");
        Claude::new(
            &mut controls,
            (pid, 123),
            &catalog,
            Some(("Example 5.6".into(), Some((source.into(), effort.into())))),
        );
        assert_eq!(controls["model"]["current"], "example");
        controls["effort"]["current"].clone()
    };
    assert_eq!(read(41, "claude-example-5-6", "low"), "low");
    assert_eq!(read(42, "Example 5.6", "high"), "high");
    assert_eq!(read(43, "claude-example-5", "low"), Value::Null);
    assert_eq!(read(44, "Example 5.5", "high"), Value::Null);
    assert_eq!(read(45, "claude-example-5-6", "max"), Value::Null);
    assert_eq!(read(41, "claude-example-5-6", "high"), "low");
}
