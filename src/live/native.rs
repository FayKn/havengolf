use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::Read,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use reqwest::{
    blocking::Client,
    header::{AUTHORIZATION, HeaderMap, HeaderValue, LINK},
};
use serde_json::Value;
use url::Url;

mod feedback;
mod file_actions;
use super::{EvidenceError, EvidenceList, EvidenceRequest, PortflowRecord};
pub(super) use file_actions::render_pdf;

#[derive(Clone)]
pub(super) struct Session {
    origin: Url,
    headers: HeaderMap,
}

pub(super) fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 80
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

impl Session {
    pub(super) fn host(&self) -> &str {
        self.origin.host_str().unwrap_or_default()
    }
    pub fn new(origin: &str, authorization: &str, csrf: Option<&str>) -> Option<Self> {
        if !matches!(
            origin,
            "https://portfolio.drieam.app" | "https://app.portflow.app"
        ) || authorization.len() > 8192
            || !authorization.strip_prefix("Bearer ").is_some_and(|token| {
                !token.is_empty() && token.bytes().all(|byte| byte.is_ascii_graphic())
            })
        {
            return None;
        }
        let mut headers = HeaderMap::new();
        let mut credential = HeaderValue::from_str(authorization).ok()?;
        credential.set_sensitive(true);
        headers.insert(AUTHORIZATION, credential);
        if let Some(csrf) = csrf.filter(|value| value.len() <= 4096) {
            let mut value = HeaderValue::from_str(csrf).ok()?;
            value.set_sensitive(true);
            headers.insert("x-csrf-token", value);
        }
        Some(Self {
            origin: Url::parse(origin).ok()?,
            headers,
        })
    }

    pub fn same_credentials(&self, other: &Self) -> bool {
        self.origin == other.origin && self.headers == other.headers
    }

    fn client() -> Result<Client, EvidenceError> {
        Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(8))
            .build()
            .map_err(|_| EvidenceError::Request)
    }

    fn get(&self, client: &Client, url: Url) -> Result<(Value, Option<String>), EvidenceError> {
        let response = client
            .get(url)
            .headers(self.headers.clone())
            .header("accept", "application/json")
            .send()
            .map_err(|_| EvidenceError::Request)?;
        if response.status().as_u16() == 401 || response.status().is_redirection() {
            return Err(EvidenceError::Session);
        }
        if !response.status().is_success() {
            return Err(EvidenceError::Request);
        }
        let link = response
            .headers()
            .get(LINK)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let mut bytes = Vec::new();
        response
            .take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| EvidenceError::Request)?;
        if bytes.len() > 4 * 1024 * 1024 {
            return Err(EvidenceError::Format);
        }
        let body = serde_json::from_slice(&bytes).map_err(|_| EvidenceError::Format)?;
        Ok((body, link))
    }

    pub fn verify(&self) -> Result<(), EvidenceError> {
        let url = self
            .origin
            .join("/api/v1/users/current")
            .map_err(|_| EvidenceError::Request)?;
        let (body, _) = self.get(&Self::client()?, url)?;
        let user = body
            .pointer("/data/user")
            .or(body.pointer("/data/attributes"))
            .or(body.get("user"))
            .or(body.get("data"))
            .unwrap_or(&body);
        if [
            "name",
            "fullName",
            "full_name",
            "firstName",
            "first_name",
            "lastName",
            "last_name",
            "id",
        ]
        .iter()
        .any(|key| user.get(key).is_some_and(|value| !value.is_null()))
        {
            Ok(())
        } else {
            Err(EvidenceError::Format)
        }
    }

    pub fn evidence(
        &self,
        request: &EvidenceRequest,
        cancelled: &AtomicBool,
    ) -> Result<EvidenceList, EvidenceError> {
        if !identifier(&request.portfolio_id) || !identifier(&request.collection_id) {
            return Err(EvidenceError::Request);
        }
        let client = Self::client()?;
        let path = format!(
            "/api/v1/portfolios/{}/collections/{}/evidence",
            request.portfolio_id, request.collection_id
        );
        let mut url = self
            .origin
            .join(&path)
            .map_err(|_| EvidenceError::Request)?;
        url.set_query(Some("page=1"));
        let mut visited = HashSet::new();
        let mut entries = Vec::new();
        let mut positions = HashMap::new();
        let mut partial = false;
        for page in 1..=24 {
            if cancelled.load(Ordering::Relaxed) {
                return Err(EvidenceError::Request);
            }
            if !visited.insert(url.clone()) {
                break;
            }
            let (body, link) = match self.get(&client, url.clone()) {
                Ok(result) => result,
                Err(error) if entries.is_empty() || matches!(error, EvidenceError::Session) => {
                    return Err(error);
                }
                Err(_) => break,
            };
            let Some(list) = evidence_records(&body) else {
                if entries.is_empty() {
                    return Err(EvidenceError::Format);
                }
                break;
            };
            partial |= list.partial;
            for entry in list.entries {
                let position = positions.entry(entry.id.clone()).or_insert(entries.len());
                if *position == entries.len() {
                    entries.push(entry);
                } else {
                    entries[*position] = entry;
                }
                if entries.len() >= 1000 {
                    return Ok(EvidenceList {
                        entries,
                        partial: true,
                    });
                }
            }
            let Some(next) = next_page(&url, &body, link.as_deref(), page) else {
                return Ok(EvidenceList { entries, partial });
            };
            url = next;
        }
        Ok(EvidenceList {
            entries,
            partial: true,
        })
    }
}

fn next_page(current: &Url, body: &Value, header: Option<&str>, page: u64) -> Option<Url> {
    let pagination = [
        "/meta/pagination",
        "/pagination",
        "/data/pagination",
        "/meta",
        "/data/meta",
    ]
    .into_iter()
    .find_map(|path| body.pointer(path))
    .unwrap_or(body);
    let next = header
        .and_then(|header| {
            header.split(',').find_map(|item| {
                let (url, params) = item.trim().strip_prefix('<')?.split_once('>')?;
                params
                    .split(';')
                    .any(|param| matches!(param.trim(), "rel=next" | "rel=\"next\""))
                    .then_some(url)
            })
        })
        .or_else(|| {
            [
                body.pointer("/links/next"),
                body.pointer("/data/links/next"),
                pagination.get("next_page_url"),
                pagination.get("nextPageUrl"),
            ]
            .into_iter()
            .flatten()
            .find_map(Value::as_str)
        });
    let number = |value: &Value| value.as_u64().or_else(|| value.as_str()?.parse().ok());
    if let Some(link) = next.filter(|link| !link.is_empty() && link.parse::<u64>().is_err()) {
        let url = current.join(link).ok()?;
        return (url.origin() == current.origin()
            && url.path() == current.path()
            && url.username().is_empty()
            && url.password().is_none())
        .then_some(url);
    }
    let next = ["next_page", "nextPage"]
        .into_iter()
        .filter_map(|key| pagination.get(key))
        .find_map(number)
        .or_else(|| next?.parse().ok())
        .filter(|next| *next > page);
    let has_more = [
        "total_pages",
        "totalPages",
        "last_page",
        "lastPage",
        "page_count",
        "pageCount",
    ]
    .into_iter()
    .filter_map(|key| pagination.get(key))
    .find_map(number)
    .is_some_and(|last| last > page)
        || ["has_more", "hasNextPage"]
            .into_iter()
            .any(|key| pagination.get(key).and_then(Value::as_bool) == Some(true));
    if next.is_none() && !has_more {
        return None;
    }
    let mut url = current.clone();
    url.set_query(Some(&format!("page={}", next.unwrap_or(page + 1))));
    Some(url)
}

fn evidence_records(body: &Value) -> Option<EvidenceList> {
    let mut queue = VecDeque::from([body]);
    let mut best: Option<EvidenceList> = None;
    for _ in 0..36 {
        let Some(value) = queue.pop_front() else {
            break;
        };
        if let Some(rows) = value.as_array() {
            let entries: Vec<_> = rows.iter().filter_map(evidence_record).collect();
            if (!entries.is_empty() || rows.is_empty())
                && best
                    .as_ref()
                    .is_none_or(|old| entries.len() > old.entries.len())
            {
                best = Some(EvidenceList {
                    partial: entries.len() != rows.len(),
                    entries,
                });
            }
        } else if value.is_object() {
            for key in [
                "evidence",
                "evidences",
                "collectionEvidence",
                "collection_evidence",
                "evidenceItems",
                "evidence_items",
                "data",
                "items",
                "results",
                "records",
                "entries",
                "nodes",
                "content",
                "edges",
            ] {
                if let Some(child) = value.get(key) {
                    queue.push_back(child);
                }
            }
        }
    }
    best
}

fn evidence_record(row: &Value) -> Option<PortflowRecord> {
    let row = row.get("node").unwrap_or(row);
    let source = ["evidence", "evidenceItem", "evidence_item"]
        .into_iter()
        .find_map(|key| row.get(key))
        .unwrap_or(row);
    let attrs = source.get("attributes").unwrap_or(source);
    let version = [
        "latestVersion",
        "latest_version",
        "currentVersion",
        "current_version",
        "evidenceVersion",
        "evidence_version",
    ]
    .into_iter()
    .find_map(|key| attrs.get(key))
    .or(row.get("evidenceVersion"))
    .or(attrs.pointer("/versions/0"))
    .unwrap_or(&Value::Null);
    let id = [
        source.get("evidenceId"),
        source.get("evidence_id"),
        attrs.get("evidenceId"),
        attrs.get("evidence_id"),
        source.get("id"),
        source.get("uuid"),
        row.get("evidenceId"),
        row.get("evidence_id"),
    ]
    .into_iter()
    .flatten()
    .find_map(|value| {
        value
            .as_str()
            .map(str::to_owned)
            .or_else(|| value.as_u64().map(|id| id.to_string()))
    })?;
    if !identifier(&id) {
        return None;
    }
    let title: String = [
        attrs.get("title"),
        attrs.get("name"),
        attrs.get("displayName"),
        attrs.get("display_name"),
        version.get("title"),
        version.get("name"),
        row.get("title"),
        row.get("name"),
    ]
    .into_iter()
    .flatten()
    .filter_map(Value::as_str)
    .map(str::trim)
    .find(|title| !title.is_empty())?
    .chars()
    .take(200)
    .collect();
    let format = [
        attrs.get("evidenceType"),
        attrs.get("evidence_type"),
        attrs.get("type"),
        version.get("type"),
    ]
    .into_iter()
    .flatten()
    .find_map(Value::as_str)
    .unwrap_or_default()
    .trim()
    .chars()
    .take(55)
    .collect();
    let goals = ["goals", "linkedGoals", "linked_goals"]
        .into_iter()
        .find_map(|key| {
            attrs
                .get(key)
                .and_then(Value::as_array)
                .or_else(|| version.get(key)?.as_array())
        })
        .and_then(|goals| {
            goals
                .iter()
                .map(|goal| {
                    let goal = goal.get("goal").unwrap_or(goal);
                    let name = goal
                        .as_str()
                        .or_else(|| goal.get("name").or(goal.get("title"))?.as_str())?;
                    Some(name.chars().take(200).collect())
                })
                .collect()
        });
    let latest_version_at = [
        attrs.get("latest_version_created_at"),
        attrs.get("latestVersionCreatedAt"),
        row.get("latest_version_created_at"),
        row.get("latestVersionCreatedAt"),
        version.get("created_at"),
        version.get("createdAt"),
    ]
    .into_iter()
    .flatten()
    .filter_map(Value::as_str)
    .find_map(|date| chrono::DateTime::parse_from_rfc3339(date).ok())
    .map(|date| date.timestamp());
    Some(PortflowRecord {
        id,
        title,
        format,
        goals,
        latest_version_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_latest_version_dates_and_ignores_evidence_creation_date() {
        let row = json!({"evidence": {"id": 31, "name": "Fixture", "latest_version_created_at": "2026-12-01T22:00:00+01:00",
            "latest_version": {"created_at": "2026-10-01T10:00:00Z"}}});
        let expected = chrono::DateTime::parse_from_rfc3339("2026-12-01T21:00:00Z")
            .unwrap()
            .timestamp();
        assert_eq!(
            evidence_record(&row).unwrap().latest_version_at,
            Some(expected)
        );
        let old = json!({"evidence": {"id": 31, "name": "Fixture", "created_at": "2026-01-01T10:00:00Z"}});
        assert_eq!(evidence_record(&old).unwrap().latest_version_at, None);
    }

    #[test]
    fn pagination_keeps_the_credential_on_the_current_collection() {
        let current = Url::parse(
            "https://portfolio.drieam.app/api/v1/portfolios/p1/collections/c1/evidence?page=1",
        )
        .unwrap();
        let body = json!({});
        for location in [
            "https://example.com/api/v1/portfolios/p1/collections/c1/evidence?page=2",
            "https://portfolio.drieam.app/api/v1/portfolios/p1/collections/c2/evidence?page=2",
            "http://portfolio.drieam.app/api/v1/portfolios/p1/collections/c1/evidence?page=2",
        ] {
            let header = format!("<{location}>; rel=\"next\"");
            assert!(next_page(&current, &body, Some(&header), 1).is_none());
        }
        let next = next_page(&current, &body, Some("<?page=2>; rel=\"next\""), 1).unwrap();
        assert_eq!(next.path(), current.path());
        assert_eq!(next.query(), Some("page=2"));
    }
}
