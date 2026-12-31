use super::*;
#[test]
fn session_keys_require_explicit_opt_in_and_no_default_write() {
    assert!(matches!(session_key(SESSION), Ok(Action::Key("s"))));
    assert!(matches!(session_key(STICKY), Ok(Action::Key("enter"))));
    for bad in [
        "enter default · esc back",
        BACK,
        "s session · enter default",
        "",
    ] {
        assert!(session_key(bad).is_err())
    }
}
#[test]
fn menu_must_be_the_active_tail_with_an_unambiguous_selection() {
    let menu="Select Model and Effort\n› 1. Test Name (current)  details\n  2. Other  details\n↓\nenter select · esc back";
    let parsed = Menu::parse(menu).unwrap();
    assert_eq!(slug(name(parsed.row().unwrap())), "test-name");
    assert!(parsed.below);
    for bad in [
        format!("{menu}\n› prompt"),
        menu.replace("  2.", "› 2."),
        menu.replace("2.", "3."),
        menu.replace("› ", "  "),
    ] {
        assert!(Menu::parse(&bad).is_none());
    }
    assert_eq!(level("More reasoning…"), None);
    assert_eq!(level("Extra high (current)"), Some("xhigh"));
}

#[test]
fn footer_reads_only_complete_catalog_pairs_at_the_bottom() {
    let c = json!({"model":{"options":[{"id":"demo-2-small","label":"Demo-2-Small","efforts":["low","high","xhigh"]}]},"effort":{"options":[{"id":"low"},{"id":"high"},{"id":"xhigh"}]}});
    for (line, level) in [
        ("Demo 2 Small low fast · /project · 40%", "low"),
        ("demo-2-small high", "high"),
        ("Demo 2 Small extra high · /p", "xhigh"),
    ] {
        let screen = format!("quoted\n─────\n› input\n─────\n  {line}\n  help");
        assert_eq!(
            footer(&screen, &c),
            Some(("demo-2-small".into(), level.into()))
        );
    }
    for screen in [
        "Demo 2 Small high · /x",
        "─────\nDemo 2 Small low\n─────\n› draft\n─────\nhelp",
        "─────\nDemo 2 Small hi…",
        "─────\nDemo 2 high fast · /x",
        "─────\nDemo 2 Small medium",
    ] {
        assert_eq!(footer(screen, &c), None)
    }
}
