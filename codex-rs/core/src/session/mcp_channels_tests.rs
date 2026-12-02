use super::*;
use codex_protocol_test_support::ContentItemTestExt;
use codex_rmcp_client::ChannelNotification;
use pretty_assertions::assert_eq;

fn message(content: &str) -> McpChannelMessage {
    McpChannelMessage {
        deliver_to_active_turn: false,
        registration: Arc::new(()),
        server_key: McpServerKey::unscoped("channel"),
        notification: ChannelNotification {
            drops: Default::default(),
            content: content.to_string(),
            meta: Default::default(),
            instructions: None,
            connection: Default::default(),
        },
    }
}

#[test]
fn eviction_is_per_server_and_preserves_opted_in_and_reserved_ids() {
    let mut state = McpChannelState::default();
    let event = message(&"x".repeat(4_000));
    for i in 0..CHANNEL_QUEUE_CAPACITY {
        let mut item = event.clone();
        item.deliver_to_active_turn = i == 7;
        item.notification
            .meta
            .insert("sequence".into(), i.to_string());
        item.notification
            .meta
            .insert("event_kind".into(), format!("kind{}", i % 2));
        assert!(matches!(state.enqueue(item), Admission::Queued));
    }
    let batch = state.idle_batch().unwrap();
    assert_eq!(state.in_flight, (0..7).collect());
    assert!(batch.context.rendered_len() > MAX_CHANNEL_MESSAGE_BYTES);
    assert!(batch.context.rendered_len() <= MAX_CHANNEL_BATCH_BYTES);
    let mut other = message("other");
    other.server_key = McpServerKey::unscoped("other");
    assert!(matches!(state.enqueue(other), Admission::Queued));
    for _ in 0..2 {
        assert!(matches!(state.enqueue(event.clone()), Admission::Queued));
    }
    state.finish_idle(true, batch.instructions, batch.notices);
    // 0..7 were delivered, 7 was opted in, 8 and 9 were evicted.
    let remaining = state.pending.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    assert_eq!(remaining, [7].into_iter().chain(10..35).collect::<Vec<_>>());
    let batch = state.idle_batch().unwrap();
    let rendered = batch.context.render().expect_text();
    assert_eq!(rendered.matches("host_notice=").count(), 1);
    assert!(rendered.contains("source=\"channel\" host_notice=\"events_dropped\" dropped_count=\"2\" dropped_kinds=\"kind0,kind1\" dropped_sequences=\"8..9\""));
    // A failed start must merge the reserved notice with later drops.
    event
        .notification
        .drops
        .record(Some("other-kind"), Some("-1"));
    state.finish_idle(false, batch.instructions, batch.notices);
    let batch = state.idle_batch().unwrap();
    let rendered = batch.context.render().expect_text();
    assert!(rendered.contains(
        "dropped_count=\"3\" dropped_kinds=\"kind0,kind1,other-kind\" dropped_sequences=\"-1..9\""
    ));
    state.finish_idle(true, batch.instructions, batch.notices);
    assert!(
        !state
            .idle_batch()
            .unwrap()
            .context
            .render()
            .expect_text()
            .contains("host_notice=")
    );
}

#[test]
fn finishing_a_cleared_batch_does_not_acknowledge_replacement_events() {
    let mut state = McpChannelState::default();
    assert!(matches!(state.enqueue(message("old")), Admission::Queued));
    let batch = state.idle_batch().unwrap();
    state.clear();
    assert!(matches!(state.enqueue(message("new")), Admission::Queued));
    state.finish_idle(/*delivered*/ true, batch.instructions, batch.notices);
    assert!(state.instructions.is_empty());
    assert_eq!(state.pending.len(), 1);
    assert_eq!(state.pending[0].1.notification.content, "new");
}

#[test]
fn protected_queue_discards_idle_input_and_backpressures_opted_in_input() {
    let mut state = McpChannelState::default();
    let event = message("repeat");
    for _ in 0..CHANNEL_QUEUE_CAPACITY {
        assert!(matches!(state.enqueue(event.clone()), Admission::Queued));
    }
    let batch = state.idle_batch().unwrap();
    assert!(matches!(state.enqueue(event.clone()), Admission::Discarded));
    let mut active = event;
    active.deliver_to_active_turn = true;
    let Admission::Wait(waiting) = state.enqueue(active) else {
        panic!("protected batch")
    };
    state.finish_idle(true, batch.instructions, batch.notices);
    assert!(matches!(
        state.enqueue((*waiting).clone()),
        Admission::Queued
    ));
    assert!(matches!(state.enqueue(*waiting), Admission::Queued));
    let (active, mut notices) = state.active_fragments();
    assert_eq!(active.len(), 2);
    let rendered = active[0].render().expect_text();
    assert!(rendered.contains("host_notice=\"events_dropped\" dropped_count=\"1\""));
    assert!(!active[1].render().expect_text().contains("host_notice="));
    notices.commit();
    assert!(state.pending.is_empty());
}

#[test]
fn admission_bounds_escaped_context_and_metadata_before_retention() {
    let mut state = McpChannelState::default();
    assert!(matches!(
        state.enqueue(message(&"<".repeat(3_000))),
        Admission::Discarded
    ));
    let mut event = message("hello");
    event
        .notification
        .meta
        .insert("chat_id".to_string(), "x".repeat(6_000));
    assert!(matches!(state.enqueue(event), Admission::Discarded));
    assert!(state.pending.is_empty());
    assert!(matches!(
        state.enqueue(message("bounded")),
        Admission::Queued
    ));
}
