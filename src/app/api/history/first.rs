//! Launch only. The first prompt is a separate checked action, never an
//! argument, environment value or replayable part of the layout.
use super::*;
use crate::history::first::Lease;

const START: &str = r#"set +x
if [ -z "$MUYUN_EMPTY_ROOT" ]; then exec "$0" -il; fi
builtin cd -P -- "$MUYUN_EMPTY_ROOT" && [ . -ef "$MUYUN_EMPTY_ROOT" ] || exit 125
unset MUYUN_EMPTY_ROOT
case "$1" in pi|codex|*/.local/bin/cc[1-9]*) ;; *) exit 125 ;; esac
"$@" || exit $?
exec "$0" -il"#;

impl App {
    pub(crate) fn start_empty(&mut self, id: String, p: TranscriptStartParams) -> String {
        match self.open_first(&p) {
            Ok(result) => encode_success(id, result),
            Err(code) => encode_error(id, code, "could not start an empty session"),
        }
    }

    fn open_first(&mut self, p: &TranscriptStartParams) -> Result<ResponseResult, &'static str> {
        let ws = self
            .state
            .workspaces
            .iter()
            .find(|w| w.id == p.workspace_id)
            .ok_or("workspace_not_found")?;
        let cwd = Path::new(&p.cwd);
        if !cwd.is_absolute()
            || !cwd.is_dir()
            || cwd
                .canonicalize()
                .ok()
                .is_none_or(|path| !path.starts_with(root(ws).0) && path != ws.cached_identity_cwd)
        {
            return Err("original_folder_missing");
        }
        if !matches!(
            p.shell.as_str(),
            "/bin/zsh" | "/bin/bash" | "/bin/sh" | "/opt/homebrew/bin/zsh" | "/usr/local/bin/zsh"
        ) || !crate::history::first::allowed(&p.source, &p.args)
        {
            return Err("denied");
        }
        self.history.initialize();
        let token = self.history.starts.reserve(&p.client_id)?;
        let mut argv = vec![
            p.shell.clone(),
            "-ilc".into(),
            START.into(),
            p.shell.clone(),
            if crate::history::is_cc(&p.source) {
                crate::history::cc_launcher(&p.source)
                    .and_then(|p| p.to_str().map(str::to_owned))
                    .ok_or("cc101_launcher_unavailable")?
            } else {
                p.source.clone()
            },
        ];
        argv.extend(p.args.iter().cloned());
        let params = LayoutApplyParams {
            workspace_id: Some(p.workspace_id.clone()),
            focus: false,
            tab_id: None,
            tab_label: None,
            root: LayoutNode::Pane {
                pane: LayoutPane {
                    command: Some(argv),
                    cwd: Some(p.cwd.clone()),
                    env: std::collections::HashMap::from([(
                        "MUYUN_EMPTY_ROOT".into(),
                        p.cwd.clone(),
                    )]),
                    ..Default::default()
                },
            },
        };
        let json = self.handle_layout_apply("start".into(), params);
        let reply: SuccessResponse = serde_json::from_str(&json).map_err(|_| "start_failed")?;
        let ResponseResult::LayoutApply { layout } = reply.result else {
            return Err("start_unknown");
        };
        let LayoutNode::Pane { pane } = layout.root else {
            return Err("start_unknown");
        };
        let pane_id = pane.pane_id.ok_or("start_unknown")?;
        let (w, key) = self.parse_pane_id(&pane_id).ok_or("start_unknown")?;
        let terminal = self.state.workspaces[w]
            .terminal_id(key)
            .ok_or("start_unknown")?;
        let runtime = self
            .terminal_runtimes
            .get(terminal)
            .ok_or("start_unknown")?;
        let pid = runtime.child_pid().ok_or("start_unknown")?;
        let revision = runtime.input_revision().ok_or("start_unknown")?;
        let terminal_id = terminal.to_string();
        let lease = Lease::new(
            p,
            pane_id.clone(),
            layout.tab_id.clone(),
            terminal_id.clone(),
            pid,
            revision,
        );
        self.history.starts.grant(token.clone(), lease);
        if crate::history::is_cc(&p.source) {
            self.history.isolate(terminal_id.clone(), pid);
        }
        Ok(ResponseResult::TranscriptStarted {
            workspace_id: p.workspace_id.clone(),
            tab_id: layout.tab_id,
            pane_id,
            terminal_id,
            start_token: token,
        })
    }
    pub(crate) fn first_lease(&mut self, p: &FirstSubmitParams) -> Result<Lease, &'static str> {
        self.history.starts.consume(p)
    }
}
