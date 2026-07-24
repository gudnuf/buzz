use crate::client::{normalize_write_response, BuzzClient};
use crate::error::CliError;
use crate::validate::validate_hex64;

// TODO(phase-4): Replace raw nostr::EventBuilder usage in cmd_set_presence with buzz-sdk builder

/// Get user profiles (kind:0 metadata events).
///
/// - 0 pubkeys, no name → query our own profile
/// - 1+ pubkeys → query those users' profiles
/// - --name "foo" → NIP-50 search on kind:0, then client-side filter
pub async fn cmd_get_users(
    client: &BuzzClient,
    pubkeys: &[String],
    name: Option<&str>,
    format: &crate::OutputFormat,
) -> Result<(), CliError> {
    if let Some(query) = name {
        if !pubkeys.is_empty() {
            return Err(CliError::Usage(
                "--name and --pubkey are mutually exclusive".into(),
            ));
        }
        return search_by_name(client, query, format).await;
    }

    for pk in pubkeys {
        validate_hex64(pk)?;
    }
    if pubkeys.len() > 200 {
        return Err(CliError::Usage("--pubkey: maximum 200 pubkeys".into()));
    }

    let my_pk = client.keys().public_key().to_hex();
    let authors: Vec<&str> = if pubkeys.is_empty() {
        vec![my_pk.as_str()]
    } else {
        pubkeys.iter().map(|s| s.as_str()).collect()
    };

    let filter = serde_json::json!({
        "kinds": [0],
        "authors": authors,
        "limit": authors.len()
    });
    let resp = client.query(&filter).await?;
    let events: Vec<serde_json::Value> = serde_json::from_str(&resp).unwrap_or_default();
    let profiles: Vec<serde_json::Value> = events
        .iter()
        .filter_map(|e| {
            let content_str = e.get("content")?.as_str()?;
            let mut profile: serde_json::Value = serde_json::from_str(content_str).ok()?;
            if let Some(obj) = profile.as_object_mut() {
                obj.insert(
                    "pubkey".to_string(),
                    serde_json::json!(e.get("pubkey").and_then(|v| v.as_str()).unwrap_or("")),
                );
            }
            Some(profile)
        })
        .collect();
    let output = match format {
        crate::OutputFormat::Compact => {
            let compact: Vec<serde_json::Value> = profiles
                .iter()
                .map(|p| serde_json::json!({
                    "pubkey": p.get("pubkey").cloned().unwrap_or_default(),
                    "display_name": p.get("display_name").or_else(|| p.get("name")).cloned().unwrap_or_default(),
                }))
                .collect();
            serde_json::to_string(&compact).unwrap_or_default()
        }
        crate::OutputFormat::Json => serde_json::to_string(&profiles).unwrap_or_default(),
    };
    println!("{output}");
    Ok(())
}

/// Search for users by display name via NIP-50 full-text search on kind:0 profiles.
/// Returns [] if the relay does not implement NIP-50 search.
async fn search_by_name(
    client: &BuzzClient,
    query: &str,
    format: &crate::OutputFormat,
) -> Result<(), CliError> {
    if query.trim().is_empty() {
        return Err(CliError::Usage("--name cannot be empty".into()));
    }

    let filter = serde_json::json!({
        "kinds": [0],
        "search": query,
        "limit": 100
    });
    let raw = client.query(&filter).await?;

    // Parse and filter client-side for case-insensitive substring match
    // on display_name or name fields (NIP-50 may return broader matches).
    let events: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| CliError::Other(format!("failed to parse response: {e}")))?;

    let Some(arr) = events.as_array() else {
        println!("[]");
        return Ok(());
    };

    let lower_query = query.to_ascii_lowercase();
    let profiles: Vec<serde_json::Value> = arr
        .iter()
        .filter_map(|event| {
            let content_str = event.get("content").and_then(|v| v.as_str())?;
            let content: serde_json::Value = serde_json::from_str(content_str).ok()?;
            let display_name = content
                .get("display_name")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let name = content.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if !display_name.to_ascii_lowercase().contains(&lower_query)
                && !name.to_ascii_lowercase().contains(&lower_query)
            {
                return None;
            }
            let mut profile = content;
            if let Some(obj) = profile.as_object_mut() {
                obj.insert(
                    "pubkey".to_string(),
                    serde_json::json!(event.get("pubkey").and_then(|v| v.as_str()).unwrap_or("")),
                );
            }
            Some(profile)
        })
        .collect();
    let output = match format {
        crate::OutputFormat::Compact => {
            let compact: Vec<serde_json::Value> = profiles
                .iter()
                .map(|p| serde_json::json!({
                    "pubkey": p.get("pubkey").cloned().unwrap_or_default(),
                    "display_name": p.get("display_name").or_else(|| p.get("name")).cloned().unwrap_or_default(),
                }))
                .collect();
            serde_json::to_string(&compact).unwrap_or_default()
        }
        crate::OutputFormat::Json => serde_json::to_string(&profiles).unwrap_or_default(),
    };
    println!("{output}");
    Ok(())
}

pub async fn cmd_set_profile(
    client: &BuzzClient,
    display_name: Option<&str>,
    avatar_url: Option<&str>,
    about: Option<&str>,
    nip05_handle: Option<&str>,
) -> Result<(), CliError> {
    if display_name.is_none() && avatar_url.is_none() && about.is_none() && nip05_handle.is_none() {
        return Err(CliError::Usage(
            "at least one field required (--name, --avatar, --about, --nip05)".into(),
        ));
    }

    // Read-merge-write: fetch the current profile, merge in the new fields, then
    // sign. `fetch_current_profile` fails CLOSED — it aborts rather than return an
    // empty profile whenever a read is ambiguous, so a transient read miss can
    // never clobber the existing kind:0 (e.g. blank out the avatar `picture`).
    let current = fetch_current_profile(client).await?;

    // Merge caller-supplied fields over the current profile: fields the caller
    // omits are carried forward (never dropped). See `merge_profile_fields`.
    let merged = merge_profile_fields(&current, display_name, avatar_url, about, nip05_handle);

    let builder = buzz_sdk::build_profile(
        merged.display_name.as_deref(),
        None, // `name` field (username) — not exposed by CLI
        merged.picture.as_deref(),
        merged.about.as_deref(),
        merged.nip05.as_deref(),
    )
    .map_err(|e| CliError::Other(format!("build_profile failed: {e}")))?;

    let event = client.sign_event(builder)?;

    let resp = client.submit_event(event).await?;
    println!("{}", normalize_write_response(&resp));
    Ok(())
}

/// The profile fields that will populate a new kind:0 event after merging.
struct MergedProfile {
    display_name: Option<String>,
    picture: Option<String>,
    about: Option<String>,
    nip05: Option<String>,
}

/// Merge caller-supplied profile fields over the current kind:0 profile.
///
/// Caller-supplied fields win; every field the caller omits falls back to the
/// current profile so it is carried forward rather than dropped. `display_name`
/// falls back to the current `display_name`, then the current `name`. This is
/// the whole reason a partial update (e.g. a bare `--avatar`) does not blank the
/// other fields — provided `current` is the real profile (see
/// `fetch_current_profile`, which fails closed to guarantee that).
fn merge_profile_fields(
    current: &serde_json::Map<String, serde_json::Value>,
    display_name: Option<&str>,
    avatar_url: Option<&str>,
    about: Option<&str>,
    nip05_handle: Option<&str>,
) -> MergedProfile {
    let current_str = |key: &str| {
        current
            .get(key)
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
    };
    MergedProfile {
        display_name: display_name
            .map(|s| s.to_string())
            .or_else(|| current_str("display_name"))
            .or_else(|| current_str("name")),
        picture: avatar_url
            .map(|s| s.to_string())
            .or_else(|| current_str("picture")),
        about: about
            .map(|s| s.to_string())
            .or_else(|| current_str("about")),
        nip05: nip05_handle
            .map(|s| s.to_string())
            .or_else(|| current_str("nip05")),
    }
}

/// Fetch the current user's profile metadata via POST /query (kind:0), failing
/// CLOSED so a transient read miss can never clobber an existing profile.
///
/// Kind:0 is absolute state (NIP-01): the relay treats a published event as the
/// whole profile and clears every field the event omits, so merging new fields
/// onto an empty base would erase everything the caller didn't re-supply (most
/// painfully the avatar `picture`). The fail-closed policy lives in the pure
/// `parse_profile_query` / `interpret_empty_with_count` helpers; this is the
/// thin I/O wrapper. Any transport/relay error propagates (via `?`) and aborts.
async fn fetch_current_profile(
    client: &BuzzClient,
) -> Result<serde_json::Map<String, serde_json::Value>, CliError> {
    let my_pk = client.keys().public_key().to_hex();
    let filter = serde_json::json!({
        "kinds": [0],
        "authors": [my_pk],
        "limit": 1
    });
    let raw = client.query(&filter).await?;
    match parse_profile_query(&raw)? {
        Some(profile) => Ok(profile),
        // Empty read — disambiguate "genuinely new key" from "read-race" via COUNT.
        None => {
            let count_raw = client.count(&filter).await?;
            interpret_empty_with_count(&count_raw)
        }
    }
}

/// Parse a raw kind:0 `/query` response, failing closed.
///
/// - `Ok(Some(profile))` — a kind:0 event is present and its content parses into
///   a JSON object.
/// - `Ok(None)` — a well-formed but empty array (no event); the caller must
///   disambiguate a genuinely-new key from a read-race via COUNT.
/// - `Err(..)` — a non-array response, or an existing event whose content is
///   missing, not a string, not valid JSON, or not an object. We refuse to
///   overwrite a profile we cannot read.
fn parse_profile_query(
    raw: &str,
) -> Result<Option<serde_json::Map<String, serde_json::Value>>, CliError> {
    let events: serde_json::Value = serde_json::from_str(raw)
        .map_err(|e| CliError::Other(format!("failed to parse profile query: {e}")))?;

    let arr = events.as_array().ok_or_else(|| {
        CliError::Other(format!(
            "profile read returned a non-array response ({raw}); refusing to write to \
             avoid clobbering an existing profile — retry"
        ))
    })?;

    let Some(event) = arr.first() else {
        return Ok(None);
    };

    let content_str = event
        .get("content")
        .and_then(|c| c.as_str())
        .ok_or_else(|| {
            CliError::Other(
                "existing kind:0 event has no string content; refusing to write to avoid \
                 clobbering the current profile"
                    .into(),
            )
        })?;
    let content: serde_json::Value = serde_json::from_str(content_str).map_err(|e| {
        CliError::Other(format!(
            "existing kind:0 profile content is not valid JSON ({e}); refusing to write \
             to avoid clobbering it"
        ))
    })?;
    let obj = content.as_object().ok_or_else(|| {
        CliError::Other(
            "existing kind:0 profile content is not a JSON object; refusing to write to \
             avoid clobbering it"
                .into(),
        )
    })?;
    Ok(Some(obj.clone()))
}

/// Interpret the COUNT cross-check used to disambiguate an empty profile read.
///
/// `Ok(empty map)` ONLY when the relay authoritatively reports zero kind:0
/// events (a genuinely new key — a fresh write clobbers nothing). `Err`
/// otherwise: a positive count means the profile exists and the empty read was a
/// race; an unparseable/absent count means we cannot confirm absence. Both refuse
/// the write rather than merge against `{}`.
fn interpret_empty_with_count(
    count_raw: &str,
) -> Result<serde_json::Map<String, serde_json::Value>, CliError> {
    let count_val: serde_json::Value = serde_json::from_str(count_raw)
        .map_err(|e| CliError::Other(format!("failed to parse profile count: {e}")))?;
    match count_val.get("count").and_then(|v| v.as_u64()) {
        Some(0) => Ok(serde_json::Map::new()),
        Some(n) => Err(CliError::Other(format!(
            "profile read came back empty but the relay reports {n} kind:0 event(s) for \
             this key — refusing to write to avoid clobbering the existing profile \
             (read-race); retry the command"
        ))),
        None => Err(CliError::Other(format!(
            "could not confirm profile absence: unexpected count response ({count_raw}); \
             refusing to write to avoid clobbering an existing profile"
        ))),
    }
}

/// Get presence status for users — query kind:40902 presence snapshot events.
pub async fn cmd_get_presence(client: &BuzzClient, pubkeys_csv: &str) -> Result<(), CliError> {
    let pubkeys: Vec<&str> = pubkeys_csv
        .split(',')
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    for pk in &pubkeys {
        validate_hex64(pk)?;
    }

    let filter = serde_json::json!({
        "kinds": [40902],
        "authors": pubkeys,
        "limit": pubkeys.len()
    });
    let resp = client.query(&filter).await?;
    let events: Vec<serde_json::Value> = serde_json::from_str(&resp).unwrap_or_default();
    let presence: Vec<serde_json::Value> = events
        .iter()
        .map(|e| {
            serde_json::json!({
                "pubkey": presence_subject(e),
                "status": e.get("content").and_then(|v| v.as_str()).unwrap_or(""),
                "updated_at": e.get("created_at").and_then(|v| v.as_u64()).unwrap_or(0),
            })
        })
        .collect();
    let output = serde_json::to_string(&presence).unwrap_or_default();
    println!("{output}");
    Ok(())
}

fn presence_subject(event: &serde_json::Value) -> &str {
    event
        .get("tags")
        .and_then(|tags| tags.as_array())
        .and_then(|tags| {
            tags.iter()
                .find_map(|tag| match tag.as_array()?.as_slice() {
                    [name, subject, ..] if name == "p" => subject.as_str(),
                    _ => None,
                })
        })
        .unwrap_or_else(|| event.get("pubkey").and_then(|v| v.as_str()).unwrap_or(""))
}

/// Set presence status — sign and submit a kind:20001 presence update event via WebSocket.
///
/// Kind 20001 is ephemeral and only accepted via WebSocket connections. This
/// method connects to the relay over WS, performs NIP-42 authentication, and
/// publishes the event directly — bypassing the HTTP bridge.
pub async fn cmd_set_presence(client: &BuzzClient, status: &str) -> Result<(), CliError> {
    let builder = buzz_sdk::build_presence_update(status).map_err(crate::validate::sdk_err)?;
    let event = client.sign_event(builder)?;

    let resp = client.publish_ephemeral_event(event).await?;
    println!("{}", normalize_write_response(&resp));
    Ok(())
}

pub async fn dispatch(
    cmd: crate::UsersCmd,
    client: &BuzzClient,
    format: &crate::OutputFormat,
) -> Result<(), CliError> {
    use crate::UsersCmd;
    match cmd {
        UsersCmd::Get { pubkeys, name } => {
            cmd_get_users(client, &pubkeys, name.as_deref(), format).await
        }
        UsersCmd::SetProfile {
            name,
            avatar,
            about,
            nip05,
        } => {
            cmd_set_profile(
                client,
                name.as_deref(),
                avatar.as_deref(),
                about.as_deref(),
                nip05.as_deref(),
            )
            .await
        }
        UsersCmd::Presence { pubkeys } => cmd_get_presence(client, &pubkeys).await,
        UsersCmd::SetPresence { status } => cmd_set_presence(client, &status.to_string()).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn presence_subject_uses_p_tag() {
        let event = json!({"pubkey": "relay", "tags": [["p", "user"]]});
        assert_eq!(presence_subject(&event), "user");
    }

    #[test]
    fn presence_subject_falls_back_to_author_without_p_tag() {
        let event = json!({"pubkey": "user", "tags": [["status", "online"]]});
        assert_eq!(presence_subject(&event), "user");
    }

    #[test]
    fn presence_subject_falls_back_to_author_for_malformed_p_tag() {
        let event = json!({"pubkey": "user", "tags": [["p"]]});
        assert_eq!(presence_subject(&event), "user");
    }

    fn obj(v: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
        v.as_object()
            .expect("test fixture must be an object")
            .clone()
    }

    // ── The clobber-regression tooth: a partial update must NOT drop the picture ──

    #[test]
    fn partial_update_preserves_omitted_picture_and_name() {
        // Current profile has name + avatar + about + nip05.
        let current = obj(json!({
            "display_name": "keeper:buzz",
            "picture": "https://relay/av.png",
            "about": "forge buzz keeper",
            "nip05": "buzz@relay"
        }));

        // Caller updates ONLY --about; name/avatar/nip05 omitted (the exact shape
        // that produced the recurring avatar-clobber).
        let merged = merge_profile_fields(&current, None, None, Some("new about"), None);

        // Everything the caller omitted is carried forward; about is updated.
        // build_profile emits exactly the `Some` fields, so a preserved
        // `picture` here means the published kind:0 still carries the avatar.
        assert_eq!(merged.picture.as_deref(), Some("https://relay/av.png"));
        assert_eq!(merged.display_name.as_deref(), Some("keeper:buzz"));
        assert_eq!(merged.nip05.as_deref(), Some("buzz@relay"));
        assert_eq!(merged.about.as_deref(), Some("new about"));
    }

    #[test]
    fn caller_fields_win_over_current() {
        let current = obj(json!({"display_name": "old", "picture": "old.png"}));
        let merged = merge_profile_fields(&current, Some("new"), Some("new.png"), None, None);
        assert_eq!(merged.display_name.as_deref(), Some("new"));
        assert_eq!(merged.picture.as_deref(), Some("new.png"));
    }

    #[test]
    fn display_name_falls_back_to_current_name_field() {
        // Profile stored under `name` (username) only — merge promotes it.
        let current = obj(json!({"name": "legacyname", "picture": "p"}));
        let merged = merge_profile_fields(&current, None, None, None, None);
        assert_eq!(merged.display_name.as_deref(), Some("legacyname"));
        assert_eq!(merged.picture.as_deref(), Some("p"));
    }

    #[test]
    fn fresh_write_on_new_key_uses_caller_fields_only() {
        // Confirmed-new key (empty base): only caller fields, nothing to clobber.
        let empty = serde_json::Map::new();
        let merged = merge_profile_fields(&empty, Some("newname"), Some("newpic"), None, None);
        assert_eq!(merged.display_name.as_deref(), Some("newname"));
        assert_eq!(merged.picture.as_deref(), Some("newpic"));
        assert!(merged.about.is_none());
        assert!(merged.nip05.is_none());
    }

    // ── Fail-closed teeth: every ambiguous / failed read REJECTS the write ──

    #[test]
    fn existing_profile_query_parses_to_found_with_picture() {
        let raw = r#"[{"pubkey":"ab","content":"{\"display_name\":\"n\",\"picture\":\"p.png\"}"}]"#;
        let map = parse_profile_query(raw)
            .expect("valid response parses")
            .expect("profile is present");
        assert_eq!(map.get("picture").and_then(|v| v.as_str()), Some("p.png"));
    }

    #[test]
    fn empty_array_query_is_none_pending_count() {
        assert!(parse_profile_query("[]")
            .expect("valid empty array")
            .is_none());
    }

    #[test]
    fn non_array_response_is_rejected() {
        // An error-shaped body must NEVER be treated as an empty profile.
        assert!(parse_profile_query(r#"{"error":"boom"}"#).is_err());
        assert!(parse_profile_query("null").is_err());
    }

    #[test]
    fn existing_but_unparseable_content_is_rejected() {
        // A profile exists but its content is not JSON — refuse, do not clobber.
        assert!(parse_profile_query(r#"[{"content":"this is not json"}]"#).is_err());
    }

    #[test]
    fn existing_event_without_string_content_is_rejected() {
        assert!(parse_profile_query(r#"[{"pubkey":"ab"}]"#).is_err()); // no content
        assert!(parse_profile_query(r#"[{"content":{"display_name":"n"}}]"#).is_err());
        // not a string
    }

    #[test]
    fn content_that_is_not_an_object_is_rejected() {
        assert!(parse_profile_query(r#"[{"content":"[1,2,3]"}]"#).is_err());
        assert!(parse_profile_query(r#"[{"content":"\"just a string\""}]"#).is_err());
    }

    #[test]
    fn count_zero_confirms_new_key_and_permits_fresh_write() {
        let map = interpret_empty_with_count(r#"{"count":0}"#).expect("count 0 is safe");
        assert!(map.is_empty());
    }

    #[test]
    fn empty_read_but_count_positive_is_rejected_as_read_race() {
        // THE recurring scar: query empty while the relay still holds a profile.
        assert!(interpret_empty_with_count(r#"{"count":1}"#).is_err());
        assert!(interpret_empty_with_count(r#"{"count":42}"#).is_err());
    }

    #[test]
    fn unconfirmable_count_is_rejected() {
        assert!(interpret_empty_with_count("not json").is_err());
        assert!(interpret_empty_with_count("{}").is_err()); // no count field
        assert!(interpret_empty_with_count(r#"{"count":"nan"}"#).is_err()); // wrong type
    }
}
