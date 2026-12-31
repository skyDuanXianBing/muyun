#[cfg(unix)]
mod delivery;
#[cfg(unix)]
mod end;
#[cfg(unix)]
mod first;
use super::{
    responses::{encode_error, encode_success},
    App,
};
use crate::{
    api::schema::*,
    history::{Candidate, Checked, Decision, Evidence, Scope, Session},
    terminal::TerminalId,
    workspace::Workspace,
};
use std::{collections::HashSet, path::Path};

fn root(ws: &Workspace) -> (&Path, Option<&str>) {
    let selected = &ws.cached_identity_cwd;
    if let Some(w) = ws.worktree_space() {
        // A worktree membership can describe a parent opened from a
        // subdirectory. Never replace that selection with the checkout root.
        let dir = if selected.starts_with(&w.checkout_path) {
            selected
        } else {
            &w.checkout_path
        };
        (dir, Some(&w.key))
    } else {
        (selected, ws.git_space().map(|g| g.checkout_key.as_str()))
    }
}
// portable-pty may substitute HOME when its cwd disappears after preflight.
// Check in the child too, after any login scripts. No argument is shell code.
#[cfg(unix)]
fn history_argv(
    shell: &str,
    provider: &str,
    argv: &[String],
    cwd: &Path,
) -> Result<Vec<String>, &'static str> {
    if !cwd.is_absolute() || !cwd.is_dir() {
        return Err("original_folder_missing");
    }
    if provider == "codex" {
        return crate::app::agent_resume::codex_login_argv(shell, argv, cwd);
    }
    let tool = argv.first().ok_or("history_launch_failed")?;
    if Path::new(tool).is_absolute() && !Path::new(tool).is_file() {
        return Err("history_launch_failed");
    }
    let mut args = vec![
        "/bin/sh".into(),
        "-c".into(),
        r#"cd -P -- "$1" && [ . -ef "$1" ] || exit 125; shift; exec "$@""#.into(),
        "history-resume".into(),
        cwd.to_str().ok_or("original_folder_missing")?.into(),
    ];
    args.extend_from_slice(argv);
    Ok(args)
}

#[cfg(all(test, unix))]
#[test]
fn original_folder_matrix_for_resumed_providers() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::process::{Command, Stdio};
    let base = std::env::temp_dir().join(format!("history-resume-cwd-{}", std::process::id()));
    std::fs::create_dir(&base).unwrap();
    let base = base.canonicalize().unwrap();
    std::fs::create_dir_all(base.join("repo/.git")).unwrap();
    std::fs::create_dir_all(base.join("repo/sub dir")).unwrap();
    std::fs::create_dir_all(base.join("plain")).unwrap();
    std::fs::create_dir_all(base.join("checkout")).unwrap();
    std::fs::write(base.join("checkout/.git"), "gitdir: fixture").unwrap();
    symlink(base.join("repo/sub dir"), base.join("alias")).unwrap();
    std::fs::write(
        base.join(".zshrc"),
        "builtin cd /\ncodex() { pwd -P > \"$HOME/observed\"; exit 0; }\n",
    )
    .unwrap();
    for source in ["pi", "cc101", "codex"] {
        if source == "codex" && !Path::new("/bin/zsh").exists() {
            continue;
        }
        let tool = base.join(source);
        std::fs::write(&tool, "#!/bin/sh\npwd -P > \"$HOME/observed\"\n").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o700)).unwrap();
        let exe = if source == "codex" {
            source.to_owned()
        } else {
            tool.to_str().unwrap().to_owned()
        };
        let argv = vec![exe, "resume".to_owned(), "record".to_owned()];
        for kind in ["plain", "repo", "repo/sub dir", "checkout", "alias"] {
            let cwd = base.join(kind);
            let args = history_argv("/bin/zsh", source, &argv, &cwd).unwrap();
            let result = Command::new(&args[0])
                .args(&args[1..])
                .env_clear()
                .env("HOME", &base)
                .env("ZDOTDIR", &base)
                .env("PATH", "/bin:/usr/bin")
                .env("TERM", "dumb")
                .current_dir(&base)
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert!(result.status.success(), "{source} {kind}");
            assert_eq!(
                std::fs::read_to_string(base.join("observed"))
                    .unwrap()
                    .trim(),
                cwd.canonicalize().unwrap().to_str().unwrap()
            );
            std::fs::remove_file(base.join("observed")).unwrap();
        }
        assert_eq!(
            history_argv("/bin/zsh", source, &argv, &base.join("missing")).unwrap_err(),
            "original_folder_missing"
        );
    }
    std::fs::remove_dir_all(base).unwrap();
}
fn failure(id: String, code: &str) -> String {
    encode_error(
        id,
        code,
        match code {
            "workspace_not_found" => "workspace no longer exists",
            "history_stale" => "refresh the history page",
            "history_launch_failed" => "the session tool could not be started",
            "still_exiting" => "the previous session process has not exited",
            _ => "session history is unavailable",
        },
    )
}
fn conflict(id: String, code: &str, candidate_pane_ids: Vec<String>) -> String {
    serde_json::to_string(&HistoryAmbiguousResponse {
        id,
        error: HistoryAmbiguousError {
            code: code.into(),
            message: "session may already be open; inspect the candidate panes".into(),
            candidate_pane_ids,
        },
    })
    .unwrap_or_default()
}
// OSC 7501 may report only a state. Its "agent" placeholder is a display
// label, not evidence that a new tool replaced this terminal's session.
fn history_identity(
    t: &crate::terminal::TerminalState,
    launch: Option<&str>,
    isolated: bool,
) -> Option<(String, Option<Session>)> {
    let reported = super::super::creation::terminal_agent_session_info(t).filter(|s| {
        matches!(
            (s.source.as_str(), s.agent.as_str()),
            ("herdr:pi", "pi") | ("herdr:codex", "codex") | ("herdr:claude", "claude")
        ) && t.session_ref_is_current(&crate::agent_resume::AgentSessionRef {
            kind: s.kind,
            value: s.value.clone(),
        })
    });
    let label = match t.effective_agent_label() {
        Some("agent") if t.program_status_active() => isolated
            .then_some("cc101")
            .or(launch)
            .or_else(|| reported.as_ref().map(|s| s.agent.as_str()))?,
        label => label.or(launch)?,
    }
    .to_owned();
    let session = reported.filter(|s| s.agent == label).map(|s| match s.kind {
        crate::agent_resume::AgentSessionRefKind::Id => Session::Id(s.value),
        crate::agent_resume::AgentSessionRefKind::Path => Session::Path(s.value.into()),
    });
    let provider = if label == "claude" && isolated {
        "cc101".into()
    } else {
        label
    };
    Some((provider, session))
}

impl App {
    #[cfg(unix)]
    pub(crate) fn control_root(&self, workspace_id: &str) -> Option<std::path::PathBuf> {
        let ws = self
            .state
            .workspaces
            .iter()
            .find(|w| w.id == workspace_id)?;
        Some(root(ws).0.to_owned())
    }

    fn history_scope(&self, workspace_id: &str) -> Result<Scope, &'static str> {
        let ws = self
            .state
            .workspaces
            .iter()
            .find(|w| w.id == workspace_id)
            .ok_or("workspace_not_found")?;
        if self
            .pending_restored_worktree_spaces
            .iter()
            .any(|(wid, _)| wid == &ws.id)
        {
            return Err("history_unavailable");
        }
        let (path, key) = root(ws);
        let mut other_roots: Vec<_> = self
            .state
            .workspaces
            .iter()
            .filter(|w| w.id != ws.id)
            .map(|w| root(w).0.to_owned())
            .collect();
        other_roots.sort();
        other_roots.dedup();
        Ok(Scope {
            workspace_id: ws.id.clone(),
            root: path.into(),
            checkout_key: key.map(str::to_owned),
            other_roots,
        })
    }
    pub(super) fn handle_history_list(&mut self, id: String, params: HistoryListParams) -> String {
        match self.history_scope(&params.workspace_id).and_then(|s| {
            self.history
                .list(s, params.limit.unwrap_or(5), params.cursor.as_deref())
        }) {
            Ok(p) => encode_success(id, ResponseResult::HistoryPage(p)),
            Err("invalid_params") => {
                encode_error(id, "invalid_params", "limit must be between 1 and 25")
            }
            Err(code) => failure(id, code),
        }
    }
    fn history_terminal(
        &self,
        ws: &Workspace,
        pane: String,
        tid: &TerminalId,
        focusable: bool,
    ) -> Option<Evidence> {
        let t = self.state.terminals.get(tid)?;
        let runtime = self.terminal_runtimes.get(tid)?;
        let pid = runtime.child_pid()?;
        if t.pending_agent_resume_plan.is_some() || t.restore_error.is_some() {
            return None;
        }
        let launch = self.history.launch_provider(tid.as_str(), pid);
        let (provider, session) =
            history_identity(t, launch, self.history.isolated(tid.as_str(), pid))?;
        Some(Evidence {
            pane,
            workspace: ws.id.clone(),
            root: root(ws).0.to_owned(),
            cwd: t.cwd.clone(),
            terminal: tid.to_string(),
            pid,
            provider,
            session,
            settled: t.state == crate::detect::AgentState::Idle
                && !t.managed_agent_launch_pending(),
            trust_foreground: None,
            #[cfg(unix)]
            input_revision: runtime.input_revision(),
            window: t.terminal_title_stripped(),
            focusable,
        })
    }
    fn history_panes(&self) -> Vec<Evidence> {
        let mut out = Vec::new();
        for (i, ws) in self.state.workspaces.iter().enumerate() {
            for tab in &ws.tabs {
                for (&pane, state) in &tab.panes {
                    if let Some(e) = self.public_pane_id(i, pane).and_then(|p| {
                        self.history_terminal(ws, p, &state.attached_terminal_id, true)
                    }) {
                        out.push(e);
                    }
                }
            }
        }
        if let Some((popup, ws)) = self
            .state
            .popup_pane
            .as_ref()
            .zip(self.state.active.and_then(|i| self.state.workspaces.get(i)))
        {
            if let Some(e) = self.history_terminal(ws, String::new(), &popup.terminal_id, false) {
                out.push(e);
            }
        }
        // Only open/resume preflight and its writer-side recheck inspect
        // blocked, unbound Claude panes. Never scan every active title poll.
        #[cfg(unix)]
        for e in &mut out {
            if e.session.is_none() && matches!(e.provider.as_str(), "cc101" | "claude") {
                e.trust_foreground = self
                    .state
                    .terminals
                    .get(e.terminal.as_str())
                    .filter(|t| t.state == crate::detect::AgentState::Blocked)
                    .and_then(|t| self.terminal_runtimes.get(&t.id))
                    .and_then(|rt| {
                        let identity = crate::history::delivery::foreground(e)?;
                        let screen = rt.detection_text().to_ascii_lowercase();
                        [
                            "yes, i trust this folder",
                            "no, exit",
                            "enter to confirm",
                            "esc to cancel",
                        ]
                        .iter()
                        .all(|s| screen.contains(s))
                        .then_some(identity)
                    });
            }
        }
        out
    }
    pub(super) fn handle_history_active(
        &mut self,
        id: String,
        params: HistoryActiveParams,
    ) -> String {
        let mut seen = HashSet::new();
        let mut panes = Vec::new();
        for p in params.pane_ids {
            if !seen.insert(p.clone()) {
                continue;
            }
            if seen.len() > 32 {
                return encode_error(
                    id,
                    "invalid_params",
                    "at most 32 distinct panes are allowed",
                );
            }
            let Some((i, pane)) = self.parse_pane_id(&p) else {
                continue;
            };
            if self.public_pane_id(i, pane).as_deref() != Some(&p) {
                continue;
            }
            let ws = &self.state.workspaces[i];
            if let Some(e) = ws
                .pane_state(pane)
                .and_then(|state| self.history_terminal(ws, p, &state.attached_terminal_id, true))
            {
                panes.push(e);
            }
        }
        encode_success(
            id,
            ResponseResult::HistoryActive(self.history.active(panes)),
        )
    }
    pub(crate) fn prepare_history_open(
        &mut self,
        params: &HistoryOpenParams,
    ) -> Result<(Candidate, Vec<Evidence>), &'static str> {
        let scope = self.history_scope(&params.workspace_id)?;
        let candidate = self.history.candidate(&scope, &params.key)?;
        self.history.retain_terminals(|tid, pid| {
            self.state
                .terminals
                .get(tid)
                .and_then(|t| self.terminal_runtimes.get(&t.id))
                .and_then(|r| r.child_pid())
                == Some(pid)
        });
        Ok((candidate, self.history_panes()))
    }
    pub(crate) fn refresh_history_open(&mut self, params: &HistoryOpenParams) {
        if let Ok(scope) = self.history_scope(&params.workspace_id) {
            self.history.refresh_stale(&scope, &params.key);
        }
    }
    pub(crate) fn set_checked_history(&mut self, checked: Option<Checked>) {
        self.history.checked = checked;
    }
    pub(super) fn handle_history_open(&mut self, id: String, params: HistoryOpenParams) -> String {
        let Some(checked) = self.history.checked.take() else {
            return failure(id, "history_unavailable");
        };
        self.open_checked_history(id, params, checked, false)
    }
    pub(crate) fn open_checked_history(
        &mut self,
        id: String,
        params: HistoryOpenParams,
        checked: Checked,
        background: bool,
    ) -> String {
        let c = &checked.candidate;
        if c.key != params.key
            || self.history_scope(&params.workspace_id).ok().as_ref() != Some(&c.scope)
            || (!background && self.history.candidate(&c.scope, &c.key).is_err())
        {
            return failure(id, "history_stale");
        }
        // An open can have been checked on a worker before the old pane
        // closed. Check again on the one writer, before focus or creation.
        #[cfg(unix)]
        if let Err(code) = self.history.exits.check(&c.desktop_id()) {
            return failure(id, code);
        }
        let panes = self.history_panes();
        let current = self
            .state
            .active
            .and_then(|i| self.public_pane_id(i, self.state.workspaces[i].focused_pane_id()?));
        let (ws_idx, tab_idx, pane, disposition) = match self.history.decide(
            &checked,
            &panes,
            if background { None } else { current.as_deref() },
        ) {
            Decision::Unavailable => return failure(id, "history_unavailable"),
            Decision::Pending(ids) => return conflict(id, "history_identity_pending", ids),
            Decision::Ambiguous(ids) => return conflict(id, "history_ambiguous", ids),
            Decision::Focus(p) => {
                let Some((w, pane)) = self.parse_pane_id(&p) else {
                    return failure(id, "history_stale");
                };
                let Some(t) = self.state.workspaces[w].find_tab_index_for_pane(pane) else {
                    return failure(id, "history_stale");
                };
                if !background {
                    self.focus_api_pane(w, pane);
                }
                (w, t, pane, if background { "existing" } else { "focused" })
            }
            Decision::Create => {
                let Some(w) = self.parse_workspace_id(&c.scope.workspace_id) else {
                    return failure(id, "workspace_not_found");
                };
                let (rows, cols) = self.state.new_pane_size(crate::ui::NewPanePlacement::Alone);
                let appearance = self.pane_host_terminal_appearance();
                if !c.cwd.is_absolute() || !c.cwd.is_dir() {
                    self.history.refresh_stale(&c.scope, &c.key);
                    return ReasonErrorResponse::missing_history_folder(id);
                }
                #[cfg(unix)]
                let login = match history_argv(
                    &self.state.default_shell,
                    &c.provider,
                    &checked.argv,
                    &c.cwd,
                ) {
                    Ok(argv) => Some(argv),
                    Err("original_folder_missing") => {
                        return ReasonErrorResponse::missing_history_folder(id)
                    }
                    Err(code) => {
                        return encode_error(id, code, "unsupported history launch arguments")
                    }
                };
                #[cfg(not(unix))]
                let login: Option<Vec<String>> = None;
                let result = self.state.workspaces[w].create_tab_argv_command(
                    rows,
                    cols,
                    c.cwd.clone(),
                    login.as_deref().unwrap_or(&checked.argv),
                    vec![],
                    self.state.pane_scrollback_limit_bytes,
                    self.state.host_terminal_theme,
                    appearance,
                );
                let Ok((t, mut terminal, runtime)) = result else {
                    return failure(
                        id,
                        if background {
                            "resume_failed"
                        } else {
                            "history_launch_failed"
                        },
                    );
                };
                let pane = self.state.workspaces[w].tabs[t].root_pane;
                terminal.launch_argv = None;
                if let Some(pid) = runtime.child_pid() {
                    self.history
                        .register_launch(terminal.id.to_string(), pid, &checked);
                }
                self.finish_created_tab(w, t, terminal, runtime, None, !background);
                (w, t, pane, "created")
            }
        };
        #[cfg(unix)]
        if background {
            self.history.exits.opened(&c.desktop_id());
        }
        encode_success(
            id,
            ResponseResult::HistoryOpened(HistoryOpened {
                disposition: disposition.into(),
                workspace_id: self.public_workspace_id(ws_idx),
                tab_id: self.public_tab_id(ws_idx, tab_idx).unwrap_or_default(),
                pane_id: self.public_pane_id(ws_idx, pane).unwrap_or_default(),
            }),
        )
    }
    pub(super) fn isolated_history_pane(&self, ws_idx: usize, pane: crate::layout::PaneId) -> bool {
        self.state.workspaces[ws_idx]
            .pane_state(pane)
            .is_some_and(|s| {
                self.terminal_runtimes
                    .get(&s.attached_terminal_id)
                    .and_then(|r| r.child_pid())
                    .is_some_and(|pid| self.history.isolated(s.attached_terminal_id.as_str(), pid))
            })
    }
    #[cfg(unix)]
    pub(crate) fn isolated_history_panes(&self) -> Vec<String> {
        let mut panes = Vec::new();
        for (w, ws) in self.state.workspaces.iter().enumerate() {
            for pane in ws.tabs.iter().flat_map(|t| t.panes.keys()) {
                if self.isolated_history_pane(w, *pane) {
                    panes.extend(self.public_pane_id(w, *pane));
                }
            }
        }
        panes
    }
    #[cfg(unix)]
    pub(crate) fn restore_history_isolation(&mut self, panes: &[String]) {
        for p in panes {
            if let Some((i, pane)) = self.parse_pane_id(p) {
                if let Some(s) = self.state.workspaces[i].pane_state(pane) {
                    if let Some(pid) = self
                        .terminal_runtimes
                        .get(&s.attached_terminal_id)
                        .and_then(|r| r.child_pid())
                    {
                        self.history
                            .isolate(s.attached_terminal_id.to_string(), pid);
                    }
                }
            }
        }
    }
}
#[cfg(test)]
impl App {
    #[cfg(unix)]
    pub(crate) fn test_pending_exit(&mut self, session: &str, foreground: (u32, u64)) {
        self.history.exits.closed(
            session,
            crate::history::delivery::ExitWatch::fixture(foreground),
        );
    }

    pub(crate) fn use_test_history_directory(&mut self, root: std::path::PathBuf) {
        self.history = crate::history::test_service(root);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::{Agent, AgentState, ProgramStatus};
    use std::time::Instant;

    #[test]
    fn history_program_status_keeps_verified_sessions_but_not_conflicting_names() {
        for (tool, label) in [
            (Agent::Pi, "pi"),
            (Agent::Codex, "codex"),
            (Agent::Claude, "claude"),
        ] {
            let mut t = crate::terminal::TerminalState::new(TerminalId::alloc(), "/tmp".into());
            t.set_persisted_agent_session(crate::agent_resume::PersistedAgentSession {
                source: format!("herdr:{label}"),
                agent: label.into(),
                session_ref: crate::agent_resume::AgentSessionRef::id("fixture").unwrap(),
            });
            for agent in [Some(tool), None, Some(Agent::Amp)] {
                t.set_program_status_at(
                    Some(ProgramStatus {
                        agent,
                        state: AgentState::Blocked,
                    }),
                    Instant::now(),
                );
                let (provider, session) = history_identity(&t, None, false).unwrap();
                if agent == Some(Agent::Amp) {
                    assert_eq!(provider, "amp");
                    assert!(session.is_none());
                } else {
                    assert_eq!(provider, label);
                    assert!(matches!(session, Some(Session::Id(id)) if id == "fixture"));
                }
                assert_eq!(t.state, AgentState::Blocked);
            }
        }
    }

    #[test]
    fn history_program_status_without_app_does_not_guess_the_source() {
        let mut t = crate::terminal::TerminalState::new(TerminalId::alloc(), "/tmp".into());
        t.set_program_status_at(
            Some(ProgramStatus {
                agent: None,
                state: AgentState::Working,
            }),
            Instant::now(),
        );
        assert!(history_identity(&t, None, false).is_none());
        for provider in ["pi", "codex", "cc101"] {
            assert_eq!(
                history_identity(&t, Some(provider), false).unwrap().0,
                provider
            );
        }
        assert_eq!(history_identity(&t, None, true).unwrap().0, "cc101");
        assert_eq!(t.effective_agent_label(), Some("agent"));
    }
}
