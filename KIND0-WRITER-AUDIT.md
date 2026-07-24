# kind-0 (profile metadata) writer audit — clobber-safety

**Branch:** `worker/kind0-clobber-safety` (off `main` @ `cbc754cf`).
**Goal:** make every kind-0 writer clobber-safe. Kind-0 is **absolute state** (NIP-01): a published event is the *whole* profile, and the relay clears every field the event omits. So a picture-less publish erases the avatar everywhere. The relay behaviour is spec-correct and **stays unchanged** (`crates/buzz-relay/src/handlers/side_effects.rs::handle_kind0_profile`, line 817 — passes all fields as `Some("")`, clearing absent ones). **The fix is at the WRITERS.**

Classes: **MERGE-SAFE** (reads current kind-0 + merges, omitted fields preserved) · **BARE-CLOBBER** (publishes a freshly-built object without merging → drops omitted fields) · **DEAD** (test-only / example / unwired).

---

## Live writers

| # | Writer | Location | Mechanism | Class (before) | Status |
|---|--------|----------|-----------|----------------|--------|
| 1 | CLI `cmd_set_profile` | `crates/buzz-cli/src/commands/users.rs:150` | read-merge-write via `buzz_sdk::build_profile` | MERGE-SAFE **but read failed OPEN** | **FIXED** ✅ |
| 2 | Desktop managed-agent sync | `desktop/src-tauri/src/relay.rs:350` `sync_managed_agent_profile` (+ `build_profile_event` :311) | desktop `events::build_profile`, POST `/events` (agent keys) | **BARE-CLOBBER** | **FIXED (unverified-on-turtle)** ⏳ |
| 3 | Desktop user profile save | `desktop/src-tauri/src/commands/profile.rs:36` `update_profile` | read-merge via `events::build_profile` | MERGE-SAFE **but read failed OPEN** (`unwrap_or(Null)` L60) | **FIXED (unverified-on-turtle)** ⏳ |
| 4 | forge `nostr-cli profile` verb | `/srv/forge/tools/nostr-cli:156` (publish engine :81) | **raw kind-0 via `nak`**, no merge, bypasses buzz CLI | **BARE-CLOBBER (latent)** | **GUARDED** ✅ |

### 1. CLI `cmd_set_profile` — FIXED (committed, tests green)
The merge was correct, but `fetch_current_profile` (users.rs:218) **failed open** to `{}` on: empty array (read-race), non-array response, or existing-but-unparseable content → merged onto `{}` → clobber. This is the recurring "profiles overwritten again" avatar scar. Now **fails closed**: existing profile → merge; empty query → cross-check `POST /count`, and **only `count==0`** (relay confirms a genuinely new key) permits a fresh write — `count>0` (read-race) / unconfirmable count / non-array / unparseable → **abort loudly**; transport error already aborts. Policy in pure fns `parse_profile_query` / `interpret_empty_with_count` / `merge_profile_fields`, **13 unit tests green** (part of `cargo test -p buzz-cli` = 130 pass). Covers **all forge-side writers** that funnel through `buzz users set-profile` (LAUNCH.md, mobee README, `scripts/provision-persona.sh`, onboarding docs — all pass only a subset of fields, so they *depended* on this merge).

### 2 & 3. Desktop — FIXED on-branch, **BUILT-BUT-UNVERIFIED-ON-TURTLE**
The `buzz-desktop` tauri crate can't build on this box (no `pkg-config`/webkit2gtk — it's Mac/Buildkite-built), so these changes are **type-unverified here**; `rustfmt` confirms they parse. Build/test steps + reality class: see `VERIFY.md`.
- **#2 (the healer)** bare-built `build_profile(Some(name),None,avatar,None,None)` — `about`/`nip05`/username `name` hardwired `None`, no read of the current kind-0. Background "healers" republish it: `desktop/src-tauri/src/commands/agents.rs:868` (`start_managed_agent`) and `desktop/src-tauri/src/managed_agents/restore.rs:232` (launch restore) → `reconcile_agent_profile` (agents.rs:915) → `sync_managed_agent_profile` (agents.rs:976). Explicit writers: create `agents.rs:643`, rename `agent_models.rs:275`. **This is almost certainly THE recurring scar.**
- **#3** merged, but read **failed open** (`unwrap_or(Value::Null)`) — same read-race class as the CLI.
- **Fix:** ported the CLI pattern — shared `merge_profile_content` + `parse_profile_content` + `interpret_empty_with_count` + a `/count` helper (`count_relay`/`count_relay_at`) + `fetch_current_profile_fail_closed` in `relay.rs`. `sync_managed_agent_profile` now reads the agent's current kind-0, carries forward `about`/`nip05`/`name`/(picture when avatar absent), and **fails closed**; its signature is unchanged so no call site (create/rename/healers) changes. `update_profile` uses the same fail-closed read. `build_profile_event` signature widened to take the merged fields (only caller = sync + its 3 unit tests, updated). 8 new unit tests added (Mac-gated).

### 4. forge `nostr-cli profile` verb — GUARDED (latent, forge-side)
Raw kind-0 publish via `nak` (`jq '{name,about}+picture'`, no merge), fully bypasses the buzz CLI. **Latent**: no automated callers, paused since 7/7, defaults to non-buzz relays (turtle strfry + damus + nos.lol). Not committable (`/srv/forge/tools` is not a git repo) — **edited in place**: the `profile` verb now **aborts with a loud error pointing at `buzz users set-profile`** unless `--i-know-this-clobbers` is passed. Verified: default path exits 1 with the guard message (no publish); flag is recognized.

---

## Confirmed NON-writers (ruled out, with evidence)

- **buzz-acp** — `crates/buzz-acp/src/pool.rs:1625` (`fetch_prompt_profile_lookup`), `lib.rs:196` are `.kind(Kind::Metadata)` **read** filters; `pool.rs:2624` is a test. The ACP harness does **not** self-publish a kind-0 on agent spawn/enrollment — the agent's profile is published by the desktop app (writer #2).
- **buzz-sdk** `build_profile` (`crates/buzz-sdk/src/builders.rs:473`) & **desktop** `events::build_profile` (`desktop/src-tauri/src/events.rs:457`) — pure builders (only `Some` fields emitted); clobber-vs-merge is the caller's responsibility. Not publishers.
- **web/**, **mobile/**, **sprig**, **buzz-agent**, **buzz-persona** — no kind-0 writer. **buzz-admin** writes only 39000/1/2.
- **buzz MCP marketplace plugin** (`/srv/forge/marketplace/plugins/buzz/server.ts`) — exposes send/read/subscribe/unsubscribe/channels/log only; **no profile/set-profile/setMetadata tool** → cannot write a kind-0.
- **DEAD/test:** `examples/countdown-bot/src/main.rs:155` (example, sets all its own fields); `desktop/src/testing/e2eBridge.ts` (Playwright mock, read-merges); `crates/buzz-test-client/tests/*` E2E publishers; assorted `#[cfg(test)]` fixtures.

---

## Relationship to in-flight upstream `origin/fix/desktop-stop-healing-kind0` (tip `b3b669f4`)

**Complementary — both should land.** That branch **removes the background healers** (deletes the `reconcile_agent_profile` chain + the two implicit spawns in `start_managed_agent` / launch-restore), so the desktop only publishes kind-0 on explicit user action. It does **not** convert the remaining explicit writer to read-merge — a create/rename still bare-builds from name+avatar and drops `about`/`nip05`. This branch (#2/#3 above) makes the **writers themselves** clobber-safe. If both land: fewer kind-0 writes **and** every remaining write is non-clobbering. If only one lands, each still closes a real gap.

`origin/tho/activity-ownership-kind0` is orthogonal (consumes kind-0 as an authz proof; not a writer).
