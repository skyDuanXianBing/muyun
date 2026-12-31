use super::*;

impl HeadlessServer {
    #[cfg(unix)]
    pub(super) fn prediction_controller(&self, client_id: u64) -> Option<String> {
        let client = self.clients.get(&client_id)?;
        let focus = self.shell_focus_target(client_id)?;
        if !client.shell_surface_active
            || client.outer_terminal_focus == Some(false)
            || self.foreground_client_id != Some(client_id)
            || self.tab_geometry_controllers.get(&focus.tab_id) != Some(&client_id)
            || self.app.state.popup_pane.is_some()
        {
            return None;
        }
        self.app
            .public_pane_id(focus.workspace_index, focus.pane_id)
    }

    pub(super) fn handle_client_shell_endpoint_request(
        &mut self,
        client_id: u64,
        boot_id: String,
        mut request: Box<api::schema::Request>,
    ) -> bool {
        let Some(client) = self.clients.get(&client_id) else {
            return false;
        };
        if !matches!(client.mode, ClientConnectionMode::ClientShell) {
            self.remove_client_and_resize_if_needed(client_id);
            return true;
        }
        let request_id = request.id.clone();
        if !crate::server::client_commands::supports_client_shell_method(&request.method) {
            let message = crate::server::client_commands::error_message(
                boot_id,
                request_id,
                "unsupported_endpoint_command",
                "this method is not available through the client shell command lane",
            );
            self.send_to_client(client_id, message);
            return false;
        }
        if boot_id != self.client_shell_boot_id {
            let message = crate::server::client_commands::error_message(
                boot_id,
                request_id,
                "stale_boot",
                "endpoint command targeted an earlier server boot",
            );
            self.send_to_client(client_id, message);
            return false;
        }
        let surface_active = client.shell_surface_active;
        if let api::schema::Method::ClientShellSurfaceSet(params) = &request.method {
            let Some((changed, projection_revision)) =
                self.set_client_shell_surface_active(client_id, params.active)
            else {
                return false;
            };
            self.send_to_client(
                client_id,
                crate::server::client_commands::success_message_with_result(
                    boot_id,
                    request_id,
                    api::schema::ResponseResult::ClientShellSurfaceSet {
                        active: params.active,
                        projection_revision,
                    },
                ),
            );
            return changed;
        }
        if client.shell_endpoint_command_in_flight {
            let message = crate::server::client_commands::error_message(
                boot_id,
                request_id,
                "endpoint_busy",
                "this endpoint is still processing another command",
            );
            self.send_to_client(client_id, message);
            return false;
        }
        if !surface_active {
            let message = crate::server::client_commands::error_message(
                boot_id,
                request_id,
                "surface_inactive",
                "this method requires an active client shell surface",
            );
            self.send_to_client(client_id, message);
            return false;
        }

        // Only the current input owner can request a hint for its focused
        // pane or consume it. Polling must never promote a background client.
        #[cfg(unix)]
        if matches!(
            request.method,
            api::schema::Method::TranscriptPrediction(_)
                | api::schema::Method::TranscriptAcceptPrediction(_)
        ) {
            let controlled = self.prediction_controller(client_id);
            let result = match request.method {
                api::schema::Method::TranscriptAcceptPrediction(p) => {
                    let queued =
                        controlled.as_ref() == Some(&p.pane_id) && self.app.accept_prediction(p);
                    api::schema::ResponseResult::TranscriptPredictionQueued { queued }
                }
                api::schema::Method::TranscriptPrediction(p)
                    if p.binding.is_none() && controlled.as_ref() == Some(&p.pane_id) =>
                {
                    self.app.read_prediction(p, None).unwrap_or(
                        api::schema::ResponseResult::TranscriptPrediction {
                            suggestion: None,
                            column: 0,
                            row: 0,
                            cols: 0,
                        },
                    )
                }
                _ => api::schema::ResponseResult::TranscriptPrediction {
                    suggestion: None,
                    column: 0,
                    row: 0,
                    cols: 0,
                },
            };
            self.send_to_client(
                client_id,
                crate::server::client_commands::success_message_with_result(
                    boot_id, request_id, result,
                ),
            );
            return false;
        }
        let api_request_id = format!(
            "endpoint:{}:{client_id}:{request_id}",
            self.client_shell_boot_id
        );
        request.id = api_request_id.clone();
        let (respond_to, response_rx) = std::sync::mpsc::channel();
        if let Err(err) = crate::server::client_commands::spawn_response_waiter(
            client_id,
            boot_id.clone(),
            request_id.clone(),
            response_rx,
            self.server_event_tx.clone(),
        ) {
            let message = crate::server::client_commands::error_message(
                boot_id,
                request_id,
                "server_unavailable",
                format!("failed to start endpoint response bridge: {err}"),
            );
            self.send_to_client(client_id, message);
            return false;
        }
        if let Some(client) = self.clients.get_mut(&client_id) {
            client.shell_endpoint_command_in_flight = true;
            // A later source restore has a new projection revision. Keep this request's lease
            // so a delayed worktree response cannot focus a pane after endpoint switching.
            client.shell_endpoint_command_surface_revision = Some(client.shell_projection_revision);
            let deferred_worktree = matches!(
                &request.method,
                api::schema::Method::WorktreeCreate(_)
                    | api::schema::Method::WorktreeRemove(_)
                    | api::schema::Method::WorktreeList(_)
                    | api::schema::Method::WorktreeOpen(_)
            );
            let deferred_navigation = match &request.method {
                api::schema::Method::WorktreeCreate(params) => params.focus,
                api::schema::Method::WorktreeOpen(params) => params.focus,
                _ => false,
            };
            client.shell_deferred_navigation_request_id =
                deferred_worktree.then(|| api_request_id.clone());
            client.shell_deferred_navigation_response = deferred_navigation.then(Vec::new);
        }
        if matches!(request.method, api::schema::Method::HistoryOpen(_)) {
            return self.start_history_open(
                api::ApiRequestMessage {
                    request: *request,
                    respond_to,
                    response_write_complete: None,
                },
                Some(client_id),
            );
        }
        if request.method.is_history_query() {
            return self.handle_api_request_with_shutdown_check_inner(
                api::ApiRequestMessage {
                    request: *request,
                    respond_to,
                    response_write_complete: None,
                },
                true,
                true,
            );
        }
        let foreground_changed = self.promote_client_to_foreground(client_id);
        foreground_changed
            | self.handle_client_shell_api_request(
                client_id,
                api::ApiRequestMessage {
                    request: *request,
                    respond_to,
                    response_write_complete: None,
                },
            )
    }
}
