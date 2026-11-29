use std::collections::VecDeque;
use std::sync::Arc;

use anyhow::Result;
use codex_mcp::McpChannelMessage;
use codex_mcp::McpServerKey;
use codex_mcp::SendMcpChannelMessage;
use codex_protocol::turn_input::TurnInput;
use codex_protocol::turn_input::TurnInputMode;
use codex_protocol::turn_input::TurnInputRequest;
use codex_protocol::turn_input::TurnInputSubmission;
use codex_protocol::turn_input::TurnStartOptions;
use futures::FutureExt;
use tracing::warn;

use super::Session;
use crate::context::ChannelMessage;
use crate::context::ContextualUserFragment;
use crate::context::channel_message::MAX_CHANNEL_CONTEXT_BYTES;

const CHANNEL_QUEUE_CAPACITY: usize = 16;
const CHANNEL_INSTRUCTION_SOURCES: usize = 64;

/// Session-owned FIFO. Identical notifications remain distinct events.
#[derive(Debug, Default)]
pub(super) struct McpChannelState {
    closed: bool,
    pending: VecDeque<McpChannelMessage>,
    instructions: VecDeque<(McpServerKey, Option<String>)>,
}

impl McpChannelState {
    fn enqueue(&mut self, message: McpChannelMessage) -> bool {
        if message.server_key.name().len() > 256
            || !message.notification.is_bounded()
            || ChannelMessage::new(
                message.server_key.name(),
                &message.notification,
                /*include_instructions*/ true,
            )
            .rendered_len()
                > MAX_CHANNEL_CONTEXT_BYTES
        {
            warn!("discarding oversized MCP channel context");
            return false;
        }
        if self.closed {
            return false;
        }
        // A backlog of idle-only notices must not prevent an opted-in event
        // from waking the active turn. Never evict items in an idle dispatch batch.
        let limit = CHANNEL_QUEUE_CAPACITY + usize::from(message.deliver_to_active_turn);
        if self.pending.len() >= limit {
            warn!("MCP channel queue full; discarding incoming event");
            return false;
        }
        self.pending.push_back(message);
        true
    }
}

impl Session {
    pub(super) fn new_mcp_channel_sender(self: &Arc<Self>) -> SendMcpChannelMessage {
        let session = Arc::downgrade(self);
        Arc::new(move |message| {
            let session = session.clone();
            async move {
                let Some(session) = session.upgrade() else {
                    return Ok(());
                };
                session.enqueue_mcp_channel_message(message).await
            }
            .boxed()
        })
    }

    pub(super) fn mcp_channel_sender(self: &Arc<Self>) -> SendMcpChannelMessage {
        self.mcp_channel_sender
            .get_or_init(|| self.new_mcp_channel_sender())
            .clone()
    }

    async fn enqueue_mcp_channel_message(&self, message: McpChannelMessage) -> Result<()> {
        if self.mcp_channel_state.lock().await.enqueue(message) {
            self.mcp_channel_wakeup.notify_one();
        }
        Ok(())
    }

    /// Runs only in the submission loop, serialized with user input and interruption.
    #[expect(
        clippy::await_holding_invalid_type,
        reason = "deliver channel context atomically to a live regular turn"
    )]
    pub(super) async fn dispatch_mcp_channels(self: &Arc<Self>) {
        let active = self.active_turn.lock().await;
        let (count, context, instructions) = {
            let mut state = self.mcp_channel_state.lock().await;
            state.pending.retain(|message| {
                self.services.mcp_runtime.accepts_channel_message(message)
                    && message
                        .notification
                        .connection
                        .as_ref()
                        .is_none_or(|peer| !peer.is_transport_closed())
            });
            if let Some(turn) = active.as_ref() {
                if turn.finishing.is_none()
                    && turn.task.as_ref().is_some_and(|task| {
                        task.kind == crate::state::TaskKind::Regular
                            && !task.cancellation_token.is_cancelled()
                    })
                {
                    let mut input = Vec::new();
                    state.pending.retain(|message| {
                        if !message.deliver_to_active_turn {
                            return true;
                        }
                        let fragment = ChannelMessage::new(
                            message.server_key.name(),
                            &message.notification,
                            /*include_instructions*/ true,
                        );
                        input.push(super::TurnInput::ResponseItem(
                            ContextualUserFragment::into(fragment).into(),
                        ));
                        false
                    });
                    drop(state);
                    if !input.is_empty() {
                        self.input_queue
                            .extend_pending_input_and_notify_for_turn_state(&turn.turn_state, input)
                            .await;
                    }
                }
                return;
            }
            let mut instructions = state.instructions.clone();
            let mut context: Option<ChannelMessage> = None;
            let mut count = 0;
            for message in &state.pending {
                let entry = (
                    message.server_key.clone(),
                    message.notification.instructions.clone(),
                );
                let include_instructions = !instructions.contains(&entry);
                let fragment = ChannelMessage::new(
                    message.server_key.name(),
                    &message.notification,
                    include_instructions,
                );
                if let Some(context) = &mut context {
                    if context.rendered_len() + 1 + fragment.rendered_len()
                        > MAX_CHANNEL_CONTEXT_BYTES
                    {
                        break;
                    }
                    context.append(fragment);
                } else {
                    context = Some(fragment);
                }
                if include_instructions {
                    instructions.retain(|(server, _)| server != &message.server_key);
                    instructions.push_back(entry);
                    if instructions.len() > CHANNEL_INSTRUCTION_SOURCES {
                        instructions.pop_front();
                    }
                }
                count += 1;
            }
            let Some(context) = context else { return };
            (count, context, instructions)
        };
        drop(active);
        let result = super::turn_input::handle(
            self,
            TurnInputRequest::new(TurnInput::ResponseItem(ContextualUserFragment::into(
                context,
            )))
            .on_start(TurnStartOptions {
                turn_trigger: Some("mcp_channel".to_string()),
                ..Default::default()
            }),
            TurnInputMode::StartIfIdle,
            super::new_submission_id(),
        )
        .await;
        match result {
            Ok(TurnInputSubmission::Started { .. }) => {
                let mut state = self.mcp_channel_state.lock().await;
                state.pending.drain(..count);
                state.instructions = instructions;
            }
            Ok(_) => {}
            Err(error) => {
                warn!("could not start MCP channel turn: {error}");
            }
        }
    }

    pub(super) async fn clear_mcp_channels(&self) {
        let mut state = self.mcp_channel_state.lock().await;
        state.pending.clear();
        state.instructions.clear();
    }

    pub(super) async fn close_mcp_channels(&self) {
        let mut state = self.mcp_channel_state.lock().await;
        state.closed = true;
        state.pending.clear();
    }
}

#[cfg(test)]
#[path = "mcp_channels_tests.rs"]
mod tests;
