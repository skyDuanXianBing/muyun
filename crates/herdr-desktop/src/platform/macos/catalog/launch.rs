//! Only approved, explicitly selected options travel as arguments. Neither
//! user text nor a server-supplied option becomes shell source.
use super::*;

fn gone() -> Value {
    error("option_gone")
}
fn atom(s: &str) -> bool {
    s.len() <= 160
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}
fn checked(source: &str, p: &Value, returned: &Value) -> Result<Vec<String>, Value> {
    let mut args = Vec::<String>::new();
    if let Some(model) = p["model"].as_str() {
        let valid = if source == "pi" {
            model.contains('/') && model.split('/').all(atom)
        } else {
            atom(model)
        };
        if !valid {
            return Err(gone());
        }
        args.extend([
            if source == "codex" { "-m" } else { "--model" }.into(),
            model.into(),
        ]);
    }
    if let Some(level) = p["effort"].as_str() {
        let allowed = matches!(level, "low" | "medium" | "high" | "xhigh" | "max")
            || !super::cc(source) && matches!(level, "off" | "minimal")
            || source == "codex" && matches!(level, "ultra" | "persistent");
        if !allowed {
            return Err(gone());
        }
        let (flag, value) = match source {
            "pi" => ("--thinking", level.to_owned()),
            "codex" => ("-c", format!("model_reasoning_effort=\"{level}\"")),
            id if super::cc(id) => ("--effort", level.to_owned()),
            _ => return Err(gone()),
        };
        args.extend([flag.into(), value])
    }
    if let Some(mode) = p["mode"].as_str() {
        if source != "codex" || !matches!(mode, "read-only" | "workspace-write") {
            return Err(gone());
        }
        args.extend(["-s", mode, "-a", "on-request"].map(String::from));
    }
    if returned != &json!(args) {
        return Err(gone());
    }
    Ok(args)
}
pub(super) fn options(c: &Catalog, launch: &Launch, p: &Value) -> Result<Vec<String>, Value> {
    let mut selected = json!({});
    for k in ["model", "effort", "mode"] {
        if p.get(k).is_some() && p[k] != "@default" {
            selected[k] = string(p, k, 512)?.into()
        }
    }
    if selected == json!({}) {
        return Ok(vec![]);
    }
    selected["confirm"] = (p["confirm"] == true).into();
    let methods = Methods::query(launch);
    let mut target = actions::source(c, p)?;
    let panel = actions::source_controls(launch, &methods, &target)?;
    let choices = actions::selections(&selected, &panel, true)?;
    if let Some(level) = choices["effort"].as_str() {
        if let Some(allowed) = panel["model"]["options"]
            .as_array()
            .and_then(|a| a.iter().find(|m| m["id"] == choices["model"]))
            .and_then(|m| m["efforts"].as_array())
        {
            if !allowed.iter().any(|v| v == level) {
                return Err(gone());
            }
        }
    }
    for k in ["model", "effort", "mode", "confirm"] {
        if let Some(v) = choices.get(k) {
            target[k] = v.clone()
        }
    }
    let result = delivery::call(launch, "transcript.launch_options", target)?;
    if result["type"] != "transcript_launch_options" {
        return Err(gone());
    }
    checked(string(p, "source", 16)?, &choices, &result["args"])
}
pub(super) fn apply(layout: &mut Value, args: &[String]) {
    if args.is_empty() {
        return;
    }
    let root = &mut layout["root"];
    let mut params = String::new();
    let mut unset = String::new();
    for (n, arg) in args.iter().enumerate() {
        let key = format!("MUYUN_OPTION_{n}");
        root["env"][&key] = arg.as_str().into();
        params.push_str(&format!(" \"${key}\""));
        unset.push_str(&format!(" {key}"));
    }
    let script = root["command"][2]
        .as_str()
        .expect("fixed desktop shell template")
        .replace(
            "\nunset MUYUN_FIRST",
            &format!("{params}\nunset{unset} MUYUN_FIRST"),
        );
    root["command"][2] = script.into();
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn launch_pairs_have_one_exact_order_and_defaults_omit_arguments() {
        for (src, p, args) in [
            (
                "pi",
                json!({"model":"provider/family/model","effort":"high"}),
                json!(["--model", "provider/family/model", "--thinking", "high"]),
            ),
            (
                "codex",
                json!({"model":"slug","effort":"high","mode":"workspace-write"}),
                json!([
                    "-m",
                    "slug",
                    "-c",
                    "model_reasoning_effort=\"high\"",
                    "-s",
                    "workspace-write",
                    "-a",
                    "on-request"
                ]),
            ),
            (
                "cc101",
                json!({"model":"alias","effort":"medium"}),
                json!(["--model", "alias", "--effort", "medium"]),
            ),
        ] {
            assert!(checked(src, &p, &args).is_ok());
            assert!(checked(src, &p, &json!(["--unexpected"])).is_err());
            assert!(checked(src, &json!({}), &json!([])).unwrap().is_empty());
        }
        assert!(checked("cc101", &json!({"mode":"plan"}), &json!([])).is_err());
        assert!(checked(
            "pi",
            &json!({"model":"a/../b"}),
            &json!(["--model", "a/../b"])
        )
        .is_err());
        assert!(checked("codex", &json!({"mode":"danger-full-access"}), &json!([])).is_err());
    }
}
