# Codex — DOCaCola fork

A personal fork of [OpenAI Codex](https://github.com/openai/codex) for Windows x64
and macOS Apple Silicon. It adds persistent shell selection, background jobs
and desktop integration. This independent build preserves upstream copyright,
Apache-2.0 licensing and history.

## What this fork changes

### Commands and edits

Codex follows the model's `tool_mode` metadata. Models that advertise Code Mode
get JavaScript orchestration automatically. `code_mode` also exposes direct tools,
while `code_mode_only` routes eligible calls through JavaScript. Models without a
selector keep direct tools by default. No global Code Mode override is needed.

- **Batch commands in Code Mode.** Use `Promise.all` for independent commands.
  For dependent work, await each call and check its `exit_code`. A `session_id`
  means the process is still running. With background delivery enabled, use
  `tools.write_stdin({session_id, chars: "", wait_mode: "completion"})` when
  the next operation needs the final result. `ALL_TOOLS` lists available tools.
- **Keep the selected shell.** With unified execution, passing `shell` to a local
  `exec_command` selects the executable for later commands in the same session.
  This works in Code Mode and direct calls. Finish the switch before starting
  parallel calls that inherit it. Each command still starts a separate process.
  Remote shell selections only affect their own call. Set
  `persistent_shell_selection = false` under `[features]` for one-off overrides.
- **Make compact edits.** Enable `hpatch` to replace `apply_patch` with
  [hpatch](third_party/hpatch/README.md). It translates text and line selections
  into native patches so Codex still handles permissions and sandboxing.

When upgrading, remove `command_stack` from `[features]` and any instructions
that require stack steps. The separate batching tool has been retired.

### Background work

Choose the level of automation you need. Each level includes the one above it.
These settings are off by default. Jobs belong to the running session and do
not survive a server restart.

| Key under `[features]` | Purpose |
|---|---|
| `background_command_delivery` | Return the result of a finite command to its launching turn without repeated status checks. Interactive terminals remain under manual control. |
| `background_jobs` | Track jobs across turns with stable IDs, deadlines, queued results and elapsed times. Clients can list jobs without consuming their output. |
| `background_jobs_idle_continuation` | Let the agent finish a turn while work runs. A completed job can start a follow-up turn. After an interruption or in Plan mode, results wait for user input. |

For example, to track builds across turns, add this key
to the `[features]` section of `~/.codex/config.toml` and start a new session.

```toml
[features]
background_jobs = true
```

The separate `[background_jobs]` section accepts `auto_yield_ms`,
`foreground_timeout_ms` and `unattended_deadline_ms` for tuning initial waits
and deadlines. See the [configuration schema](codex-rs/core/config.schema.json).

### Integrations and compatibility

- **MCP channels** let a stdio server notify the agent when work is ready.
  Set `channel = true` under `[mcp_servers.<name>]` for a server that implements
  `notifications/claude/channel`. Events normally wait for an idle turn.
  `channel_active_turn_events = ["job.ready"]` also delivers that exact event
  kind during an active turn.
- **CodexDC** can detect the attached fork, list background jobs and follow
  changes in background activity through the experimental `codexdc/*` app-server
  methods. Clients can display timers and tell when a thread still has work.
- **Provider credentials** can differ from the signed-in ChatGPT account.
  Image generation with independent credentials defers plan eligibility to the
  provider. Local Reserve banners leave model selection alone by default.
  Set `luna_reserve_fallback = true` under `[features]` to enable automatic fallback.
- **Agent model selection** warns when the five-model spawn summary is truncated,
  so an agent can still request another supported model by name.
- **Windows compatibility** preserves migration checksums for existing Codex
  databases. Repeated TUI turns also preserve environment configuration supplied
  by the client.
- **Fork updates** keep the CLI and background server on this fork's release
  feed so an update preserves these features.

For the upstream version behind each merge, implementation details and when to
retire a fork change, see [UPSTREAM_DIVERGENCES.md](UPSTREAM_DIVERGENCES.md).

## Install

These commands install this fork's latest stable release.

On Windows x64, run:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -c "irm https://github.com/DOCaCola/codex/releases/latest/download/install.ps1 | iex"
```

On macOS Apple Silicon, run:

```sh
curl -fsSL https://github.com/DOCaCola/codex/releases/latest/download/install.sh | sh
```

To review the installer first, download `install.ps1` or `install.sh` from
[the latest release](https://github.com/DOCaCola/codex/releases/latest).
Then run the downloaded file from PowerShell on Windows:

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File "$HOME\Downloads\install.ps1"
```

Or from Terminal on macOS:

```sh
sh ~/Downloads/install.sh
```

The installer downloads the complete fork package, checks its SHA-256 checksum,
and uses stock Codex's directories under `~/.codex/packages/standalone`.
Windows exposes the command through `%LOCALAPPDATA%\Programs\OpenAI\Codex\bin`;
macOS uses `~/.local/bin/codex`. Open a new terminal and run `codex` to sign in.
This replaces the selected standalone Codex installation and shares its settings
and sessions. Use a separate `CODEX_HOME` and `CODEX_INSTALL_DIR` for an independent
installation.

Run `codex update` for subsequent CLI updates. Each release is extracted beside
the previous one before `current` is switched; running executables stay in their
original directories. Restart CLI sessions to use the new version. The background
server follows the same fork release feed through `codex app-server daemon update`
and its scheduled updater. Explicitly pinned server packages remain pinned until
that manual server update is requested.
When replacing a stock installation with an existing background server, run
`codex app-server daemon update` once after installing the fork to switch that
server and its updater to the fork release feed.

For a portable installation, download a Windows x64 ZIP or macOS Apple Silicon
tar.gz from the releases.
Extract the **whole archive**, then run `bin/codex.exe` (Windows) or `bin/codex` (macOS).
Keep `bin`, `codex-resources`, `codex-path`, and the license files together.
Packages include the code-mode host, Windows sandbox helpers, ripgrep, and hpatch.
Go is not required. Initial builds are unsigned and omit the optional voice runtime.

This fork targets Windows x64 and macOS Apple Silicon. npm, Homebrew, and Python
package publishing remain upstream-only; use this fork's installers or archives.
macOS packages have no Developer ID signing or notarization. Desktop integration
and existing database compatibility require validation on a real Mac.

## Build a complete package

On Windows x64, install Git, Python 3.12+, Rust from
`codex-rs/rust-toolchain.toml`, Visual Studio C++ build tools with the Windows SDK,
and Go from [the hpatch source pin](third_party/hpatch/source.json).
Run in a Visual Studio developer environment:

```sh
python scripts/build_fork_release.py --cache-dir C:/build-cache/codex --output-dir dist
```

On an Apple Silicon Mac, install Xcode command-line tools and the same Python,
Rust and pinned Go toolchains, then run:

```sh
python3 scripts/build_fork_release.py --cache-dir "$HOME/Library/Caches/codex-build" --output-dir dist
```

The macOS builder normalizes state migration sources to LF before compilation.
Windows keeps the fork's CRLF migration policy. SQLx hashes these source bytes,
so use the native package builder for the matching platform.

Choose your own cache location. The builder places its temporary files and V8
artifacts on that drive to avoid cross-drive symlink problems. Cargo and Go must be on PATH;
`--cargo` and `--go` accept explicit executables. The build fetches the pinned
hpatch source and matching checksum-verified V8/ripgrep artifacts. It builds all
required Rust companions, produces a platform archive and SHA256SUMS, and bundles licenses
and hpatch source/binary provenance. It never relies on a sibling checkout.

The default `fast-release` profile avoids the cost of ThinLTO; use
`--profile release` for the full optimized build. Local clean builds of the CLI
and code-mode host measured about 7.0 GiB and 9.5 GiB peak target space respectively.
Caches, package assembly, and the rest of the toolchain require additional space.

## GitHub workflow

[Fork release](.github/workflows/fork-release.yml) runs manually or on
`doca-v<workspace-version>` tags, for example `doca-v0.157.1-doca`.
A manual run produces a seven-day artifact. A matching tag also creates a
**draft** GitHub release for review. Later fork versions should use an increasing
`-doca.N` suffix, updating Cargo manifests/lockfiles together.
Set `installer_tests_only` on a manual run to check both native installers without
compiling packages. Each platform tests its installer and builds on the same
runner. A queue delay on one platform leaves the other free to build.

The workflow uses a Windows runner with four Cargo jobs and a native macOS ARM64
runner with two Cargo jobs, no retained build cache, and no OpenAI signing credentials
or registry publishing. Both packages must pass native CLI and app-server startup
checks and native installer tests before a tag creates a draft containing both
archives, both installer scripts, and combined checksums. Publish a reviewed
stable draft as the latest GitHub release to make it available to the install
commands and `codex update`;
alpha tags create prereleases and are only installed by explicit version.
The inherited
OpenAI workflows have been removed from this branch; their source remains in the
upstream history. Do not re-enable them wholesale when merging upstream.

## Maintenance and attribution

Use `origin` for this fork and `upstream` for `https://github.com/openai/codex.git`.
Merge reviewed upstream releases into the maintained fork branch. Preserve
upstream authors; author fork changes as your GitHub identity. The hpatch companion
is maintained separately in [DOCaCola/hpatch](https://github.com/DOCaCola/hpatch);
see [its integration/build contract](third_party/hpatch/README.md).

Codex: [Apache-2.0](LICENSE), [NOTICE](NOTICE). hpatch: [MIT](third_party/hpatch/LICENSE).
