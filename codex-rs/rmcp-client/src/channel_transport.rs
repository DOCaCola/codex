use std::future::Future;
use std::sync::Arc;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use rmcp::Peer;
use rmcp::RoleClient;
use rmcp::model::JsonRpcMessage;
use rmcp::model::ProtocolVersion;
use rmcp::model::ServerNotification;
use rmcp::service::ClientInitializeError;
use rmcp::service::ClientLifecycleMode;
use rmcp::service::RunningService;
use rmcp::service::RxJsonRpcMessage;
use rmcp::service::TxJsonRpcMessage;
use rmcp::transport::Transport;
use serde::Deserialize;
use serde_json::Value;
use tokio::sync::OwnedSemaphorePermit;
use tokio::sync::Semaphore;
use tokio::sync::mpsc;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;
use tracing::warn;

use crate::channel::ChannelDropTracker;
use crate::channel::ChannelNotification;
use crate::channel::SendChannelMessage;
use crate::elicitation_client_service::ElicitationClientService;

const QUEUED_BYTES: usize = 2 * 1024 * 1024;
type Queued = (Value, OwnedSemaphorePermit);

struct ChannelIntake {
    tx: mpsc::UnboundedSender<Queued>,
    budget: Arc<Semaphore>,
    drops: ChannelDropTracker,
    _lifetime: oneshot::Sender<()>,
}

pub(crate) struct ChannelInbox {
    rx: mpsc::UnboundedReceiver<Queued>,
    closed: oneshot::Receiver<()>,
}

fn record_loss(drops: &ChannelDropTracker, params: &Value) {
    drops.record(
        params.pointer("/meta/event_kind").and_then(Value::as_str),
        params.pointer("/meta/sequence").and_then(Value::as_str),
    );
}

#[derive(Clone)]
pub(crate) struct ChannelRoute {
    send: Arc<SendChannelMessage>,
    drops: ChannelDropTracker,
}

impl ChannelRoute {
    pub(crate) fn new(send: SendChannelMessage) -> Self {
        Self {
            send: Arc::new(send),
            drops: Default::default(),
        }
    }

    pub(crate) fn start(&self, peer: Peer<RoleClient>, mut inbox: ChannelInbox) -> Result<()> {
        let info = peer
            .peer_info()
            .context("channel server information missing")?;
        ensure!(
            info.protocol_version < ProtocolVersion::V_2026_07_28
                && info
                    .capabilities
                    .experimental
                    .as_ref()
                    .is_some_and(|caps| caps.contains_key("claude/channel")),
            "channel registration requires the claude/channel capability and a protocol revision before 2026-07-28"
        );
        let instructions = info.instructions.as_ref().map(|text| {
            let mut bounded = text[..text.floor_char_boundary(2_048)].to_owned();
            if bounded.len() < text.len() {
                bounded.push_str(" [instructions truncated]");
            }
            bounded
        });
        let route = self.clone();
        tokio::spawn(async move {
            while let Some((params, _permit)) = inbox.rx.recv().await {
                let Ok(mut message) = ChannelNotification::deserialize(&params) else {
                    record_loss(&route.drops, &params);
                    warn!("discarding malformed MCP channel message");
                    continue;
                };
                message.drops = route.drops.clone();
                if !message.is_bounded() {
                    message.record_drop();
                    warn!("discarding oversized MCP channel message");
                    continue;
                }
                message.instructions.clone_from(&instructions);
                message.connection = Some(peer.clone());
                // Session admission can wait for a protected slot. A dead connection
                // must not pin that waiter or its session across reconnects.
                tokio::select! {
                    biased;
                    _ = &mut inbox.closed => break,
                    result = (route.send)(message) => if let Err(error) = result {
                        warn!("failed to deliver MCP channel message: {error:#}");
                    },
                }
            }
        });
        Ok(())
    }
}

impl ElicitationClientService {
    pub(crate) async fn serve_with_channels<T: Transport<RoleClient> + 'static>(
        self,
        transport: T,
        lifecycle: ClientLifecycleMode,
        route: Option<&ChannelRoute>,
        cancellation: CancellationToken,
    ) -> Result<(RunningService<RoleClient, Self>, ChannelInbox), ClientInitializeError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let (lifetime, closed) = oneshot::channel();
        let transport = ChannelTransport {
            inner: transport,
            intake: route.map(|route| ChannelIntake {
                tx,
                drops: route.drops.clone(),
                budget: Arc::new(Semaphore::new(QUEUED_BYTES)),
                _lifetime: lifetime,
            }),
        };
        Ok((
            rmcp::service::serve_client_with_lifecycle_and_ct(
                self,
                transport,
                lifecycle,
                cancellation,
            )
            .await?,
            ChannelInbox { rx, closed },
        ))
    }
}

struct ChannelTransport<T> {
    inner: T,
    intake: Option<ChannelIntake>,
}

impl<T: Transport<RoleClient> + 'static> Transport<RoleClient> for ChannelTransport<T> {
    type Error = T::Error;

    fn send(
        &mut self,
        message: TxJsonRpcMessage<RoleClient>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send + 'static {
        self.inner.send(message)
    }

    async fn receive(&mut self) -> Option<RxJsonRpcMessage<RoleClient>> {
        loop {
            let message = self.inner.receive().await?;
            let JsonRpcMessage::Notification(envelope) = message else {
                return Some(message);
            };
            match envelope.notification {
                ServerNotification::CustomNotification(notification)
                    if notification.method == "notifications/claude/channel" =>
                {
                    if let Some(intake) = &self.intake {
                        let params = notification.params.unwrap_or(Value::Null);
                        // Charge the queue entry as well as the payload for tiny messages.
                        let cost = params.to_string().len().saturating_add(size_of::<Queued>());
                        if let Ok(cost) = u32::try_from(cost)
                            && let Ok(permit) =
                                Arc::clone(&intake.budget).try_acquire_many_owned(cost)
                        {
                            let _ = intake.tx.send((params, permit));
                        } else {
                            record_loss(&intake.drops, &params);
                        }
                    }
                }
                _ => return Some(JsonRpcMessage::Notification(envelope)),
            }
        }
    }

    async fn close(&mut self) -> Result<(), Self::Error> {
        self.intake.take();
        self.inner.close().await
    }
}
