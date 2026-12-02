use anyhow::Result;
use futures::future::BoxFuture;
use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;

/// One ledger per registered channel, shared by transport and session admission.
#[derive(Debug, Default, Clone)]
pub struct ChannelDropTracker(Arc<Mutex<ChannelDrops>>);

#[derive(Debug, Default)]
pub struct ChannelDrops {
    pub count: u64,
    pub kinds: BTreeSet<String>,
    pub sequences: Option<(i128, i128)>,
}

impl ChannelDropTracker {
    pub fn record(&self, kind: Option<&str>, sequence: Option<&str>) {
        let mut drops = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        drops.count = drops.count.saturating_add(1);
        if let Some(kind) = kind
            && drops.kinds.len() < 8
        {
            drops
                .kinds
                .insert(kind[..kind.floor_char_boundary(64)].to_owned());
        }
        if let Some(seq) = sequence.and_then(|seq| seq.parse().ok()) {
            drops.include_range(seq, seq);
        }
    }

    pub fn take(&self) -> ChannelDrops {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Return a reserved notice when its batch wasn't delivered.
    pub fn restore(&self, reserved: ChannelDrops) {
        let mut drops = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        drops.count = drops.count.saturating_add(reserved.count);
        for kind in reserved.kinds {
            if drops.kinds.len() == 8 {
                break;
            }
            drops.kinds.insert(kind);
        }
        if let Some((min, max)) = reserved.sequences {
            drops.include_range(min, max);
        }
    }
}

impl ChannelDrops {
    fn include_range(&mut self, min: i128, max: i128) {
        self.sequences = Some(match self.sequences {
            Some((lo, hi)) => (lo.min(min), hi.max(max)),
            None => (min, max),
        });
    }
}

/// Claude channel message delivered by an explicitly enabled server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelNotification {
    pub content: String,
    #[serde(default)]
    pub meta: std::collections::BTreeMap<String, String>,
    #[serde(skip)]
    pub instructions: Option<String>,
    #[serde(skip)]
    pub connection: Option<rmcp::Peer<rmcp::RoleClient>>,
    #[serde(skip)]
    pub drops: ChannelDropTracker,
}

impl ChannelNotification {
    pub fn record_drop(&self) {
        self.drops.record(
            self.meta.get("event_kind").map(String::as_str),
            self.meta.get("sequence").map(String::as_str),
        );
    }

    /// Bounds retained payloads before forwarding them to the session queue.
    pub fn is_bounded(&self) -> bool {
        self.instructions
            .as_ref()
            .is_none_or(|text| text.len() <= 2_080)
            && self.content.len()
                + self
                    .meta
                    .iter()
                    .map(|(key, value)| key.len() + value.len())
                    .sum::<usize>()
                <= 6_000
    }
}

/// Forwards typed channel messages to the owning session.
pub type SendChannelMessage =
    Box<dyn Fn(ChannelNotification) -> BoxFuture<'static, Result<()>> + Send + Sync>;
