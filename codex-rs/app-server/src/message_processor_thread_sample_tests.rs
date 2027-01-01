//! Checks how long a sample may run and that every way of ending it removes its private fork.
//! `thread/loaded/list` hides these forks, so the tests inspect the thread manager.

use super::ConnectionSessionState;
use super::MessageProcessor;
use super::message_processor_tracing_tests::build_test_processor_with_state_db;
use crate::outgoing_message::ConnectionId;
use crate::outgoing_message::OutgoingEnvelope;
use crate::transport::AppServerTransport;
use crate::transport::ConnectionOrigin;
use anyhow::Context;
use anyhow::Result;
use app_test_support::MockResponsesConfig;
use codex_core::config::ConfigBuilder;
use codex_login::AuthManager;
use codex_protocol::ThreadId;
use core_test_support::responses;
use core_test_support::streaming_sse::StreamingSseChunk;
use core_test_support::streaming_sse::StreamingSseServer;
use core_test_support::streaming_sse::start_streaming_sse_server;
use pretty_assertions::assert_eq;
use serde_json::Value;
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tempfile::TempDir;
use test_case::test_case;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use tokio::time::timeout;

const CONNECTION: ConnectionId = ConnectionId(1);
const SAMPLE_REQUEST: i64 = 10;
/// Keeps the parent loaded for the whole test.
const UNLOAD_DELAY_SECS: u64 = 1800;
/// Shorter than the 30-second connection drain, so an uncancelled sample fails the test.
const PROMPT: Duration = Duration::from_secs(10);

/// An idle parent thread with a sample whose model response has not started.
struct RunningSample {
    processor: Arc<MessageProcessor>,
    session: Arc<ConnectionSessionState>,
    messages: mpsc::UnboundedReceiver<Value>,
    parent: ThreadId,
    server: StreamingSseServer,
    _home: TempDir,
}

impl RunningSample {
    /// Returns the sample and the sender that releases its model response.
    async fn start(thread_unload_delay_secs: u64) -> Result<(Self, oneshot::Sender<()>)> {
        let (release_response, gate) = oneshot::channel();
        let (server, _) = start_streaming_sse_server(vec![
            vec![StreamingSseChunk {
                gate: None,
                body: responses::sse(vec![
                    responses::ev_assistant_message("parent", "Ready."),
                    responses::ev_completed("parent"),
                ]),
            }],
            vec![StreamingSseChunk {
                gate: Some(gate),
                body: responses::sse(vec![
                    responses::ev_assistant_message("sample", "Prediction"),
                    responses::ev_completed("sample"),
                ]),
            }],
        ])
        .await;
        let home = TempDir::new()?;
        MockResponsesConfig::new(server.uri())
            .with_root_config(&format!(
                "thread_unload_delay_secs = {thread_unload_delay_secs}"
            ))
            .write(home.path())?;
        let config = Arc::new(
            ConfigBuilder::default()
                .codex_home(home.path().to_path_buf())
                .build()
                .await?,
        );
        let auth = AuthManager::shared_from_config(
            config.as_ref(),
            /*enable_codex_api_key_env*/ false,
        )
        .await?;
        // Forking a thread reads its session model IDs from the state database.
        let state_db = codex_rollout::state_db::try_init(config.as_ref()).await?;
        let (processor, mut outgoing) =
            build_test_processor_with_state_db(config, auth, Some(state_db)).await;
        // Keep reading so that a full outgoing queue cannot delay the behavior under test.
        let (sender, messages) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some(envelope) = outgoing.recv().await {
                let (OutgoingEnvelope::ToConnection { message, .. }
                | OutgoingEnvelope::Broadcast { message }) = envelope;
                let message = serde_json::to_value(message).expect("serialize outgoing message");
                if sender.send(message).is_err() {
                    break;
                }
            }
        });
        let mut running = Self {
            processor,
            session: Arc::new(ConnectionSessionState::new(ConnectionOrigin::WebSocket)),
            messages,
            parent: ThreadId::new(),
            server,
            _home: home,
        };
        running
            .send(json!({"id": 1, "method": "initialize", "params": {
                "clientInfo": {"name": "sample-owner", "version": "1"},
                "capabilities": {"experimentalApi": true}
            }}))
            .await;
        running.reply(/*id*/ 1).await?;
        running
            .processor
            .connection_initialized(CONNECTION, running.session.request_attestation())
            .await;
        running
            .send(json!({"id": 2, "method": "thread/start", "params": {}}))
            .await;
        let started = running.reply(/*id*/ 2).await?;
        let parent = started["result"]["thread"]["id"]
            .as_str()
            .context("thread/start returns a thread")?;
        running.parent = ThreadId::from_string(parent)?;
        running
            .send(json!({"id": 3, "method": "turn/start", "params": {
                "threadId": parent, "input": [{"type": "text", "text": "Begin"}]
            }}))
            .await;
        let turn = running.reply(/*id*/ 3).await?;
        running
            .message(|message| message["method"] == "turn/completed")
            .await?;
        running
            .send(
                json!({"id": SAMPLE_REQUEST, "method": "thread/sample", "params": {
                    "threadId": parent,
                    "expectedTurnId": turn["result"]["turn"]["id"],
                    "prompt": "Predict"
                }}),
            )
            .await;
        let Self {
            server, messages, ..
        } = &mut running;
        timeout(PROMPT, async {
            tokio::select! {
                () = server.wait_for_request_count(/*count*/ 2) => Ok(()),
                reply = async {
                    while let Some(message) = messages.recv().await {
                        if message["id"] == SAMPLE_REQUEST {
                            return message;
                        }
                    }
                    Value::Null
                } => Err(anyhow::anyhow!("sample ended before reaching the model: {reply}")),
            }
        })
        .await
        .context("sample did not reach the model")??;
        assert_eq!(running.thread_ids().await.len(), 2);
        Ok((running, release_response))
    }

    async fn send(&self, request: Value) {
        self.processor
            .process_request(
                CONNECTION,
                serde_json::from_value(request).expect("JSON-RPC request"),
                &AppServerTransport::WebSocket {
                    bind_address: "127.0.0.1:0".parse().expect("loopback address"),
                },
                Arc::clone(&self.session),
            )
            .await;
    }

    async fn message(&mut self, matches: impl Fn(&Value) -> bool) -> Result<Value> {
        timeout(PROMPT, async {
            loop {
                let message = self.messages.recv().await.context("outgoing closed")?;
                if matches(&message) {
                    return anyhow::Ok(message);
                }
            }
        })
        .await
        .context("expected message did not arrive")?
    }

    async fn reply(&mut self, id: i64) -> Result<Value> {
        self.message(|message| message["id"] == id && message.get("method").is_none())
            .await
    }

    async fn expect_sample_error(&mut self, expected: &str) -> Result<()> {
        let reply = self.reply(SAMPLE_REQUEST).await?;
        assert_eq!(reply["error"]["message"], expected);
        Ok(())
    }

    async fn thread_ids(&self) -> Vec<ThreadId> {
        self.processor
            .thread_processor
            .thread_manager
            .list_thread_ids()
            .await
    }

    async fn wait_for_thread_ids(&self, expected: &[ThreadId]) -> Result<()> {
        timeout(PROMPT, async {
            while self.thread_ids().await != expected {
                tokio::time::sleep(Duration::from_millis(/*millis*/ 10)).await;
            }
        })
        .await
        .context("loaded threads did not settle")
    }

    async fn shutdown(self) {
        self.processor.clear_runtime_references();
        self.processor.shutdown_threads().await;
    }
}

async fn advance_clock(duration: Duration) {
    tokio::time::pause();
    tokio::time::advance(duration).await;
    tokio::time::resume();
}

#[tokio::test]
async fn sample_returns_a_response_that_starts_after_100_seconds() -> Result<()> {
    let (mut running, release_response) = RunningSample::start(UNLOAD_DELAY_SECS).await?;
    advance_clock(Duration::from_secs(/*secs*/ 100)).await;
    release_response
        .send(())
        .expect("model response is waiting");
    let reply = running.reply(SAMPLE_REQUEST).await?;
    assert_eq!(reply["result"]["text"], "Prediction");
    running.wait_for_thread_ids(&[running.parent]).await?;
    running.shutdown().await;
    Ok(())
}

enum SampleEnd {
    Deadline,
    Cancel,
    Disconnect,
    Drain,
    WorkspaceSwitch,
}

#[test_case(SampleEnd::Deadline; "deadline")]
#[test_case(SampleEnd::Cancel; "cancel")]
#[test_case(SampleEnd::Disconnect; "disconnect")]
#[test_case(SampleEnd::Drain; "drain")]
#[test_case(SampleEnd::WorkspaceSwitch; "workspace_switch")]
#[tokio::test]
async fn ending_a_sample_promptly_removes_its_fork(end: SampleEnd) -> Result<()> {
    let (mut running, _release_response) = RunningSample::start(UNLOAD_DELAY_SECS).await?;
    match end {
        SampleEnd::Deadline => {
            advance_clock(Duration::from_secs(/*secs*/ 121)).await;
            running.expect_sample_error("sample timed out").await?;
        }
        SampleEnd::Cancel => {
            running
                .send(
                    json!({"id": 11, "method": "thread/sample/cancel", "params": {
                        "requestId": SAMPLE_REQUEST
                    }}),
                )
                .await;
            running.expect_sample_error("sample canceled").await?;
        }
        SampleEnd::Disconnect => {
            timeout(
                PROMPT,
                running
                    .processor
                    .connection_closed(CONNECTION, &running.session),
            )
            .await
            .context("sample delayed connection cleanup")?;
        }
        SampleEnd::Drain => {
            let mut active = running.processor.turn_admission.subscribe_active();
            running.processor.turn_admission.begin_drain();
            timeout(PROMPT, active.wait_for(|active| *active == 0))
                .await
                .context("sample delayed the shutdown drain")??;
            running.expect_sample_error("sample canceled").await?;
        }
        SampleEnd::WorkspaceSwitch => {
            let pause = running
                .processor
                .turn_admission
                .pause()
                .await
                .map_err(|error| anyhow::anyhow!(error.message))?;
            // The switch unloads every thread next, so the fork must already be gone.
            assert_eq!(running.thread_ids().await, vec![running.parent]);
            drop(pause);
            running.expect_sample_error("sample canceled").await?;
        }
    }
    running.wait_for_thread_ids(&[running.parent]).await?;
    running.shutdown().await;
    Ok(())
}

#[tokio::test]
async fn parent_unloads_while_its_sample_is_running() -> Result<()> {
    let (mut running, _release_response) =
        RunningSample::start(/*thread_unload_delay_secs*/ 1).await?;
    let parent = running.parent.to_string();
    running
        .send(json!({"id": 11, "method": "thread/unsubscribe", "params": {"threadId": parent}}))
        .await;
    running
        .message(|message| {
            message["method"] == "thread/closed" && message["params"]["threadId"] == parent
        })
        .await?;
    let remaining = running.thread_ids().await;
    assert_eq!(remaining.len(), 1);
    assert_ne!(remaining, vec![running.parent]);
    running
        .send(
            json!({"id": 12, "method": "thread/sample/cancel", "params": {
                "requestId": SAMPLE_REQUEST
            }}),
        )
        .await;
    running.expect_sample_error("sample canceled").await?;
    running.wait_for_thread_ids(&[]).await?;
    running.shutdown().await;
    Ok(())
}
