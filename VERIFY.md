# VERIFY — kind-0 clobber-safety (branch `worker/kind0-clobber-safety`)

## Reality class

| Change | Class | Verified |
|--------|-------|----------|
| CLI `buzz-cli` fail-closed (`cmd_set_profile` / `fetch_current_profile`) | **REAL — VERIFIED** | `cargo test -p buzz-cli` → **130 pass** (incl. 13 new clobber teeth), built on turtle |
| Desktop `sync_managed_agent_profile` + `update_profile` read-merge + fail-closed | **BUILT-BUT-UNVERIFIED-ON-TURTLE** | `rustfmt` parses clean; **NOT type-checked / NOT test-run** — the `buzz-desktop` tauri crate has no build toolchain on turtle (no `pkg-config`/webkit2gtk; it's Mac/Buildkite-built) |
| forge `nostr-cli profile` clobber guard | **REAL — VERIFIED** | `bash -n` clean; default path exits 1 with the guard error and does not publish |

**Do not report the desktop change as "fixed" until a Mac build runs the teeth below.**

## What still needs a Mac (or any host that builds the tauri crate)

The desktop crate is excluded from the root cargo workspace (see AGENTS.md "Common Gotchas" #5). Run from a checkout of this branch on macOS with the buzz toolchain active (`. ./bin/activate-hermit`):

```bash
# 1. Type-check + unit-test the desktop backend (this is the gate)
cargo test --manifest-path desktop/src-tauri/Cargo.toml -- relay:: profile

#    Expect the new clobber-safety tests to pass:
#      relay::tests::merge_preserves_omitted_picture_about_nip05_name
#      relay::tests::merge_caller_avatar_wins_else_carried_forward
#      relay::tests::merge_on_new_key_uses_caller_fields_only
#      relay::tests::count_zero_confirms_new_key_permits_fresh_write
#      relay::tests::empty_read_but_count_positive_is_rejected_as_read_race
#      relay::tests::unconfirmable_count_is_rejected
#      relay::tests::parse_profile_content_reads_object
#      relay::tests::profile_event_* (the 3 existing tests, updated for the new build_profile_event signature)

# 2. Full desktop gate (fmt + clippy + tauri build) — as CI runs it
just ci        # or, scoped: cargo clippy --manifest-path desktop/src-tauri/Cargo.toml
```

If `just desktop-tauri-fmt` complains in a worktree, run it from the main checkout (AGENTS.md gotcha #6) — the code here is already `rustfmt`-clean at edition 2021.

## Manual smoke (optional, against a LOCAL/throwaway relay only)

Charter forbids prod relay writes. Against `ws://localhost:3000` (`just relay`):
1. Publish an agent kind-0 with name + avatar (create a managed agent).
2. Rename the agent (no avatar arg). **Assert the avatar (`picture`) survives** — pre-fix it was dropped.
3. Add an `about`/`nip05` to that key by hand, rename again → **`about`/`nip05` survive**.
4. Point the client at a relay that returns an empty read while the profile exists → **the write is rejected** (fail-closed), not a clobber.

## Relationship to `origin/fix/desktop-stop-healing-kind0` (tip `b3b669f4`)

**Complementary — both should land.** That branch removes the background healers (the `reconcile_agent_profile` chain + its two implicit spawns), so the desktop publishes kind-0 only on explicit user action. It does **not** make the remaining explicit writer read-merge (still drops `about`/`nip05`). This branch makes the *writers themselves* clobber-safe (read-merge + fail-closed). Landing both = fewer kind-0 writes **and** every remaining write non-clobbering. Recommended order: take the upstream healer-removal, then this branch's writer read-merge on top (they touch overlapping functions in `relay.rs`/`agents.rs` — expect a small manual merge around `sync_managed_agent_profile`).
