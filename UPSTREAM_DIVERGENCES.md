# Fork maintenance notes

These fork-only changes should be removed once upstream provides the same or equivalent behavior.
Review every entry when merging or rebasing from upstream; prefer the upstream implementation over
maintaining parallel logic or compatibility fallbacks.

## Spawn model list truncation disclosure

- Local behavior: keep the five-entry `spawn_agent` model summary cap and append a
  notice when additional picker-visible, backend-compatible models are omitted.
  The notice tells the agent that other catalog models may be valid and to try an
  explicit override before declaring one unavailable.
- Adapted from Kevinjohn/codex commit `31ed6acb7ce68eecfe039c6230bb8d2993094587`
  linked in upstream issue openai/codex#34166. Request-level tests cover V1/V2,
  exactly five eligible models, truncation, and hidden/disabled entries.
- Remove when: upstream provides equivalent disclosure for the capped tool description.

## Fork release installation and updates

- The standalone installers retain stock paths, locks, versioned packages and
  junction/symlink switching, but use DOCaCola/codex release metadata and assets.
  The release workflow publishes both installers with the complete archives and
  SHA256SUMS; alpha releases are marked as prereleases.
- CLI update execution, notices, doctor and daemon update downloads use the fork.
  Shared release identity in install-context orders numeric `-doca.N` revisions,
  isolates the fork's version cache, and recognizes fork stable daemon packages
  while preserving explicit pins. Registry/package-manager updates are removed
  because they would replace this fork with official OpenAI packages.
- Daemon update checks compare running executable identity because the public
  server version omits the fork suffix; identical binaries do not repeatedly
  restart and fork revisions still select their matching runtime packages.
- Installer verification retains native Windows locked-executable and checksum
  coverage plus macOS package, selection, pin and running-release coverage.
  Each platform runs installer tests before compilation on the same runner.
  Manual runs can test only installers.
  Process-retention fixtures compile a native helper and wait for readiness,
  avoiding copied macOS platform executables and process-start races.
- Remove when: upstream supports a complete configurable release source, version
  policy and package format for forks.

## Local Windows release workflow

- Local behavior: `scripts/local-release` builds the fork's Windows executables and
  hpatch companion, then invokes the upstream package builder to assemble `../output`.
  The CLI PATH entry is `../output/bin`; complete packages support daemon startup.
  Successful packaging removes all `output.previous-*` backups, retaining only the
  latest package; a failed replacement restores the previous output.
  Both recompile scripts then deploy and pin that package through
  `app-server daemon update --from-cli --yes`, restarting a running daemon and
  verifying the selected and running versions. Packaging alone leaves daemon
  deployment to the caller.
- Remove when: an upstream local build workflow covers the fork companion and local
  output installation.

## Persistent local shell selection

- `features.persistent_shell_selection` defaults to `true`. Unified execution
  uses the selected local shell for future direct and Code Mode calls. Wait
  for an explicit switch before issuing calls that depend on the new shell.
  Remote commands and the one-shot executor keep their existing behavior.
- The environment service owns the active shell and updates future local shell
  snapshots under the same lock. Running commands retain their captured shell.
  A switch takes effect when the executor accepts the command. Validation errors
  and denied commands leave the selection unchanged. Approval checks keep the
  original configured shell as their local trust reference.
- Tool orchestration follows upstream `tool_mode` metadata and tool policies.
  The fork no longer needs a separate batch scheduler or tool router.
- While the feature is enabled, `exec_command` always uses upstream's
  PowerShell wording for `login`. Upstream selects that text from the reported
  shell, which would change the tool definition and invalidate the prompt cache
  whenever the active shell changes.
- Remove this divergence when upstream supports persistent local selection.
- Relevant files include `codex-rs/core/src/environment_selection.rs`,
  `codex-rs/core/src/tools/handlers/shell_spec.rs`,
  `codex-rs/core/src/tools/handlers/unified_exec/exec_command.rs` and
  `codex-rs/core/src/tools/spec_plan.rs`.

## MSYS2 bootstrap in command summaries

- Local behavior: `parse_command` describes the script behind the MSYS2
  bootstrap that Windows sessions add to commands. A leading literal `export`
  that sets `MSYSTEM` or `CHERE_INVOKING` is removed before classification.
  A PowerShell script made of literal `$env:NAME=value` statements followed by
  `& '<bash>' -lc '<script>'` or a here-string piped to `& '<bash>' -s` is
  summarized as the inner Bash script. Read, list and search names therefore
  apply, and unknown summaries show the script without the bootstrap or the
  shell path. `parse_shell_script` removes the same export for its callers.
- The executed command and its `command` display field are unchanged.
- Remove when: upstream summarizes MSYS2-wrapped commands by their inner script.
- Relevant files are `codex-rs/shell-command/src/msys_bootstrap.rs` and
  `codex-rs/shell-command/src/parse_command.rs`.

## Longer thread samples

- `thread/sample` runs for up to 120 seconds instead of upstream's 30. Long
  GPT-6.3 Astra threads can need more than 30 seconds for their first token after
  a pause (openai/codex#71376). Desktop cancels its automatic predictions itself.
- A longer sample would outlast the 30-second connection drain and the daemon's
  default 60-second restart grace period. Disconnecting, shutting down and
  switching workspaces therefore cancel running samples and wait for cleanup.
- Remove when: upstream gives slow samples enough time and stops them in these
  cases.

## Claude-compatible MCP channels

- Local behavior: per-server `channel = true` opts stdio servers into the
  `claude/channel` capability and `notifications/claude/channel` contract.
  All client transports intercept this method before rmcp fans notifications out
  into independent tasks. A byte-bounded FIFO buffers through initialization;
  one consumer per negotiated connection forwards events in wire order.
  Each server key has 32 pending slots. Overflow evicts its oldest idle-only
  event outside an in-flight batch. With all slots protected, idle-only arrivals
  are discarded and opted-in arrivals wait. Intake and session losses are
  reported once in the next delivery for that server, with bounded kinds and
  a numeric sequence range when available. Host notice attributes are reserved.
  Idle turns reserve and acknowledge queue IDs; the rendered limits are 8,000
  bytes per event and 32,000 bytes per idle batch.
  With `channel = true`, set `channel_active_turn_events = ["job.ready"]`
  under a server to deliver those exact, case-sensitive `meta.event_kind`
  values as external context to a running regular turn. Missing or empty
  lists select no events. Other events retain idle delivery. A standalone managed
  foreground command yields its live terminal on notifying input; the
  process deadline remains in force.
  Reply tools use normal MCP discovery; one-way channels also receive server
  instructions without requiring a tool catalog.
- This replaces `surface_notifications`, generic notification context, and
  VSMCP-specific parsing completely. No configuration alias or legacy ingress.
  VSMCP's server migration is deferred; its logging messages no longer enter model context.
- Configured channel registration remains stdio-only; permission relay is outside scope.
- Remove this fork-only ingress, queue policy and scheduling in favor of an
  official upstream MCP notification surface when upstream ships one.

## Optional finite command completion delivery

- Added: 2026-09-20; baseline `4ba07ce918856766bd8b36dd46a12bf580ba11be`.
- Local behavior: `features.background_command_delivery` defaults to `false`.
  When enabled, finite unified-exec commands automatically deliver bounded
  completion context; the existing logical turn waits in runtime code, without
  sampling the model merely to check status. Foreground and explicit completion
  waits remain synchronous; interactive commands remain manually supervised.
- Managed jobs can deliver asynchronously after a Code Mode cell ends.
  Empty timed reads back off; accepted completions are retained in a bounded,
  session-local cache accessible via `write_stdin`, including remote executors.
- Lifecycle: reuse the active turn and existing cleanup/interrupt behavior.
  No desktop changes or new app-server wire events; no restart-durable jobs.
  A live turn waiting for a command is intentionally still shown as active.
- Without `background_jobs`, only the launching turn parks on or automatically receives a
  command. Turn completion and interruption release the turn's unfinished
  commands, so a later turn never waits on them. Parking without any
  completion for `background_command_turn_wait_ms` (default 10 minutes)
  releases them and gives the model one bounded `<commands_still_running>`
  notice. Released commands keep running and stay readable, including
  through completion waits. Added 2026-10-16 after a subagent's final report
  was withheld indefinitely by hung SSH commands from earlier work.
- With `background_jobs`, the captured session registry and completion queue
  retain their cross-turn delivery and interruption policy described below.
  The delivery-only turn wait limit does not release opted-in jobs.
- The v0.159.0 merge uses upstream's shared output buffers and sandbox
  attribution while retaining the fork's completion ownership and result cache.
- Remove when: upstream provides equivalent completion consumption and runtime waiting.
- Review runtime waiting, Code Mode and hook integration, and tests for the
  number of model requests before removing the delivery path.
- Local code: `codex-rs/core/src/unified_exec/managed*.rs`,
  `codex-rs/core/src/context/command_completion.rs`,
  `codex-rs/core/src/context/commands_still_running.rs`, turn teardown in
  `codex-rs/core/src/tasks/mod.rs`, the `background_command_turn_wait_ms` config,
  unified-exec handlers, feature registry, and `core/src/session/turn.rs`.

## Migration line endings matching the Windows release

- Added: 2026-09-11.
- Local behavior: `.gitattributes` pins state-crate SQL files to CRLF, matching all 67
  migration checksums embedded in the official Windows x64 `rust-v0.154.0` release.
- Reason: SQLx hashes the migration text at build time. A mixed checkout produced LF
  checksums for state migrations 19, 20, and 32 and logs migration 1, preventing the
  fork from opening databases initialized by the stock Windows executable.
- Scope: this matches the Windows release; it does not establish compatibility with
  upstream Linux/macOS builds or databases created by earlier mixed-ending fork builds.
- Remove when: upstream provides an explicit migration line-ending policy that preserves
  compatibility with existing Windows databases.
- Local code: `.gitattributes`.

## Optional Luna reserve fallback

- Added: 2026-09-11.
- Local behavior: `features.luna_reserve_fallback` defaults to `false`. Reserve usage banners
  do not switch models or hold submissions, and existing Reserve tasks retain the normal model
  picker. Set the flag to `true` to restore Reserve fallback and recovery behavior.
- Reason: local ChatGPT account usage can differ from the independent upstream credentials used
  for inference through a gateway. Actual inference errors and other usage banners still apply.
- Remove when: upstream scopes reserve fallback to the credentials used for inference or provides
  an equivalent opt-out.
- Local code: `codex-rs/features/src/lib.rs`, `codex-rs/tui/src/chatwidget/backend_banners.rs`.

## Image generation with independent provider credentials

- Added: 2026-09-11.
- Local behavior: the image tool's Free-plan exclusion applies only when requests use the
  local ChatGPT authentication path. Providers with an environment API key, explicit bearer
  token, or actor-authorized route defer entitlement to the server on actual image requests.
- Reason: a local Free account does not describe the upstream account used by a gateway such
  as codex-lb. No eligibility probes or test generations are sent; server failures remain
  recoverable tool errors. Other feature, model, and provider eligibility gates still apply.
- Remove when: upstream makes image-generation plan gating follow request authentication.
- Local code: `codex-rs/core/src/tools/spec_plan.rs`.

## Owner-provided environment configuration on repeated TUI turns

- Added: 2026-08-21.
- Local behavior: app-server omits redundant environment overrides when `turn/start` repeats the
  current attachment, for both explicit selections and default-environment requests. Task runtime
  workspace roots remain independently updated using upstream's thread-settings representation.
- Reason: the TUI sends `cwd` and runtime workspace roots on every turn. Upstream stable
  `rust-v0.149.0` can reconstruct `local` as `FromThread` and reject the turn after owner-provided
  environment configuration becomes pending, ready, or failed.
- Upstream context: PR #39278 introduced the ownership guard; PR #39597 separated thread settings
  from environment configuration.
- Remove when: upstream prevents redundant TUI environment overrides while preserving
  owner-provided configuration.
- Local code: `codex-rs/app-server/src/request_processors/turn_processor.rs`.
- Regression coverage: exercise the default-environment override builder against live core threads
  with pending, ready, and failed owner configuration; verify task roots still update and changed
  attachments remain subject to ownership validation. The v0.155.0 merge had dropped the
  default-environment check while retaining only the explicit-selection check.

## Maintained fork features

These are intentional features to review on every upstream update, rather than
session notes or temporary implementation plans:

- Windows Git Bash shell selection and execution integration.
- Automatic completion delivery and session-owned background jobs.
- Experimental hpatch translation through the native apply-patch permission path;
  its independently maintained source, toolchain and license contract is in
  `third_party/hpatch/README.md` and `source.json`.
- Windows x64 fork packaging, unsigned draft releases and the `fast-release` profile.
  Only `fork-release.yml` is enabled; do not restore upstream private-runner,
  signing, or registry workflows without adapting and validating them first.

Publication history is based on `rust-v0.156.1` plus the reviewed net fork changes.
Old SDK executables, personal Cargo cache overrides, and temporary integration
notes are excluded. The original local development branches retain that history.

## Stable v0.159.2 integration

- The v0.159.2 merge adopts upstream's shared background process constructor,
  Windows job containment console policy, hook launch fixes, and sandbox refresh
  suppression, alongside the updated Bedrock model catalogs.
- Fork completion delivery and notification behavior continue
  using the upstream interfaces. The Windows daemon startup default remains
  disabled pending runtime verification of all affected launch paths.

## Stable v0.160.0 integration

- Persistent shell selection uses upstream's `start_environment` helper and shared
  pending configuration results, retaining the selected shell in the thread mutex.
  Child threads inherit upstream's pending owner configuration behavior.
- Explicit provider model catalogs use upstream's authoritative catalog policy;
  fork gateway authentication and catalog refresh behavior remain integrated.
- Windows daemon startup remains disabled by default pending the runtime checks
  documented in the local maintenance note.

## Stable v0.160.1 integration

- Remote MCP launches adopt upstream preservation of Windows system and temporary
  directory variables alongside explicit remote environment variables. The fork
  notification path and temporary Windows daemon default remain unchanged.

## Stable v0.162.0 integration

- Unified execution uses upstream stable environment declarations, current shell
  invocation handling, and environment requests that bind thread capability roots.
- hpatch preserves its translation working directory through upstream patch
  verification; line ending handling follows the current upstream patch engine.
- The fork owner-configuration guard compares caller requests against attached
  selections while retaining independent task-root updates.
- The latest-only local-release output change remains in place.
- On 2026-10-10, the upstream daemon startup default was restored on Windows after
  installed v0.162.0-doca runtime probes confirmed direct commands, PowerShell,
  Bash, MCP startup, and a session hook had no console when launched from a
  detached app-server. The three upstream console regressions also passed,
  including the production sandbox-refresh launcher with a disposable helper.
  Sandbox provisioning itself was not exercised. The temporary daemon startup
  fixture override and local reversion note were removed.

## Stable v0.162.1 integration

- Daemon feature compatibility checks follow upstream: only explicit CLI feature
  overrides request a shared-service restart; daemon defaults and file settings
  remain authoritative until restart, subject to managed requirements.
- Multiline async questions preserve line breaks and links using upstream rendering
  and snapshot coverage. The restored daemon startup default remains enabled on
  every platform.
- The fork release smoke check expects daemon_auto_start to be true on every
  platform, matching the restored upstream default.

## CodexDC app-server capability discovery

- Added: 2026-10-07.
- Local behavior: the experimental `codexdc/*` app-server namespace contains
  `codexdc/capabilities`, returning the `codexdc` fork identifier, the app-server's
  crate version, and a feature-to-integer-protocol-version map (initially empty).
  Clients must opt into `experimentalApi` during initialization.
- Reason: CodexDC must identify the backend attached to its own connection before
  enabling fork-specific desktop behavior, independently of backend configuration.
- Remove when: upstream provides equivalent attached-backend capability discovery
  and the desktop integration no longer needs the fork namespace.
- Local code: `codex-rs/app-server-protocol/src/protocol/v2/codexdc.rs`,
  `codex-rs/app-server/src/request_processors/codexdc_processor.rs`.

## Managed command result retention

- At the 64-result retention threshold, reservation and consumption/delivery
  sweep every eligible retired record. Live and unconsumed jobs remain protected;
  the existing admission capacity and error remain unchanged.
- Remove this divergence when upstream offers equivalent result retention.
- See the unified execution handlers and
  `core/src/unified_exec/{managed,managed_delivery,oneshot,process_manager}.rs`.

## Optional background job metadata

- Added: 2026-10-07.
- `[features] background_jobs = true` enables the under-development feature
  (default false) and implies `background_command_delivery`, through feature
  dependency normalization. Setting only `background_jobs` is sufficient.
- Delivery owns completion waits, cache eviction, and hook attribution.
- `background_jobs` gates richer bounded completion fragments and future job
  listing/continuation/client features. With it off, completion fragment bytes
  retain the existing delivery contract. Internal job metadata may still exist.
- Jobs use UUIDs independent of reusable process handles, and capture origin,
  command/item identity, mode, timestamps, explicit and effective deadlines, and
  terminal outcome together. The original step context stays with the job.
- Experimental `codexdc/capabilities.features.backgroundJobs` resolves the
  effective base configuration on each request; `protocol` remains empty until
  a fork job-listing API exists.
- Remove when: upstream provides equivalent configurable job metadata and
  completion context. Local code: `codex-rs/features`, managed unified exec,
  `core/src/context/command_completion.rs`, and the `codexdc` request processor.

- Experimental `codexdc/backgroundJobs/list` reads a loaded thread's existing
  managed-job records, ordered by start time, with UUID/item/terminal IDs, mode,
  state, start/completion times, explicit timeout, effective deadline, exit code,
  and delivery state. A disabled thread returns `{ enabled: false, data: [] }`.
  Unknown or unloaded threads use the upstream background-terminal lookup error.
- Delivery is independent of execution state: auto/background results are
  pending until consumed (including while running); acknowledged or initially
  consumed results are delivered; unconsumed revoked/manual jobs have none.
  Listing does not consume, finalize, or evict records. The 64-record cache
  pressure rule and protected unconsumed results remain unchanged.
- Capabilities advertise the static protocol revision `backgroundJobs: 1`;
  `features.backgroundJobs` remains the current effective base-config value.


## Optional session job completion queue

- Added: 2026-10-07.
- With `background_jobs`, the session's execution service owns UUID-keyed job
  records and a FIFO completion queue. Process IDs index explicit reads only;
  a retired UUID cannot enqueue a replacement process handle's completion.
- Exit enqueues once. The first sample of every turn and the existing
  post-sampling boundary drain at most four bounded fragments, carrying the
  remaining results. Listing and explicit reads share the registry's delivery
  state; no parallel delivery cache is introduced.
- Turn parking remains the only lifecycle mode. No idle wake, unload, shutdown,
  interrupt policy, or new configuration defaults are introduced by this stage.
  With `background_jobs` off, the prior process-keyed delivery path is retained.
- Remove when: upstream provides equivalent session job identity and queued
  completion delivery. Local code: `core/src/unified_exec/managed_registry.rs`,
  managed delivery, and the first-sample boundary in `core/src/session/turn.rs`.


## Optional background job interrupt and stop policy

- Added: 2026-10-08.
- With `background_jobs`, interrupt ends the turn without killing its auto/
  background jobs. Pending completions stay in the session queue for the next
  user turn's first sample. No idle wake is introduced in this stage.
- Queue acceptance caches output/error in the shared job record and commits
  history before acknowledgement. Cancellation before commit preserves the
  queue; an admitted history commit finishes without scheduling inference.
- Terminal termination and shutdown revoke delivery as before. Ctrl-C through
  `write_stdin` for an opted-in finite job now revokes delivery and terminates
  that exact process. The stopped command's direct tool result can be returned
  without acknowledging its revoked automatic completion or running its hooks.
- With `background_jobs` off, the accepted interrupt, delivery, Ctrl-C and
  foreground one-shot policies remain unchanged. Foreground move-to-background,
  idle continuation, host deadlines, Plan wake policy and exec continuation
  remain later-stage work under the resolved audit decisions.
- Remove when: upstream supplies equivalent interrupt/stop completion ownership.
  Local code: managed queue delivery and unified-exec process manager.


## Optional background work guard for automatic thread unload

- Added: 2026-10-08.
- With `background_jobs`, live managed registry jobs and pending, non-revoked
  auto/background completions count as activity for automatic no-subscriber
  unload. Registry work is an internal core predicate, not a new wire status.
  It scans UUID-owned records, including pending results whose terminal ID has
  been reused; the process-ID index still serves the existing ordered paths.
- The existing subscriber/status countdown also waits on the managed `changed`
  notification, registered before checking work. Delivery/revocation resumes
  the normal idle delay; there is no extra polling timer or notification.
- Explicit client removal (archive/delete) and session/server shutdown keep their
  existing termination/revocation paths. The flag-off managed map is excluded
  from the guard, preserving the accepted unload behavior.
- No idle wake, Plan policy, host deadline or exec continuation is introduced.
  Exec-runner continuation moves to stage 6 with idle continuation; parked turns
  already keep `codex exec` waiting in the current lifecycle mode.
- Remove when: upstream supplies equivalent registry-aware unload protection.
  Local code: core background work accessors and app-server thread_unloading.rs.

## Opt-in background job idle continuation

- Added: 2026-10-08. `background_jobs_idle_continuation` defaults off and implies
  `background_jobs`, which implies delivery. Its capability is captured once
  when the session is created; runtime configuration refresh cannot switch it.
- On: final answers may end a turn while jobs run. Existing registry changes and
  task-finish scheduling feed the existing idle-only continuation admission,
  with an expected previous turn and internal `background_job_completion` input.
  Mailbox work retains priority; user input starts/steers through normal admission.
- Interrupted live/pending UUIDs and jobs from the interrupted turn cannot wake or
  join an internal turn. The next user-started turn clears suppression when its
  regular execution begins. Already admitted delivery commits keep Step 9 rules.
- Plan-mode results wait for user input. A mode change during admission uses the
  existing Automatic Plan rejection, with no retry timer/loop. Flag-off tool
  descriptions and turn parking retain the accepted behavior.
- Exec-runner continuations remain Step 11b; desktop rendering remains a later
  live check. No deadline or foreground conversion is added here.
- Remove when: upstream provides equivalent opt-in completion admission and
  session instruction capabilities. Local code: session/background_continuation.rs.

## Session background command defaults

- Added: 2026-10-08. `[background_jobs]` resolves positive millisecond values for
  unattended deadlines (1800000), managed foreground timeouts (300000), and auto
  initial waits (10000). Settings apply only with `features.background_jobs`.
- `Exec` is unattended. CLI, VSCode, Custom and Unknown are interactive. `Mcp`
  is also interactive: upstream uses that source for AppServer, so it is not an
  unattended-host indicator. Delegates/internal sessions inherit root/owner class.
- Class, feature capability and defaults are captured per session. Interactive
  auto/background has no deadline; explicit model timeout overrides all defaults.
  Enabled deadlines use the existing termination path from the adopted process
  start timestamp, including foreground commands.
- Only the configured default auto wait (yield omitted, flag on) bypasses the
  legacy Windows floor and yield clamp. Explicit model yields keep the legacy
  clamp on either flag setting. Off retains its defaults and foreground literal.
  Deadline source/origin
  metadata preserves explicit-only timeout labels. No maximum/default reset on
  backgrounding or new exec-runner policy is introduced.
- Remove when: upstream provides equivalent typed defaults and inherited host
  policy. Local code: config/src/background_jobs.rs, core/unified_exec/background_policy.rs.

## Exec background continuation lifetime and codexdc signal

- Added: 2026-10-08. With captured background_jobs_idle_continuation enabled,
  exec follows primary-thread continuation turns instead of exiting on its first
  completion. Flag off retains its original completion/shutdown behavior.
- Experimental codexdc/backgroundWork/read and codexdc/backgroundWork/changed
  expose captured session policy and the Step 10 predicate with active-task and
  last-started-turn fences.
  Reads run through the existing unload listener and synchronize its baseline.
  The listener registers Notify before its ordinary wait snapshot. There is no
  second watcher or polling.
- Exec explicitly opts into experimental transport and makes starts/work changes
  lossless on the opted-in in-process path. Other clients retain experimental
  filtering. BackgroundWork protocol revision 1 is advertised separately.
- Each idle wait uses the resolved unattended deadline. Expiry and Ctrl-C fail
  the run and invoke normal shutdown, which terminates outstanding jobs.
- Human output marks automatic continuation; JSONL keeps existing turn/item
  events. Last-message output and final token summary occur once after the last
  turn. Automatic turns inherit the original user turn's output schema.
- Remove when: upstream supports equivalent exec lifetime and event-driven host
  work signals. Local code: exec/background_wait.rs, thread_unloading.rs, codexdc_processor.rs.

## TUI managed background job timer labels

- Added: 2026-10-08. Captured background_jobs sessions show Claude-style elapsed
  labels on existing exec previews/details, /ps, and background footer/status.
  Explicit model limits appear only on running jobs; host defaults are hidden.
  Completed durations freeze from managed process metadata; no countdown is shown.
- The existing experimental codexdc work signal carries compact timer records
  and the captured capability. Its existing registry/unload watcher emits on
  metadata changes as well as pending transitions. No API polling or watcher is
  added. TUI views accept metadata after starts; timing is finalized before ends.
- TUI frame requests and transcript cache hooks redraw live clocks. Off retains
  prior rendering and snapshots. Local code: tui/background_job_timer.rs,
  tui/chatwidget/background_job_labels.rs, core/unified_exec/managed_listing.rs.
- Remove when: upstream provides equivalent captured managed-job timing labels.

## Background integration with v0.162.1 interfaces

- The continuation request uses upstream's WithTurnExtensionData wrapper.
  Snapshot reads remain under the admission lock inside the session owner,
  without exposing private session state or changing captured capability rules.
- Command-event fixtures use upstream's aggregate output and turn attribution;
  continuation fixtures include root turn lineage. Generated schemas are the
  authority for config and experimental codexdc payloads after integration.
- Compile/artifact validation is separate from behavioral validation. Regression
  coverage verifies older-origin running-job suppression and exec parked-turn
  gates. Suppression snapshots all
  eligible registry identities; wake readiness still reads only queued results.
- Stable schema export gates notifications that share an excluded experimental
  method payload, including the intersection-wrapped notification envelope.
  Existing upstream notification contracts remain intact. Experimental generation
  includes the background-work read/changed variants and all payload definitions.
## Stable v0.163.0 integration

- Read-only tool parallelism follows upstream's per-tool scheduling flags.
- Persistent local shell selection now uses upstream's standard shell executor.
  The retired patched-zsh backend and packaged zsh resources are removed.
- Managed command completion adopts upstream's remote output-drain policy and
  output retention, preserving final polling after the child exits.
- Inbound MCP notifications use the current RMCP client configuration and MCP
  refresh interfaces. Sandbox metadata follows upstream's dedicated module.
- Local recompilation still deploys the complete package to the managed daemon.
  Fork releases use version `0.163.0-doca`.

## Background integration with v0.163.0-doca.1

- Delivery-only commands adopt current main's turn ownership, turn-end release
  and bounded no-progress park. Released results remain explicitly readable.
  Session-owned background jobs retain UUID queue ownership, captured deadlines,
  interrupted-result retention and optional idle continuation.
- Managed release reads the existing origin and timing metadata, rather than
  maintaining duplicate owner/command/start records. Retention may evict exited
  released delivery-only records; live and unconsumed registry jobs stay protected.
- Automatic completion admission respects main's terminal-recording fence.
  Reservations cannot match a finishing turn. The existing pending-work helper
  supplies fresh continued turn IDs after active-turn cleanup.
- Claude channels replace the retired custom notification ingress. Their
  automatic `ResponseItem` turns do not mark new user authorization or clear
  background interruption suppression. Channel and background workers both
  retain the existing idle/Plan/mailbox admission checks.
- Remote output remains pollable through output closure; explicit termination
  overrides retention. Fast opted-in commands still receive timing/UUID records.
- Protocol fixtures are regenerated from Rust types using the repository generators.
  Stable exports follow the stable API; experimental exports include the background
  capability/job/work definitions alongside the current main protocol surface.
## Stable v0.164.0 integration

- Persistent shell selection follows upstream's separate active and configured
  environment bindings. Selecting a local shell refreshes both views while
  preserving snapshots already captured by running commands and owner configuration.
- Claude channels retain one-way server startup without a tools capability alongside
  upstream EMA authentication and tool catalog metadata.
- Runtime completion notices and channel context use upstream typed content items;
  existing bounds, attribution, and model-visible text remain unchanged.
- hpatch resolves its companion on the executor using upstream's current process
  sandbox preparation and credential-broker handling.
- The fork release workflow follows upstream Rust 1.99.1; package builds use the
  pinned V8 152.2.0 artifacts. Daemon auto-start retains the upstream enabled default.

## Stable v0.165.0 integration

- Stdin polling and finite completion reads use upstream's terminal objects and
  live environment resolver. Retained finite results preserve the original process,
  call, and environment identity after leaving the live process store.
- Command completion retains the upstream protection against process ID reuse;
  later reads cannot redirect an existing terminal operation to a replacement.
- Claude channels coexist with upstream MCP network-policy capability metadata
  and shared tool environment selection. Persistent shell selection, hpatch,
  request-auth image eligibility, and turn-scoped completion delivery remain.
- Upstream private publishing and signing workflows remain disabled. Release
  packages use version `0.165.0-doca`; daemon auto-start stays enabled.

## Stable v0.166.0 integration

- Finite completion uses upstream prepared execution requests,
  shared head/tail output capture, and direct-tool timing. Codex resolves the shell
  before preparation and preserves captured environment snapshots.
- hpatch keeps translator working directories and original permission-hook inputs
  through upstream prepared patch requests and the shared approval path.
- Claude channels coexist with upstream MCP startup/reconnect changes. Their
  listeners start even with cached tools, and connections remain session-owned.
- The existing 200000-byte Guardian review bound moves with upstream's extracted
  reviewer crate; the former core implementation is removed.
- Complete packages include upstream's separate codex-exec-server executable and
  the fork hpatch companion. The fork workflow follows upstream Rust 1.95.0 and
  pinned V8 source/artifacts. Windows CI enables long dependency paths. Daemon
  auto-start remains enabled on every platform. The existing Starlark LF checkout
  policy covers BUILD/MODULE/WORKSPACE files too, preserving escaped continuations.

- Release revision `0.166.0-doca.1` applies upstream's
  `CARGO_NET_GIT_FETCH_WITH_CLI=true` CI transport setting to the fork workflow.
  It avoids Cargo's bundled macOS SecureTransport failure while fetching the
  newly pinned V8 source submodules; Rust source and dependency pins are unchanged.

## Background integration with v0.166.0-doca.3

- Background execution uses upstream prepared requests and terminal identities.
  Session-owned jobs retain process-start deadlines, fast-exit metadata, exact
  terminal reads and origin-attributed completion hooks. Delivery-only jobs follow
  main's release contract and remain explicitly readable after interruption.
- Listener startup uses upstream atomic subscriber installation and cold-resume
  admission while retaining registry-aware unload protection and job timers.
  In-process continuation notifications use upstream serialized pending delivery.
- Background wake reservations retain the finishing-token and turn-state identity
  fences. Pending work uses fresh turn IDs and current mailbox wake policy; Claude
  channel startup, dispatch and shutdown retain upstream behavior.


## Stable v0.167.0 integration

- Persistent shell selection, finite delivery and opted-in
  background jobs use upstream's native-call evidence and extracted PreToolUse
  dispatch. Translated hpatch calls retain the original invocation and permission hooks.
- Direct Guardian review of recorded commands uses the captured environment's
  shell without changing the session's persistent shell selection. Upstream
  native evidence, hook rewrites, human-approval requirements and elastic context
  budgeting remain authoritative; the fork's aggregate action review bound stays.
- Claude channels retain session-owned callbacks and one-way server startup with
  upstream MCP connection leases and early Apps discovery. Channel callbacks are
  not pooled, and cached channel catalogs do not defer listener startup.
- Config reads retain upstream snapshot identity. The fork no longer clones a
  config during reads to stamp the background host; startup and child/delegate
  creation already capture and inherit it. This preserves refresh admission and
  live managed Guardian policy.
- Background continuation retains upstream turn admission, recording errors and
  audio rejection, plus the fork's captured job policy, interruption fences,
  unload protection, timers and experimental CodexDC protocol. Protocol exports
  are regenerated from the merged Rust definitions.
- Fork installation, release ordering and executable-identity daemon updates stay
  integrated. Rust remains 1.95.0; external dependencies match upstream stable.
  Daemon auto-start remains enabled on every platform. Only the fork release
  workflow is enabled. Workspace version is `0.167.0-doca`.


## Stable v0.167.1 integration

- Adopt upstream route-specific incremental-tool selection: Responses Lite uses
  `incremental_tools`; regular Bedrock Responses uses the opt-in
  `incremental_tools_legacy`. Other regular Responses routes retain their normal
  tool layout. Hosted web search remains in top-level request configuration.
- World-state and remote compaction follow upstream's shared route selection.
  Session-owned background completion continues
  through the existing tool router and sampling boundaries.
- New regular-Responses scenario snapshots use the existing fork tool-description
  hashes (persistent shell guidance and spawn-model truncation disclosure), matching
  the already-covered incremental-tool scenarios.
- Retain the existing fork features and defaults. Daemon auto-start remains
  enabled; external dependency pins and Rust 1.95.0 are unchanged.
  Workspace version is `0.167.1-doca`.

## Stable v0.169.0 integration

- Adopt upstream environment attachments and detach ownership, sandbox host
  preparation, outcome handoffs, and turn identity checks. Persistent local shell
  changes update active and configured attachments without altering captured turns.
  hpatch resolves and exposes its companion through the new sandbox runtime paths.
- Background completion keeps upstream task removal and final-input admission.
  Stale targeted aborts cannot suppress completion wakes. The optional continuation
  branch uses a boxed future at the scheduler boundary to bound its future layout.
  Existing delivery, registry, interruption, idle continuation, and timer behavior
  remain opt-in.
- Custom API-key catalogs use upstream's discovery capability and live feature
  policy instead of impersonating first-party authentication. Catalog commands
  retain table, JSON, bundled, and direct remote output; active catalog construction
  uses upstream runtime authentication.
- Claude channels retain session-owned callbacks and eager listener startup under
  both upstream deferred-start policies. Upstream connection sharing, runtime auth,
  and outcome reporting remain authoritative.
- Exec final output uses upstream bound output handles, retaining final-message
  selection across automatic background turns. TUI timers coexist with upstream
  terminal restoration, side chats, and grouped execution labels.
- External dependency pins, SQLite migration contents, and Rust 1.95.0 follow
  upstream. Daemon auto-start remains enabled on every platform. Only the fork
  release workflow is enabled. Workspace version is `0.169.0-doca`.

- Release revision `0.169.0-doca.1` keeps the smoke client connected until the
  initialize response arrives, then closes stdin, drains output, and checks the
  server exit status. Upstream treats stdin EOF as a connection close and can
  discard an initialize request still in flight. Rust source and dependency pins
  are unchanged.

## Stable v0.170.0 integration

- MCP channel callbacks and instruction deduplication use upstream's exact server
  registration keys. The callback must also match the current connection's
  registration token. Channel listeners still start eagerly and stay session owned.
- Windows provisioning uses upstream's metadata ACL verification and automatic
  cleanup of Windows allocations. The existing caller grant on the sandbox bin
  directory still permits ACL maintenance without inheriting that grant to helpers.
- Upstream now enables incremental tool declarations by default for both Bedrock
  routes, with their existing opt-out. GCP keeps its separate setting.
- Regenerated the stable and experimental protocol bundles and updated the
  scenario fingerprints that include the fork's model-list truncation notice.
- The fork release workflow and upstream daemon auto-start default stay in place.
  The workspace version is `0.170.0-doca`.

## Stable v0.171.0 integration

- Background completion uses upstream's turn submission results and atomic task
  admission. Interruption fences completion wakes before removing the active
  turn and attributes suppression to the interrupted turn. The local exec
  session passes its continuation policy through upstream's shared turn loop.
- MCP channels keep their session-owned callbacks and startup without tools.
  Apps discovery uses upstream's shared, scope-aware catalog and timeout.
- Persistent shell selection uses upstream's command handler options, and
  hpatch uses upstream's wrapped sandbox command while resolving its executor
  companion for both native and sandboxed runs.
- The fork workflow uses upstream Rust 1.99.1 with `macos-26` for both installer
  tests and Apple Silicon builds. Daemon auto-start remains enabled. The
  workspace version is `0.171.0-doca`.
- Release revision `0.171.0-doca.1` restores the fork's `fast-release` Cargo
  profile, shared by the GitHub package builder and local release scripts.

## Stable v0.172.0 integration

- Background command completion participates in upstream's turn checkpoint.
  Aborted turns release parked commands after upstream's graceful join.
- hpatch passes its companion through the executor's
  sandbox executable configuration.
- The fork's `fast-release` profile and `macos-26` workflow remain in use.
  The workspace version is `0.172.0-doca.1`.

## Stable v0.173.0 integration

- CodexDC's background-work guard shares the app-server thread listener with
  upstream's asynchronous request replay. The fork uses upstream's pending
  work admission for background continuations and retries queued MCP channel
  delivery when turn admission reopens.
- The stdio test fixture retains the channel hook and uses upstream's startup
  barrier and negotiated MCP client capability lookup. Channel registrations
  explicitly select the initialized MCP lifecycle when discovery is enabled.
  Embedded tool grammars use LF checkout bytes so grammar composition works
  on Windows.
- The Windows x64 and Apple Silicon workflow retains the `fast-release`
  profile and `macos-26` runner. The workspace version is `0.173.0-doca`.

## Stable v0.174.0 integration

- Managed commands use upstream's cancellable startup, terminal publication,
  and separate approval pauses for results and execution deadlines. Foreground
  jobs can still yield on fresh input. Worker self-stop can deliver ready results without parking.
- Ordered channel intake composes with the upstream MCP session-expiry
  transport. Per-server channel registrations retain initialized stdio, and
  ordinary servers follow upstream discovery and authentication.
- TUI background timers follow the shared frame and command lifecycle, and
  CodexDC's thread view uses upstream's lightweight settings snapshot.
- The fork retains daemon auto-start, `fast-release`, and `macos-26` for
  Apple Silicon. The workspace version is `0.174.0-doca`.

## Stable v0.176.0 integration

- Managed commands use upstream's owned resumable execution and terminal
  publication paths. Foreground commands retain their fork wait mode.
- `codex exec` keeps fork background continuations while adopting upstream's
  output writer, cloud turn filtering, and cancellation handling.
- `hpatch` uses upstream's tool planning and patch verification.
  MCP channel registration keeps ordered stdio delivery alongside upstream's
  connection authentication and negotiation.
- Upstream freezes the legacy `-c` override vocabulary. Set fork-specific
  background job options in `config.toml`.
- The workspace version is `0.176.0-doca`.

## Stable v0.177.1 integration

- Tool plans retain fork background job settings and apply upstream's
  per-step tool policy restrictions.
- The workspace version is `0.177.1-doca`.

## Stable v0.177.3 integration

- Adopted upstream's GPT-6.3 Astra catalog entries and provider routing.
- The workspace version is `0.177.3-doca`.

## Stable v0.177.4 integration

- Composer prediction requests select their access program independently of the
  source turn.
- The workspace version is `0.177.4-doca`.

## Stable v0.178.0 integration

- Use upstream turn reservations for background wakeups and its one-shot
  execution deadline for commands with a finite execution budget.
- Preserve background work during observer-aware thread eviction. Both direct
  tools and Code Mode advertise managed command options when enabled.
- Each platform runs its installer tests, package build and smoke checks on one
  runner. A draft still requires successful Windows and macOS packages.
- Native builds use upstream's V8 version and checksum manifest to download
  and verify the sandboxed archive and generated Rust bindings together.
  This keeps the release runners independent of a local Bazel build of V8.
- Request snapshots normalize the exact persistent shell help text alongside
  platform-specific shell guidance. The Code Mode integration test exercises
  the fork default and uses a later command's output to write a patch.
- The workspace version is `0.178.0-doca.1`.

## Stable v0.179.0 integration

- Use upstream's CLI and startup checks for managed daemon updates. Keep the
  fork installer URLs and compare executable identities so revisions with the
  same public server version still update correctly.
- Use upstream's command approval handoff, launch timing and process-based
  completion events for managed commands. Keep the fork's timeouts and
  background job tracking.
- The workspace version is `0.179.0-doca`.

## Stable v0.180.0 integration

- Managed jobs keep upstream's process ID reservation while a result can still
  be read. Launch cancellation, terminal cleanup and exit publication use
  upstream's ownership checks.
- Background wakeups respect upstream's turn admission and shutdown checks.
  Delegated environments retain the fork's current local shell selection.
- The workspace version is `0.180.0-doca.2`.
