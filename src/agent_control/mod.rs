//! Local session controls. Discovery never runs on the app/render thread.
mod catalog;
mod codex_rpc;
mod defaults;
mod launch;
mod listing;
pub(crate) mod live;
mod pi;
pub(crate) mod slash;
#[cfg(test)]
mod tests;

use crate::api::{
    self,
    schema::{Method, ResponseResult, SuccessResponse},
};
use std::sync::{Arc, LazyLock};

pub(super) type Result<T> = std::result::Result<T, &'static str>;

pub(crate) fn pi_image_models() -> Result<Vec<String>> {
    Ok(catalog::load("pi")?
        .0
        .into_iter()
        .filter(|m| m.vision)
        .map(|m| m.id)
        .collect())
}

pub(crate) fn workspace(method: &Method) -> Option<&str> {
    match method {
        Method::TranscriptSourceControls(p) | Method::TranscriptRefreshSourceControls(p) => {
            Some(&p.workspace_id)
        }
        Method::TranscriptLaunchOptions(p) => Some(&p.target.workspace_id),
        _ => None,
    }
}

fn evaluate(method: Method, root: &std::path::Path) -> Result<ResponseResult> {
    let force = matches!(method, Method::TranscriptRefreshSourceControls(_));
    match method {
        Method::TranscriptSourceControls(p) | Method::TranscriptRefreshSourceControls(p) => {
            let (options, refreshing) = listing::get(&p.source, force)?;
            Ok(ResponseResult::TranscriptSourceControls {
                refreshing,
                controls: defaults::panel(&options, &p.source, root),
            })
        }
        Method::TranscriptLaunchOptions(p) => {
            let (options, _) = listing::get(&p.target.source, false)?;
            Ok(ResponseResult::TranscriptLaunchOptions {
                args: launch::args(&p, &options)?,
            })
        }
        _ => Err("unsupported"),
    }
}

pub(crate) fn discover(msg: api::ApiRequestMessage, root: Option<std::path::PathBuf>) {
    static SLOTS: LazyLock<Arc<tokio::sync::Semaphore>> =
        LazyLock::new(|| Arc::new(tokio::sync::Semaphore::new(9)));
    let id = msg.request.id;
    let reply = msg.respond_to;
    let fail = |code| {
        let _ = reply.send(crate::server::client_commands::error_response(
            id.clone(),
            code,
            "options unavailable",
        ));
    };
    let Some(root) = root else {
        return fail("unavailable");
    };
    let Ok(permit) = SLOTS.clone().try_acquire_owned() else {
        return fail("conflict");
    };
    let sender = reply.clone();
    let request_id = id.clone();
    if std::thread::Builder::new()
        .name("agent-catalog".into())
        .spawn(move || {
            let _permit = permit;
            let response = match evaluate(msg.request.method, &root) {
                Ok(result) => serde_json::to_string(&SuccessResponse {
                    id: request_id,
                    result,
                })
                .unwrap_or_default(),
                Err(code) => crate::server::client_commands::error_response(
                    request_id,
                    code,
                    "options unavailable",
                ),
            };
            let _ = sender.send(response);
        })
        .is_err()
    {
        fail("unavailable")
    }
}
