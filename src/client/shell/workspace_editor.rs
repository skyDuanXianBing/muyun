use super::*;

impl ClientShellState {
    pub(super) fn can_open_local_workspace_directory(&self) -> bool {
        self.active_endpoint_id.is_local()
            && self.config.keybinding_source == ClientShellKeybindingSource::Local
    }

    pub(super) fn begin_open_workspace_directory(
        &mut self,
        workspace_id: String,
        target: impl Into<WorkspaceDirectoryRequest>,
        outcome: &mut ClientShellInput,
    ) {
        let target = target.into();
        if !self.can_open_local_workspace_directory() || !target.is_available() {
            return;
        }
        let Some((directory, is_git)) = self.snapshot.as_deref().and_then(|snapshot| {
            snapshot
                .workspaces
                .iter()
                .find(|workspace| workspace.workspace_id == workspace_id)
                .map(|workspace| {
                    (
                        workspace.new_workspace_cwd.clone(),
                        workspace.worktree.is_some() || workspace.branch.is_some(),
                    )
                })
        }) else {
            return;
        };
        if !is_git {
            let (repaint, actions) = self.workspace_directory_action(directory, target);
            outcome.repaint |= repaint;
            outcome.actions.extend(actions);
            return;
        }
        // workspace.get is a public API method, but is not advertised by the TUI command lane.
        // worktree.list is supported by existing servers and returns this checkout's path.
        let method =
            crate::api::schema::Method::WorktreeList(crate::api::schema::WorktreeListParams {
                workspace_id: Some(workspace_id.clone()),
                cwd: None,
                trust_repository: false,
            });
        if !self.supports_endpoint_method(&method) {
            tracing::warn!(%workspace_id, ?target, "workspace directory action requires worktree.list");
            outcome.repaint |= self.receive_workspace_directory_request_error(
                target,
                "This server cannot resolve Git checkout directories (worktree.list is unavailable).".into(),
            );
            return;
        }
        self.push_endpoint_method_with_kind(
            method,
            PendingEndpointKind::OpenWorkspaceDirectory {
                workspace_id,
                target,
            },
            outcome,
        );
    }

    pub(super) fn complete_open_workspace_directory(
        &mut self,
        workspace_id: String,
        target: impl Into<WorkspaceDirectoryRequest>,
        result: Result<crate::api::schema::ResponseResult, ClientShellEndpointError>,
    ) -> (bool, Vec<ClientShellAction>) {
        let target = target.into();
        if !self.can_open_local_workspace_directory() || !target.is_available() {
            return (false, Vec::new());
        }
        match result {
            Ok(crate::api::schema::ResponseResult::WorktreeList { source, .. })
                if source
                    .source_workspace_id
                    .as_deref()
                    .is_none_or(|source_id| source_id == workspace_id) =>
            {
                self.workspace_directory_action(source.source_checkout_path, target)
            }
            Ok(_) => (
                self.receive_workspace_directory_request_error(
                    target,
                    "The server returned an unexpected workspace.".into(),
                ),
                Vec::new(),
            ),
            Err(error) => {
                tracing::warn!(%workspace_id, ?target, error = %error.message, "could not resolve workspace directory");
                (true, Vec::new())
            }
        }
    }

    fn workspace_directory_action(
        &mut self,
        directory: String,
        target: WorkspaceDirectoryRequest,
    ) -> (bool, Vec<ClientShellAction>) {
        if directory.is_empty() {
            return (
                self.receive_workspace_directory_request_error(
                    target,
                    "The workspace has no directory.".into(),
                ),
                Vec::new(),
            );
        }
        let action = match target {
            WorkspaceDirectoryRequest::Open(target) => ClientShellAction::OpenWorkspaceDirectory {
                directory: directory.into(),
                target,
            },
            WorkspaceDirectoryRequest::CopyPath => {
                ClientShellAction::ClipboardWrite(directory.into_bytes())
            }
        };
        (false, vec![action])
    }

    fn receive_workspace_directory_request_error(
        &mut self,
        target: WorkspaceDirectoryRequest,
        message: String,
    ) -> bool {
        match target {
            WorkspaceDirectoryRequest::Open(target) => {
                self.receive_workspace_directory_launch_error(target, message)
            }
            WorkspaceDirectoryRequest::CopyPath => self.push_endpoint_notice(
                ClientEndpointNoticeKind::Rejected,
                "copy_path",
                "Could not copy path",
                message,
            ),
        }
    }

    pub(crate) fn receive_workspace_directory_launch_error(
        &mut self,
        target: WorkspaceDirectoryTarget,
        message: String,
    ) -> bool {
        let (action, title) = match target {
            WorkspaceDirectoryTarget::VsCode => ("vscode_launch", "Could not open VS Code"),
            WorkspaceDirectoryTarget::Finder => ("finder_launch", "Could not open Finder"),
        };
        self.push_endpoint_notice(ClientEndpointNoticeKind::Rejected, action, title, message)
    }
}
