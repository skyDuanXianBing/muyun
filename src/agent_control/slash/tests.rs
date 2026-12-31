use super::*;

fn find<'a>(items: &'a [Value], key: &str) -> &'a Value {
    items.iter().find(|v| v["name"] == key).unwrap()
}
#[test]
fn origin_ambiguity_redirects_and_stale_ids_cannot_send() {
    let rows = json!([{"name":"quit","source":"prompt"},{"name":"demo","source":"prompt","description":"do it","filePath":"private"},{"name":"skill:demo","source":"skill"},{"name":"malformed\n","source":"prompt"},{"name":"script","source":"extension"}]);
    let items = build("pi", "s", &rows).unwrap();
    assert!(!json!(items).to_string().contains("private"));
    for name in ["/quit", "/model", "/new", "/script"] {
        assert!(allows(&items, find(&items, name)["id"].as_str().unwrap(), name).is_err());
    }
    assert_eq!(find(&items, "/new")["opens"], "new");
    let id = find(&items, "/demo")["id"].as_str().unwrap();
    assert!(allows(&items, id, "/demo args").is_ok());
    for text in [
        "/demo2",
        "/demo\n/quit",
        " /demo",
        "/demo \x1b",
        "/demo\tbad",
        "/quit",
    ] {
        assert!(allows(&items, id, text).is_err());
    }
    assert!(allows(&build("pi", "other", &rows).unwrap(), id, "/demo").is_err());
    assert_eq!(
        allows(&build("pi", "s", &json!([])).unwrap(), id, "/demo"),
        Err("option_gone")
    );
}
#[test]
fn codex_requires_real_skill_syntax_and_current_enabled_state() {
    let items=build("codex","s",&json!([{"name":"docs","enabled":true,"description":"search guides"},{"name":"inactive","enabled":false}])).unwrap();
    let skill = find(&items, "/skill:docs");
    assert_eq!(skill["note"], "search guides");
    let id = skill["id"].as_str().unwrap();
    assert!(allows(&items, id, "$docs search").is_ok());
    assert!(allows(&items, id, "/skill:docs search").is_err());
    assert!(!items.iter().any(|v| v["insert"] == "$inactive"));
    let compact = find(&items, "/compact");
    assert!(compact["confirm"].is_string());
    assert!(allows(&items, compact["id"].as_str().unwrap(), "/compact").is_ok());
}
#[test]
fn claude_ambiguous_or_executable_commands_are_terminal_only() {
    let items=build("cc101","s",&json!([{"name":"example","source":"prompt"},{"name":"example","source":"skill"},{"name":"other","source":"prompt","restricted":true}])).unwrap();
    for cmd in ["/example", "/other", "/clear", "/logout"] {
        assert_eq!(find(&items, cmd)["terminal"], true);
    }
}
#[test]
#[ignore = "requires installed Pi and Codex CLIs, no model requests"]
fn local_catalogs() {
    let cwd = std::env::current_dir().unwrap();
    for source in ["pi", "codex"] {
        let items = load(source, &cwd, 0, "test").unwrap();
        let count = items.iter().filter(|v| v["kind"] == "skill").count();
        eprintln!("{source}: {} commands, {count} skills", items.len());
        assert!(count > 0);
    }
}
