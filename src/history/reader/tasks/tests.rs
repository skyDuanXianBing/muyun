use super::*;

#[test]
fn claude_needs_matching_tool_success_and_status_change() {
    let mut tasks = Tasks::default();
    let call = |name: &str| json!({"type":"assistant","message":{"content":[{"type":"tool_use","id":"t","name":name,"input":{"taskId":"1","description":"verify"}}]}});
    let result = |v: Value| json!({"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t"}]},"toolUseResult":v});
    tasks.claude(&call("TaskCreate"), Some(1));
    assert!(tasks.rows.is_empty());
    tasks.claude(
        &result(json!({"task":{"id":"1","subject":"check"}})),
        Some(2),
    );
    assert_eq!(tasks.rows[0]["state"], "unknown");
    for (ok, to, want) in [
        (true, "in_progress", "running"),
        (false, "completed", "running"),
        (true, "completed", "done"),
    ] {
        tasks.claude(&call("TaskUpdate"), Some(3));
        tasks.claude(
            &result(json!({"success":ok,"taskId":"1","statusChange":{"to":to}})),
            Some(4),
        );
        assert_eq!(tasks.rows[0]["state"], want);
    }
    tasks.claude(&call("Bash"), Some(5));
    tasks.claude(&result(json!({"backgroundTaskId":"sensitive"})), Some(6));
    assert_eq!(tasks.rows[1]["state"], "running");
    tasks.claude(&json!({"type":"user","message":{"content":"<task-notification>completed</task-notification>"}}),Some(7));
    assert_eq!(tasks.rows.len(), 1);
    assert_eq!(tasks.rows[0]["state"], "running");
    assert!(!json!(tasks.rows).to_string().contains("sensitive"));
}

#[test]
fn codex_checks_agent_not_wait_tool_and_requires_command_exit() {
    let mut t = Tasks::default();
    t.codex(&json!({"type":"collab_agent_spawn_end","new_agent_id":"hidden","new_agent_nickname":"worker","status":"running"}),Some(1));
    t.codex(&json!({"type":"collabAgentToolCall","status":"completed","agentsStates":{"hidden":{"status":"running"}}}),Some(2));
    assert_eq!(t.rows[0]["state"], "running");
    t.codex(
        &json!({"type":"collab_waiting_end","statuses":{"hidden":{"completed":"private result"}}}),
        Some(3),
    );
    assert_eq!(t.rows[0]["state"], "done");
    assert_eq!(t.rows[0]["title"], "worker");
    assert!(!json!(t.rows).to_string().contains("private"));
    t.codex(
        &json!({"type":"exec_command_begin","process_id":"a","call_id":"b"}),
        Some(4),
    );
    t.codex(
        &json!({"type":"exec_command_end","call_id":"b","exit_code":1}),
        Some(5),
    );
    assert_eq!(t.rows[1]["state"], "failed");
    t.codex(&json!({"type":"function_call","call_id":"p","name":"update_plan","arguments":json!({"plan":[{"step":"step","status":"in_progress"}]}).to_string()}),None);
    assert_eq!(t.rows.len(), 2);
    t.codex(
        &json!({"type":"function_call_output","call_id":"p","output":"Plan updated"}),
        None,
    );
    assert_eq!(t.rows[2]["title"], "step");
    t.next_turn();
    assert_eq!(t.rows.len(), 1);
}
