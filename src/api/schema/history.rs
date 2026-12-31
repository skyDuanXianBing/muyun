use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryListParams {
    pub workspace_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryActiveParams {
    pub pane_ids: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryOpenParams {
    pub workspace_id: String,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct HistoryActiveItem {
    pub pane_id: String,
    pub workspace_id: String,
    pub project_folder: String,
    pub provider: String,
    pub title: Option<String>,
    pub status: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HistoryActive {
    pub revision: String,
    pub items: Vec<HistoryActiveItem>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HistoryOpened {
    pub disposition: String,
    pub workspace_id: String,
    pub tab_id: String,
    pub pane_id: String,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct HistoryAmbiguousError {
    pub code: String,
    pub message: String,
    pub candidate_pane_ids: Vec<String>,
}
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
pub struct HistoryAmbiguousResponse {
    pub id: String,
    pub error: HistoryAmbiguousError,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BackgroundResumeParams {
    pub workspace_id: String,
    pub session_id: String,
    pub source: String,
    pub client_id: String,
    pub expires_at_ms: u64,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscriptSubmitParams {
    pub workspace_id: String,
    pub session_id: String,
    pub pane_id: String,
    pub terminal_id: String,
    pub client_id: String,
    pub expires_at_ms: u64,
    pub text: String,
}
impl std::fmt::Debug for TranscriptSubmitParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TranscriptSubmitParams(redacted)")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscriptSuggestionParams {
    pub workspace_id: String,
    pub session_id: String,
    pub pane_id: String,
    pub terminal_id: String,
    pub answer_anchor: String,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TranscriptHint {
    pub id: String,
    pub text: String,
}
impl std::fmt::Debug for TranscriptHint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TranscriptHint(redacted)")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PredictionBinding {
    pub workspace_id: String,
    pub terminal_id: String,
    pub session_id: String,
    pub answer_anchor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AcceptPredictionParams {
    pub pane_id: String,
    pub suggestion_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PredictionParams {
    pub pane_id: String,
    pub binding: Option<PredictionBinding>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PredictionSettingsParams {
    pub enabled: Option<bool>,
    pub model: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscriptQueueParams {
    #[serde(flatten)]
    pub target: TranscriptTarget,
    pub client_id: String,
    pub expires_at_ms: u64,
    pub queue_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<usize>,
}
impl std::fmt::Debug for TranscriptQueueParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TranscriptQueueParams(redacted)")
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscriptAnswerParams {
    #[serde(flatten)]
    pub target: TranscriptTarget,
    pub client_id: String,
    pub expires_at_ms: u64,
    pub prompt_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub option_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub cancel: bool,
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub confirm: bool,
}
impl std::fmt::Debug for TranscriptAnswerParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TranscriptAnswerParams(redacted)")
    }
}
// V1 cannot gain new refusal codes: older desktop hosts interpret an
// unrecognized error as an uncertain write. V2 explicitly opts in.
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscriptSubmitV2Params {
    #[serde(flatten)]
    pub submit: TranscriptSubmitParams,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<String>,
    #[serde(default, skip_serializing_if = "super::is_false")]
    pub clear_draft: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft_token: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<TranscriptFile>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscriptFile {
    pub path: String,
    pub name: String,
    pub mime: String,
    pub size: u64,
}
impl std::fmt::Debug for TranscriptSubmitV2Params {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TranscriptSubmitV2Params(redacted)")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscriptTarget {
    pub workspace_id: String,
    pub session_id: String,
    pub pane_id: String,
    pub terminal_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscriptEndParams {
    #[serde(flatten)]
    pub target: TranscriptTarget,
    pub client_id: String,
    pub expires_at_ms: u64,
    #[serde(default)]
    pub confirm: bool,
    pub queue_revision: String,
    pub state: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscriptControlParams {
    #[serde(flatten)]
    pub target: TranscriptTarget,
    pub client_id: String,
    pub expires_at_ms: u64,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SourceControlsParams {
    pub workspace_id: String,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LaunchOptionsParams {
    #[serde(flatten)]
    pub target: SourceControlsParams,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranscriptStartParams {
    pub workspace_id: String,
    pub source: String,
    pub cwd: String,
    pub shell: String,
    pub client_id: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FirstSubmitParams {
    pub workspace_id: String,
    pub source: String,
    pub pane_id: String,
    pub terminal_id: String,
    pub start_token: String,
    pub client_id: String,
    pub expires_at_ms: u64,
    pub text: String,
    pub attachments: Vec<TranscriptFile>,
}
impl std::fmt::Debug for FirstSubmitParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FirstSubmitParams(redacted)")
    }
}

impl super::Method {
    pub(crate) fn is_history_query(&self) -> bool {
        matches!(
            self,
            Self::HistoryList(_)
                | Self::HistoryActive(_)
                | Self::TranscriptPrediction(_)
                | Self::TranscriptPredictionSettings(_)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HistoryItem {
    pub key: String,
    pub provider: String,
    pub title: String,
    pub updated_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HistorySource {
    pub provider: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HistoryPage {
    pub workspace_id: String,
    pub revision: String,
    pub items: Vec<HistoryItem>,
    pub next: Option<String>,
    pub sources: Vec<HistorySource>,
}
