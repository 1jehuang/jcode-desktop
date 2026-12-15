//! Graph events from saved sessions, without retaining transcript bodies.
use super::UnfinishedTodo;
use jcode_base::{
    message::{ContentBlock, Role},
    session::{Session, StoredDisplayRole},
    session_telemetry::load_context,
};
use serde_json::Value;
use std::{collections::HashMap, time::SystemTime};

#[derive(Clone, Debug)]
pub struct History {
    pub created: SystemTime,
    pub changes: Vec<(SystemTime, Change)>,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Spawn { id: String, label: String },
    Todos(Vec<UnfinishedTodo>),
    Context(f32),
    Message { to: String, tokens: usize },
    Report { from: String, tokens: usize },
    Activity,
}
fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
fn session_id(s: &str) -> bool {
    s.strip_prefix("session_").is_some_and(identifier)
}

pub fn load(id: &str) -> Option<History> {
    if !session_id(id) {
        return None;
    }
    // Session::load replays journal deltas on top of the snapshot.
    let session = Session::load(id).ok()?;
    if session.id != id {
        return None;
    }
    let limit = load_context(&session)
        .and_then(|t| t.context_limit)
        .filter(|n| *n > 0);
    let created = session.created_at.into();
    let mut at = created;
    let mut changes = Vec::new();
    let mut pending = HashMap::new();
    for msg in &session.messages {
        if let Some(ts) = msg.timestamp {
            at = ts.into();
        }
        if let (Some(n), Some(limit)) = (
            msg.token_usage.as_ref().and_then(|u| u.prompt_tokens),
            limit,
        ) {
            changes.push((
                at,
                Change::Context((100.0 * n as f64 / limit as f64).min(100.0) as f32),
            ));
        }
        for block in msg.content.iter() {
            let change = match block {
                ContentBlock::ToolUse {
                    id, name, input, ..
                } if msg.role == Role::Assistant => {
                    pending.insert(id.as_str(), (name.as_str(), input));
                    Some(Change::Activity)
                }
                ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    is_error,
                } => pending
                    .remove(tool_use_id.as_str())
                    .filter(|_| *is_error != Some(true))
                    .and_then(|(name, input)| result(name, input, content)),
                ContentBlock::Text { text, .. }
                    if msg.role == Role::User
                        && msg.display_role == Some(StoredDisplayRole::System) =>
                {
                    report(text)
                }
                _ => None,
            };
            if let Some(change) = change {
                changes.push((at, change));
            }
        }
    }
    Some(History { created, changes })
}

fn report(text: &str) -> Option<Change> {
    let from = text.lines().find_map(|line| {
        line.trim()
            .strip_prefix("Agent ")?
            .split_once(" finished their work")
            .map(|(name, _)| name)
    })?;
    identifier(from).then(|| Change::Report {
        from: from.into(),
        tokens: text.len().div_ceil(4),
    })
}

fn result(name: &str, input: &Value, body: &str) -> Option<Change> {
    let body = body.trim();
    if name == "todo" {
        // Only the initial snapshot is JSON. A human-readable plan may follow.
        let rows = serde_json::Deserializer::from_str(body)
            .into_iter::<Vec<Value>>()
            .next()?
            .ok()?;
        let todos = rows
            .iter()
            .map(|row| {
                Some(UnfinishedTodo {
                    content: row["name"]
                        .as_str()
                        .or_else(|| row["content"].as_str())?
                        .into(),
                    status: row["status"].as_str()?.into(),
                    group: row["group"].as_str().map(String::from),
                })
            })
            .collect::<Option<_>>()?;
        return Some(Change::Todos(todos));
    }
    if name != "swarm" {
        return None;
    }
    let body = body.strip_prefix("[swarm] ").unwrap_or(body);
    match input["action"].as_str()? {
        "spawn" => {
            let id = body
                .strip_prefix("Spawned new agent: ")?
                .lines()
                .next()?
                .trim();
            session_id(id).then(|| Change::Spawn {
                id: id.into(),
                label: input["label"].as_str().unwrap_or_default().into(),
            })
        }
        "message" => {
            let (to, message) = body
                .strip_prefix("Direct message sent to ")?
                .split_once(':')?;
            session_id(to).then(|| Change::Message {
                to: to.into(),
                tokens: message.trim().len().div_ceil(4),
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn spawn_uses_returned_local_id_and_lane_only() {
        let input = json!({"action":"spawn","label":"build","prompt":"private"});
        assert_eq!(
            result(
                "swarm",
                &input,
                "Spawned new agent: session_fox-1\nLane build: details"
            ),
            Some(Change::Spawn {
                id: "session_fox-1".into(),
                label: "build".into()
            })
        );
        for bad in ["session_../other", "session_", "remote:session_fox"] {
            assert!(result("swarm", &input, &format!("Spawned new agent: {bad}")).is_none());
        }
        assert!(result("bash", &input, "Spawned new agent: session_fox").is_none());
    }

    #[test]
    fn messages_keep_only_direction_and_size() {
        let input = json!({"action":"message"});
        assert_eq!(
            result(
                "swarm",
                &input,
                "Direct message sent to session_fox: private"
            ),
            Some(Change::Message {
                to: "session_fox".into(),
                tokens: 2
            })
        );
        assert!(
            result(
                "swarm",
                &input,
                "Failed: Direct message sent to session_fox: private"
            )
            .is_none()
        );
        let text =
            "Agent fox finished their work and is ready for more.\n\nFinal response: private";
        assert_eq!(
            report(text),
            Some(Change::Report {
                from: "fox".into(),
                tokens: text.len().div_ceil(4)
            })
        );
    }

    #[test]
    fn todo_snapshots_accept_both_title_formats() {
        let body = r#"[{"name":"Build","status":"completed","description":"private"},{"content":"Ship","status":"pending","group":"release"}]"#;
        assert_eq!(
            result("todo", &Value::Null, &format!("{body}\n\nPlan:\n{{}}")),
            result("todo", &Value::Null, body)
        );
        assert_eq!(
            result("todo", &Value::Null, body),
            Some(Change::Todos(vec![
                UnfinishedTodo {
                    content: "Build".into(),
                    status: "completed".into(),
                    group: None
                },
                UnfinishedTodo {
                    content: "Ship".into(),
                    status: "pending".into(),
                    group: Some("release".into())
                }
            ]))
        );
        assert_eq!(
            result("todo", &Value::Null, "[]"),
            Some(Change::Todos(vec![]))
        );
        assert!(result("todo", &Value::Null, "[{}]").is_none());
    }
}
