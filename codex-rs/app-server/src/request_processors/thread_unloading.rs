//! Existing subscriber/idle unload countdown, including opted-in registry work.
use super::thread_lifecycle::ListenerTaskContext;
use super::*;
use crate::thread_state::SubscriptionState;
use codex_core::ThreadEvictionPolicy;
use tokio::time::Instant;

// The active listener watches retaining subscriptions. After shutdown the relay
// watches all notification recipients, including passive observers.
pub(super) struct UnloadSchedule {
    delay: Duration,
    subscribers: watch::Receiver<(SubscriptionState, Instant)>,
    relay_only: bool,
    has_background_work: bool,
    thread_status_rx: watch::Receiver<ThreadStatus>,
    is_active: (bool, Instant),
}

impl UnloadSchedule {
    pub(super) fn new(
        delay: Duration,
        subscribers: watch::Receiver<(SubscriptionState, Instant)>,
        thread_status_rx: watch::Receiver<ThreadStatus>,
    ) -> Self {
        let is_active = (
            matches!(*thread_status_rx.borrow(), ThreadStatus::Active { .. }),
            Instant::now(),
        );
        Self {
            delay,
            subscribers,
            relay_only: false,
            has_background_work: false,
            thread_status_rx,
            is_active,
        }
    }

    pub(super) fn set_background_work(&mut self, pending: bool) {
        self.has_background_work = pending;
        self.sync_activity();
    }

    fn sync_activity(&mut self) {
        let is_active = self.has_background_work
            || matches!(*self.thread_status_rx.borrow(), ThreadStatus::Active { .. });
        if self.is_active.0 != is_active {
            self.is_active = (is_active, Instant::now());
        }
    }

    pub(super) fn unloading_target(&mut self) -> Option<(Instant, ThreadEvictionPolicy)> {
        self.sync_activity();
        if self.is_active.0 {
            return None;
        }
        let (state, since) = *self.subscribers.borrow();
        let policy = match state {
            SubscriptionState::Owned => return None,
            SubscriptionState::Observed if self.relay_only => return None,
            SubscriptionState::Observed => ThreadEvictionPolicy::PreserveSessionState,
            SubscriptionState::Unsubscribed => ThreadEvictionPolicy::Standard,
        };
        Some((since.max(self.is_active.1).checked_add(self.delay)?, policy))
    }

    pub(super) fn due_policy(&mut self) -> Option<ThreadEvictionPolicy> {
        let (target, policy) = self.unloading_target()?;
        (target <= Instant::now()).then_some(policy)
    }

    pub(super) fn note_thread_activity_observed(&mut self) {
        if !self.is_active.0 {
            // A zero delay still needs backoff when a live resource prevents eviction.
            let backoff = Duration::from_secs(/*secs*/ 1).saturating_sub(self.delay);
            self.is_active = (false, Instant::now() + backoff);
        }
    }

    pub(super) fn start_relay(&mut self) {
        self.relay_only = true;
        self.has_background_work = false;
        self.is_active = (false, Instant::now());
    }
}

pub(super) struct UnloadingState {
    conversation: std::sync::Weak<CodexThread>,
    thread_id: ThreadId,
    outgoing: Arc<OutgoingMessageSender>,
    thread_state_manager: ThreadStateManager,
    pub(super) schedule: UnloadSchedule,
    job_timers: Vec<codex_app_server_protocol::CodexdcBackgroundJobTimer>,
}

impl UnloadingState {
    pub(super) async fn new(
        listener_task_context: &ListenerTaskContext,
        thread_id: ThreadId,
        conversation: Arc<CodexThread>,
        delay: Duration,
        subscribers: watch::Receiver<(SubscriptionState, Instant)>,
        thread_status_rx: watch::Receiver<ThreadStatus>,
    ) -> Self {
        let mut schedule = UnloadSchedule::new(delay, subscribers, thread_status_rx);
        schedule.set_background_work(conversation.has_live_background_work().await);
        Self {
            conversation: Arc::downgrade(&conversation),
            thread_id,
            outgoing: Arc::clone(&listener_task_context.outgoing),
            thread_state_manager: listener_task_context.thread_state_manager.clone(),
            schedule,
            job_timers: Vec::new(),
        }
    }

    pub(super) async fn refresh_background_work(
        &mut self,
    ) -> Option<codex_app_server_protocol::CodexdcBackgroundWorkState> {
        // Shutdown relays outlive their runtime and must not keep it resident.
        let Some(conversation) = self
            .conversation
            .upgrade()
            .filter(|_| !self.schedule.relay_only)
        else {
            self.schedule.set_background_work(false);
            return None;
        };
        let core = conversation.background_work_state().await;
        let pending = core.pending;
        let state = codex_app_server_protocol::CodexdcBackgroundWorkState {
            background_jobs_enabled: conversation.background_jobs_enabled(),
            job_timers: core
                .job_timers
                .into_iter()
                .map(
                    |timer| codex_app_server_protocol::CodexdcBackgroundJobTimer {
                        item_id: timer.item_id,
                        process_id: timer.process_id,
                        started_at_ms: timer.started_at_ms,
                        explicit_timeout_seconds: timer.explicit_timeout_seconds,
                        duration_seconds: timer.duration_seconds,
                    },
                )
                .collect(),
            thread_id: self.thread_id.to_string(),
            pending,
            active: core.active,
            last_turn_id: core.last_turn_id,
            idle_continuation: core.idle_continuation,
            unattended_deadline_ms: core.unattended_deadline.as_millis() as u64,
        };
        if (pending != self.schedule.has_background_work || state.job_timers != self.job_timers)
            && state.background_jobs_enabled
        {
            let connections = self
                .thread_state_manager
                .subscribed_connection_ids(self.thread_id)
                .await;
            ThreadScopedOutgoingMessageSender::new(
                Arc::clone(&self.outgoing),
                connections,
                self.thread_id,
            )
            .send_server_notification(ServerNotification::CodexdcBackgroundWorkChanged(
                state.clone(),
            ))
            .await;
        }
        self.job_timers = state.job_timers.clone();
        self.schedule.set_background_work(pending);

        Some(state)
    }

    pub(super) async fn wait_for_unloading_trigger(&mut self) -> bool {
        loop {
            // Register before reading the predicate so a drain/revoke cannot
            // disappear between that read and the existing unload wait.
            let background_changed = self
                .conversation
                .upgrade()
                .map(|conversation| conversation.background_work_changed());
            tokio::pin!(background_changed);
            if let Some(changed) = background_changed.as_mut().as_pin_mut() {
                changed.enable();
            }
            self.refresh_background_work().await;
            let unloading_target = self.schedule.unloading_target().map(|(target, _)| target);
            if let Some(target) = unloading_target
                && target <= Instant::now()
            {
                tokio::task::yield_now().await;
                return true;
            }
            let unloading_sleep = async {
                if let Some(target) = unloading_target {
                    tokio::time::sleep_until(target).await;
                } else {
                    futures::future::pending::<()>().await;
                }
            };
            tokio::select! {
                _ = unloading_sleep => return true,
                _ = async {
                    match background_changed.as_mut().as_pin_mut() {
                        Some(changed) => changed.await,
                        None => futures::future::pending().await,
                    }
                } => {},
                changed = self.schedule.subscribers.changed() => {
                    if changed.is_err() {
                        return false;
                    }
                },
                changed = self.schedule.thread_status_rx.changed() => {
                    if changed.is_err() {
                        return false;
                    }
                },
            }
        }
    }
}
