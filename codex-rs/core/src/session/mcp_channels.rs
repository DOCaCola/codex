use std::collections::HashMap;
use std::collections::HashSet;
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
use codex_rmcp_client::ChannelDropTracker;
use codex_rmcp_client::ChannelDrops;
use futures::FutureExt;
use tokio::sync::Notify;
use tracing::warn;

use super::Session;
use crate::context::ChannelMessage;
use crate::context::ContextualUserFragment;
use crate::context::channel_message::MAX_CHANNEL_BATCH_BYTES;
use crate::context::channel_message::MAX_CHANNEL_MESSAGE_BYTES;

const CHANNEL_QUEUE_CAPACITY: usize = 32;
const CHANNEL_INSTRUCTION_SOURCES: usize = 64;

/// Session-owned FIFO. Identical notifications remain distinct events.
#[derive(Debug, Default)]
pub(super) struct McpChannelState {
    closed: bool,
    next_id: u64,
    pending: VecDeque<(u64, McpChannelMessage)>,
    in_flight: HashSet<u64>,
    space: Arc<Notify>,
    instructions: VecDeque<(McpServerKey, Option<String>)>,
}

impl McpChannelState {
    fn enqueue(&mut self, message: McpChannelMessage) -> Admission {
        if self.closed {
            return Admission::Discarded;
        }
        if message.server_key.name().len() > 256
            || !message.notification.is_bounded()
            || ChannelMessage::new(
                message.server_key.name(),
                &message.notification,
                /*include_instructions*/ true,
            )
            .rendered_len()
                > MAX_CHANNEL_MESSAGE_BYTES
        {
            warn!("discarding oversized MCP channel context");
            message.notification.record_drop();
            return Admission::Discarded;
        }
        let mut same_server = self
            .pending
            .iter()
            .enumerate()
            .filter(|(_, (_, item))| item.server_key == message.server_key);
        if same_server.clone().count() >= CHANNEL_QUEUE_CAPACITY {
            if let Some((index, (_, evicted))) = same_server.find(|(_, (id, item))| {
                !item.deliver_to_active_turn && !self.in_flight.contains(id)
            }) {
                evicted.notification.record_drop();
                self.pending.remove(index);
            } else if message.deliver_to_active_turn {
                return Admission::Wait(Box::new(message));
            } else {
                message.notification.record_drop();
                return Admission::Discarded;
            }
        }
        self.pending.push_back((self.next_id, message));
        self.next_id += 1;
        Admission::Queued
    }

    fn idle_batch(&mut self) -> Option<IdleBatch> {
        let mut instructions = self.instructions.clone();
        let mut notices = Notices::default();
        let mut context: Option<ChannelMessage> = None;
        for (id, message) in &self.pending {
            let entry = (
                message.server_key.clone(),
                message.notification.instructions.clone(),
            );
            let include = !instructions.contains(&entry);
            if !notices.offer(message, include, |fragment| {
                if let Some(batch) = &mut context {
                    if batch.rendered_len() + 1 + fragment.rendered_len() > MAX_CHANNEL_BATCH_BYTES
                    {
                        return false;
                    }
                    batch.append(fragment);
                } else {
                    context = Some(fragment);
                }
                true
            }) {
                break;
            }
            if include {
                instructions.retain(|(server, _)| server != &message.server_key);
                instructions.push_back(entry);
                if instructions.len() > CHANNEL_INSTRUCTION_SOURCES {
                    instructions.pop_front();
                }
            }
            self.in_flight.insert(*id);
        }
        Some(IdleBatch {
            context: context?,
            instructions,
            notices,
        })
    }

    fn finish_idle(
        &mut self,
        delivered: bool,
        instructions: VecDeque<(McpServerKey, Option<String>)>,
        mut notices: Notices,
    ) {
        if delivered && !self.in_flight.is_empty() {
            self.pending.retain(|(id, _)| !self.in_flight.contains(id));
            self.instructions = instructions;
        }
        if delivered {
            notices.commit();
        }
        self.in_flight.clear();
        self.space.notify_waiters();
    }

    fn active_fragments(&mut self) -> (Vec<ChannelMessage>, Notices) {
        let mut input = Vec::new();
        let mut notices = Notices::default();
        self.pending.retain(|(_, message)| {
            if !message.deliver_to_active_turn {
                return true;
            }
            notices.offer(message, /*include_instructions*/ true, |fragment| {
                input.push(fragment);
                true
            });
            false
        });
        if !input.is_empty() {
            self.space.notify_waiters();
        }
        (input, notices)
    }

    fn clear(&mut self) {
        self.pending.clear();
        self.in_flight.clear();
        self.instructions.clear();
        self.space.notify_waiters();
    }
}

enum Admission {
    Queued,
    Discarded,
    Wait(Box<McpChannelMessage>),
}

struct IdleBatch {
    context: ChannelMessage,
    instructions: VecDeque<(McpServerKey, Option<String>)>,
    notices: Notices,
}

/// Keep losses arriving during dispatch separate from those in the reserved notice.
#[derive(Default)]
struct Notices(HashMap<McpServerKey, (ChannelDropTracker, ChannelDrops)>);

impl Notices {
    fn offer(
        &mut self,
        message: &McpChannelMessage,
        include_instructions: bool,
        accept: impl FnOnce(ChannelMessage) -> bool,
    ) -> bool {
        let server = &message.server_key;
        let fragment =
            ChannelMessage::new(server.name(), &message.notification, include_instructions);
        if !self.0.contains_key(server) {
            let tracker = &message.notification.drops;
            let drops = tracker.take();
            if drops.count != 0 {
                let mut notice = ChannelMessage::drop_notice(server.name(), &drops);
                notice.append(fragment);
                if accept(notice) {
                    self.0.insert(server.clone(), (tracker.clone(), drops));
                    return true;
                }
                tracker.restore(drops);
                return false;
            }
        }
        accept(fragment)
    }

    fn commit(&mut self) {
        self.0.clear();
    }
}

impl Drop for Notices {
    fn drop(&mut self) {
        for (_, (tracker, drops)) in self.0.drain() {
            tracker.restore(drops);
        }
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

    async fn enqueue_mcp_channel_message(&self, mut message: McpChannelMessage) -> Result<()> {
        loop {
            let mut state = self.mcp_channel_state.lock().await;
            match state.enqueue(message) {
                Admission::Queued => {
                    self.mcp_channel_wakeup.notify_one();
                    break;
                }
                Admission::Discarded => break,
                Admission::Wait(waiting) => {
                    let space = Arc::clone(&state.space).notified_owned();
                    drop(state);
                    space.await;
                    message = *waiting;
                }
            }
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
        let IdleBatch {
            context,
            instructions,
            notices,
        } = {
            let mut state = self.mcp_channel_state.lock().await;
            let before = state.pending.len();
            state.pending.retain(|(_, message)| {
                self.services.mcp_runtime.accepts_channel_message(message)
                    && message
                        .notification
                        .connection
                        .as_ref()
                        .is_none_or(|peer| !peer.is_transport_closed())
            });
            if state.pending.len() < before {
                state.space.notify_waiters();
            }
            if let Some(turn) = active.as_ref() {
                if turn.finishing.is_none()
                    && turn.task.as_ref().is_some_and(|task| {
                        task.kind == crate::state::TaskKind::Regular
                            && !task.cancellation_token.is_cancelled()
                    })
                {
                    let (fragments, mut notices) = state.active_fragments();
                    drop(state);
                    if !fragments.is_empty() {
                        let input = fragments
                            .into_iter()
                            .map(|fragment| {
                                super::TurnInput::ResponseItem(
                                    ContextualUserFragment::into(fragment).into(),
                                )
                            })
                            .collect();
                        self.input_queue
                            .extend_pending_input_and_notify_for_turn_state(&turn.turn_state, input)
                            .await;
                        notices.commit();
                    }
                }
                return;
            }
            let Some(batch) = state.idle_batch() else {
                return;
            };
            batch
        };
        drop(active);
        let result = super::turn_input::admit(
            self,
            &tracing::Span::current(),
            TurnInputRequest::new(TurnInput::ResponseItem(ContextualUserFragment::into(
                context,
            )))
            .on_start(TurnStartOptions {
                turn_trigger: Some("mcp_channel".to_string()),
                ..Default::default()
            })
            .into(),
            TurnInputMode::StartIfIdle,
            super::new_submission_id(),
            /*realtime_admission*/ None,
        )
        .await;
        self.mcp_channel_state.lock().await.finish_idle(
            matches!(result, Ok(TurnInputSubmission::Started { .. })),
            instructions,
            notices,
        );
        if let Err(error) = result {
            warn!("could not start MCP channel turn: {error}");
        }
    }

    pub(super) async fn clear_mcp_channels(&self) {
        self.mcp_channel_state.lock().await.clear();
    }

    pub(super) async fn close_mcp_channels(&self) {
        let mut state = self.mcp_channel_state.lock().await;
        state.closed = true;
        state.clear();
    }
}

#[cfg(test)]
#[path = "mcp_channels_tests.rs"]
mod tests;
