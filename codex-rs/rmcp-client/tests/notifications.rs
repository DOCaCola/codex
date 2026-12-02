use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use codex_rmcp_client::ElicitationAction;
use codex_rmcp_client::ElicitationResponse;
use codex_rmcp_client::InProcessTransportFactory;
use codex_rmcp_client::LocalStdioServerLauncher;
use codex_rmcp_client::RmcpClient;
use codex_utils_cargo_bin::CargoBinError;
use futures::FutureExt as _;
use pretty_assertions::assert_eq;
use rmcp::model::ClientCapabilities;
use rmcp::model::Implementation;
use rmcp::model::InitializeRequestParams;
use rmcp::model::ProtocolVersion;
use serde_json::json;
use tokio::sync::mpsc;

struct TestWire(mpsc::UnboundedSender<tokio::io::DuplexStream>);

impl InProcessTransportFactory for TestWire {
    fn open(
        &self,
    ) -> futures::future::BoxFuture<'static, std::io::Result<tokio::io::DuplexStream>> {
        let (client, server) = tokio::io::duplex(64 * 1024);
        self.0.send(server).unwrap();
        async move { Ok(client) }.boxed()
    }
}

#[tokio::test]
async fn channel_buffers_before_initialize_reply_and_counts_full_intake() -> anyhow::Result<()> {
    use rmcp::RoleServer;
    use rmcp::model::ClientJsonRpcMessage;
    use rmcp::model::CustomNotification;
    use rmcp::model::InitializeResult;
    use rmcp::model::ServerJsonRpcMessage;
    use rmcp::model::ServerNotification;
    use rmcp::model::ServerResult;
    use rmcp::transport::IntoTransport;
    use rmcp::transport::Transport;

    let (tx, mut rx) = mpsc::unbounded_channel();
    let client = RmcpClient::new_in_process_client(Arc::new(TestWire(tx))).await?;
    let mut wire = IntoTransport::<RoleServer, _, _>::into_transport(rx.recv().await.unwrap());
    let (tx, mut rx) = mpsc::unbounded_channel();
    let version = ProtocolVersion::V_2025_06_18;
    let handshake = client.initialize(
        InitializeRequestParams::default().with_protocol_version(version.clone()),
        Some(Duration::from_secs(10)),
        Box::new(|_, _| panic!("unexpected elicitation")),
        Some(Box::new(move |notification| {
            tx.send(notification).unwrap();
            async { Ok(()) }.boxed()
        })),
    );
    let (initialized, sent) = tokio::join!(handshake, async {
        let Some(ClientJsonRpcMessage::Request(request)) = wire.receive().await else {
            anyhow::bail!("expected initialize");
        };
        for sequence in 0..400 {
            let params = json!({"content":"x".repeat(5_800), "meta":{"sequence": sequence.to_string(), "event_kind":"update"}});
            wire.send(ServerJsonRpcMessage::notification(
                ServerNotification::CustomNotification(CustomNotification::new(
                    "notifications/claude/channel",
                    Some(params),
                )),
            ))
            .await?;
        }
        let mut info = InitializeResult::default().with_protocol_version(version);
        info.capabilities
            .experimental
            .get_or_insert_default()
            .insert("claude/channel".into(), Default::default());
        wire.send(ServerJsonRpcMessage::response(
            ServerResult::InitializeResult(info),
            request.id,
        ))
        .await?;
        anyhow::Ok(())
    });
    sent?;
    initialized?;
    let first = tokio::time::timeout(Duration::from_secs(5), rx.recv())
        .await?
        .unwrap();
    assert_eq!(first.meta["sequence"], "0");
    let drops = first.drops.take();
    assert!((1..400).contains(&drops.count));
    let retained = 400 - drops.count;
    assert_eq!(drops.sequences, Some((i128::from(retained), 399)));
    assert_eq!(drops.kinds.into_iter().collect::<Vec<_>>(), ["update"]);
    tokio::time::timeout(Duration::from_secs(5), async {
        for i in 1..retained {
            assert_eq!(rx.recv().await.unwrap().meta["sequence"], i.to_string());
        }
    })
    .await?;
    client.shutdown().await;
    Ok(())
}

fn stdio_server_bin() -> Result<PathBuf, CargoBinError> {
    codex_utils_cargo_bin::cargo_bin("test_stdio_server")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn channel_startup_burst_is_forwarded_in_wire_order() -> anyhow::Result<()> {
    let inbox = tempfile::NamedTempFile::new()?;
    let malformed = json!({"content": "invalid", "meta": {"chat_id": 17}});
    let oversized = json!({"content": "x".repeat(6_001)});
    let mut burst = format!("{malformed}\n{oversized}\n");
    for sequence in 0..64 {
        let data = json!({"content": "Build failed", "meta": {"sequence": sequence.to_string()}});
        burst.push_str(&format!("{data}\n"));
    }
    std::fs::write(inbox.path(), burst)?;
    let client = RmcpClient::new_stdio_client(
        stdio_server_bin()?.into(),
        Vec::<OsString>::new(),
        Some(HashMap::from([(
            "MCP_TEST_CHANNEL_INBOX".into(),
            inbox.path().as_os_str().to_owned(),
        )])),
        &[],
        /*cwd*/ None,
        Arc::new(LocalStdioServerLauncher::new(std::env::current_dir()?)),
    )
    .await?;
    let (notification_tx, mut notification_rx) = mpsc::channel(1);

    client
        .initialize(
            InitializeRequestParams::new(
                ClientCapabilities::default(),
                Implementation::new("codex-test", "0.0.0-test"),
            )
            .with_protocol_version(ProtocolVersion::V_2025_06_18),
            Some(Duration::from_secs(5)),
            Box::new(|_, _| {
                async {
                    Ok(ElicitationResponse {
                        action: ElicitationAction::Accept,
                        content: Some(json!({})),
                        meta: None,
                    })
                }
                .boxed()
            }),
            Some(Box::new(move |notification| {
                let notification_tx = notification_tx.clone();
                async move {
                    if notification.meta["sequence"] == "0" {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                    notification_tx.send(notification).await?;
                    Ok(())
                }
                .boxed()
            })),
        )
        .await?;

    let notification = tokio::time::timeout(Duration::from_secs(5), notification_rx.recv())
        .await?
        .expect("notification callback should remain connected");
    assert_eq!(notification.content, "Build failed");
    assert_eq!(
        notification.meta,
        std::collections::BTreeMap::from([("sequence".to_string(), "0".to_string())])
    );
    assert!(notification.instructions.is_some());
    let peer = notification.connection.expect("notification transport");
    assert!(!peer.is_transport_closed());
    tokio::time::timeout(Duration::from_secs(5), async {
        for sequence in 1..64 {
            let notification = notification_rx.recv().await.expect("burst notification");
            assert_eq!(notification.meta["sequence"], sequence.to_string());
        }
    })
    .await?;
    client.shutdown().await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while !peer.is_transport_closed() {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    Ok(())
}

#[tokio::test]
async fn channel_registration_requires_live_server_capability() -> anyhow::Result<()> {
    let client = RmcpClient::new_stdio_client(
        stdio_server_bin()?.into(),
        Vec::<OsString>::new(),
        None,
        &[],
        /*cwd*/ None,
        Arc::new(LocalStdioServerLauncher::new(std::env::current_dir()?)),
    )
    .await?;
    let error = client
        .initialize(
            InitializeRequestParams::new(
                ClientCapabilities::default(),
                Implementation::new("channel-test", "1"),
            )
            .with_protocol_version(ProtocolVersion::V_2025_06_18),
            Some(Duration::from_secs(5)),
            Box::new(|_, _| async { anyhow::bail!("unexpected elicitation") }.boxed()),
            Some(Box::new(|_| async { Ok(()) }.boxed())),
        )
        .await
        .expect_err("server must declare channel capability");
    assert!(error.to_string().contains("claude/channel"));
    client.shutdown().await;
    Ok(())
}
