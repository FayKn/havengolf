use std::sync::atomic::{AtomicBool, Ordering};

use reqwest::blocking::Client;
use serde_json::{Value, json};

use super::{Session, identifier, next_page};
use crate::live::{
    EvidenceError, FeedbackCommand, FeedbackEntry, FeedbackError, FeedbackResult, FeedbackTarget,
    MediaError,
};

impl Session {
    pub(in crate::live) fn feedback(
        &self,
        portfolio: &str,
        target: FeedbackTarget,
        command: FeedbackCommand,
        cancelled: &AtomicBool,
    ) -> Result<FeedbackResult, FeedbackError> {
        let (kind, id) = match &target {
            FeedbackTarget::Collection(id) => ("collections", id),
            FeedbackTarget::Evidence(id) => ("evidence", id),
        };
        if !identifier(portfolio) || !identifier(id) {
            return Err(FeedbackError::Read);
        }
        let client = Self::client().map_err(read_error)?;
        let base = format!("/api/v1/portfolios/{portfolio}");
        let resource = format!("{base}/{kind}/{id}");
        let read_entries = |path| {
            self.feedback_pages(&client, path, cancelled, feedback_entry)
                .map(FeedbackResult::Entries)
        };
        match command {
            FeedbackCommand::Read => read_entries(&format!("{resource}/comments")),
            FeedbackCommand::Replies(parent) if identifier(&parent) => {
                read_entries(&format!("{base}/comments/{parent}/children"))
            }
            FeedbackCommand::Replies(_) => Err(FeedbackError::Read),
            FeedbackCommand::Recipients => self
                .feedback_pages(
                    &client,
                    &format!("{resource}/shared-users"),
                    cancelled,
                    |row| {
                        let person = row.get("user").unwrap_or(row);
                        let id = number(person.get("id")?)?;
                        let name = person.get("name")?.as_str()?.trim();
                        (!name.is_empty()).then(|| (id, name.chars().take(200).collect()))
                    },
                )
                .map(FeedbackResult::Recipients),
            FeedbackCommand::Send { people, question } => {
                let question = question.trim();
                if people.is_empty() || question.is_empty() || question.chars().count() > 10_000 {
                    return Err(FeedbackError::Send);
                }

                let path = match target {
                    FeedbackTarget::Collection(_) => format!("{resource}/feedback-requests"),
                    FeedbackTarget::Evidence(_) => {
                        let version = self
                            .latest_version(&client, portfolio, id)
                            .map_err(send_error)?;
                        let version = version
                            .get("id")
                            .and_then(number)
                            .ok_or(FeedbackError::Send)?;
                        format!("{base}/evidence-versions/{version}/feedback-requests")
                    }
                };

                let user_url = self
                    .origin
                    .join("/api/v1/users/current")
                    .map_err(|_| FeedbackError::Send)?;
                let (user, _) = self.get(&client, user_url).map_err(read_error)?;
                let user = user
                    .pointer("/data/user")
                    .or(user.pointer("/data/attributes"))
                    .or(user.get("user"))
                    .or(user.get("data"))
                    .unwrap_or(&user);
                let mut payload = json!({
                    "text": question.lines().map(|line| format!("<p>{}</p>", crate::export::escape(line))).collect::<String>(),
                    "feedback_recipient_ids": people,
                    "attachments": [],
                    "goal_ids": [],
                    "sub_goal_ids": [],
                });
                if let Some(role) = user
                    .get("current_role")
                    .or(user.get("currentRole"))
                    .and_then(Value::as_str)
                {
                    payload["created_by_role"] = json!(role);
                }
                if cancelled.load(Ordering::Relaxed) {
                    return Err(FeedbackError::Session);
                }
                self.post_json(&client, &path, payload, true)
                    .map_err(send_error)?;
                Ok(FeedbackResult::Sent)
            }
        }
    }

    fn feedback_pages<T>(
        &self,
        client: &Client,
        path: &str,
        cancelled: &AtomicBool,
        parse: impl Fn(&Value) -> Option<T>,
    ) -> Result<Vec<T>, FeedbackError> {
        let mut url = self.origin.join(path).map_err(|_| FeedbackError::Read)?;
        url.set_query(Some("page=1"));
        let mut result = Vec::new();
        for page in 1..=24 {
            if cancelled.load(Ordering::Relaxed) {
                return Err(FeedbackError::Session);
            }
            let (body, link) = self.get(client, url.clone()).map_err(read_error)?;
            let data = body.get("data").unwrap_or(&body);
            let rows = data
                .as_array()
                .or_else(|| {
                    ["items", "comments", "users", "value"]
                        .iter()
                        .find_map(|key| data.get(key)?.as_array())
                })
                .ok_or(FeedbackError::Read)?;
            result.extend(rows.iter().filter_map(&parse));
            match next_page(&url, &body, link.as_deref(), page) {
                Some(next) if next != url => url = next,
                Some(_) => return Err(FeedbackError::Read),
                None => return Ok(result),
            }
        }
        Err(FeedbackError::Read)
    }
}

fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn feedback_entry(row: &Value) -> Option<FeedbackEntry> {
    let row = row.get("comment").unwrap_or(row);
    let id = number(row.get("id")?)?.to_string();
    let author = row
        .pointer("/created_by/name")
        .or(row.pointer("/createdBy/name"))
        .and_then(Value::as_str)
        .unwrap_or("Portflow");
    let date = row
        .get("created_at")
        .or(row.get("createdAt"))
        .and_then(Value::as_str);
    let request = row
        .get("comment_type")
        .or(row.get("commentType"))
        .and_then(Value::as_str)
        == Some("feedback_request");
    let recipients = row
        .pointer("/feedback_request/invitees")
        .or(row.pointer("/feedbackRequest/invitees"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|person| person.get("name")?.as_str())
        .map(|name| name.chars().take(200).collect())
        .collect();
    Some(FeedbackEntry {
        id,
        author: author.chars().take(200).collect(),
        date: date
            .and_then(|date| chrono::DateTime::parse_from_rfc3339(date).ok())
            .map(|date| {
                date.with_timezone(&chrono::Local)
                    .format("%d %b %Y")
                    .to_string()
            })
            .unwrap_or_default(),
        text: row
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .chars()
            .take(100_000)
            .collect(),
        request,
        recipients,
        replies: row
            .get("child_count")
            .or(row.get("childCount"))
            .and_then(number)
            .unwrap_or_default(),
        hidden: row
            .get("hidden")
            .and_then(Value::as_bool)
            .unwrap_or_default(),
    })
}

fn read_error(error: EvidenceError) -> FeedbackError {
    match error {
        EvidenceError::Session => FeedbackError::Session,
        _ => FeedbackError::Read,
    }
}

fn send_error(error: MediaError) -> FeedbackError {
    match error {
        MediaError::Session => FeedbackError::Session,
        MediaError::Unconfirmed => FeedbackError::Unconfirmed,
        _ => FeedbackError::Send,
    }
}
