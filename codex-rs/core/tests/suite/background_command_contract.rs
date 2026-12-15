//! Retention of completed commands under cache pressure.
use super::*;
use core_test_support::responses::mount_sse_once;
use core_test_support::responses::sse_response;
use pretty_assertions::assert_eq;
use wiremock::Mock;
use wiremock::matchers::method;

async fn mount_waiting_response(harness: &TestCodexHarness) {
    Mock::given(method("POST"))
        .respond_with(sse_response(sse(vec![
            ev_assistant_message("waiting", "waiting-for-command"),
            ev_completed("waiting-response"),
        ])))
        .with_priority(10)
        .mount(harness.server())
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cache_pressure_evicts_all_delivered_results_without_another_reservation() -> Result<()> {
    skip_if_no_network!(Ok(()));
    let harness = managed_harness().await?;
    mount_waiting_response(&harness).await;
    let mut old_ids = Vec::new();
    for round in 0..8 {
        let gate = format!("release-{round}");
        let command = gated_command().replace("release", &gate);
        let launches = (0..8)
            .map(|index| {
                ev_function_call(
                    &format!("launch-{round}-{index}"),
                    "exec_command",
                    &json!({"cmd": command, "execution_mode": "background"}).to_string(),
                )
            })
            .chain([ev_completed("launch")])
            .collect();
        mount_sse_once(harness.server(), sse(launches)).await;
        submit_unified_exec_turn(harness.test(), "run", PermissionProfile::Disabled).await?;
        wait_for_event(&harness.test().codex, |event| {
            matches!(event, EventMsg::AgentMessage(message) if message.message == "waiting-for-command")
        }).await;
        let processes = harness.test().codex.list_background_terminals().await;
        assert_eq!(processes.len(), 8);
        if round < 7 {
            old_ids.extend(processes.into_iter().map(|process| process.process_id));
        }
        harness.write_file(&gate, "go").await?;
        wait_for_event(&harness.test().codex, |event| {
            matches!(event, EventMsg::TurnComplete(_))
        })
        .await;
    }
    let reads = old_ids
        .iter()
        .enumerate()
        .map(|(index, id)| {
            ev_function_call(
                &format!("read-{index}"),
                "write_stdin",
                &json!({"session_id": id.parse::<i32>().unwrap(), "chars": ""}).to_string(),
            )
        })
        .chain([ev_completed("read-cache")])
        .collect::<Vec<_>>();
    mount_sse_once(harness.server(), sse(reads)).await;
    submit_unified_exec_turn(
        harness.test(),
        "read retired output",
        PermissionProfile::Disabled,
    )
    .await?;
    wait_for_event(&harness.test().codex, |event| {
        matches!(event, EventMsg::TurnComplete(_))
    })
    .await;
    let requests = harness.server().received_requests().await.unwrap();
    let request: Value = requests.last().unwrap().body_json()?;
    for index in 0..old_ids.len() {
        let item = request["input"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| {
                item["type"] == "function_call_output" && item["call_id"] == format!("read-{index}")
            })
            .unwrap();
        assert!(item["output"].to_string().contains("Unknown process id"));
    }
    Ok(())
}
