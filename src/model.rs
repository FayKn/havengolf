use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const MAX_ATTACHMENT: u64 = 10 * 1024 * 1024;
const MAX_WORKSPACE: u64 = 64 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Portfolio {
    pub collections: Vec<Collection>,
    pub evidence: Vec<Evidence>,
    pub goals: Vec<Goal>,
    pub feedback: Vec<Feedback>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub id: Uuid,
    pub title: String,
    pub section: String,
    pub reflection: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    pub id: Uuid,
    pub title: String,
    pub reflection: String,
    pub url: String,
    pub collection: Option<Uuid>,
    pub goals: Vec<Uuid>,
    pub attachment: Option<Attachment>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub name: String,
    pub data: String,
}

impl Attachment {
    pub fn from_file(path: &Path) -> Result<Self> {
        let name = path
            .file_name()
            .context("File name is missing")?
            .to_string_lossy()
            .into_owned();
        Ok(Self {
            name,
            data: STANDARD.encode(read_limited(path, MAX_ATTACHMENT)?),
        })
    }

    pub fn bytes(&self) -> Result<Vec<u8>> {
        let bytes = STANDARD
            .decode(&self.data)
            .context("Invalid attachment data")?;
        ensure!(
            bytes.len() as u64 <= MAX_ATTACHMENT,
            "Attachment exceeds 10 MiB"
        );
        Ok(bytes)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Goal {
    pub id: Uuid,
    pub title: String,
    pub detail: String,
    pub status: Progress,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum Progress {
    #[default]
    Planned,
    Active,
    Demonstrated,
}

impl Progress {
    pub const ALL: [Self; 3] = [Self::Planned, Self::Active, Self::Demonstrated];

    pub fn label(self) -> &'static str {
        match self {
            Self::Planned => "Planned",
            Self::Active => "In progress",
            Self::Demonstrated => "Demonstrated",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Feedback {
    pub id: Uuid,
    pub person: String,
    pub note: String,
    pub evidence: Option<Uuid>,
    pub recorded: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub id: Uuid,
    pub title: String,
    pub created: String,
    pub portfolio: Portfolio,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workspace {
    version: u32,
    pub portfolio: Portfolio,
    pub snapshots: Vec<Snapshot>,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            version: 1,
            portfolio: Portfolio {
                collections: vec![Collection {
                    id: Uuid::new_v4(),
                    title: "Test collectie".into(),
                    section: String::new(),
                    reflection: String::new(),
                }],
                ..Portfolio::default()
            },
            snapshots: Vec::new(),
        }
    }
}

impl Workspace {
    pub fn load(path: &Path) -> Result<Self> {
        let data = read_limited(path, MAX_WORKSPACE)?;
        let workspace: Self = serde_json::from_slice(&data).context("Invalid HavenGolf backup")?;
        workspace.validate()?;
        Ok(workspace)
    }

    fn validate(&self) -> Result<()> {
        ensure!(self.version == 1, "Unsupported backup format version");
        self.portfolio.validate()?;
        unique(self.snapshots.iter().map(|snapshot| snapshot.id))?;
        for snapshot in &self.snapshots {
            required(&snapshot.title)?;
            snapshot.portfolio.validate()?;
        }
        Ok(())
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        self.validate()?;
        let data = serde_json::to_vec(self)?;
        ensure!(
            data.len() as u64 <= MAX_WORKSPACE,
            "Workspace exceeds 64 MiB. Remove an attachment or snapshot before adding more."
        );
        write_atomic(path, &data)
    }
}

impl Portfolio {
    fn validate(&self) -> Result<()> {
        unique(self.collections.iter().map(|item| item.id))?;
        unique(self.evidence.iter().map(|item| item.id))?;
        unique(self.goals.iter().map(|item| item.id))?;
        unique(self.feedback.iter().map(|item| item.id))?;
        for item in &self.collections {
            required(&item.title)?;
        }
        for item in &self.goals {
            required(&item.title)?;
        }
        for item in &self.evidence {
            required(&item.title)?;
            if !item.url.is_empty() {
                web_url(&item.url)?;
            }
            if let Some(attachment) = &item.attachment {
                required(&attachment.name)?;
                ensure!(
                    !attachment.name.contains(['/', '\\', ':', '\0'])
                        && !matches!(attachment.name.as_str(), "." | ".."),
                    "Invalid attachment name"
                );
                attachment.bytes()?;
            }
            ensure!(
                item.collection
                    .is_none_or(|id| self.collections.iter().any(|entry| entry.id == id)),
                "Evidence refers to a missing collection"
            );
            unique(item.goals.iter().copied())?;
            ensure!(
                item.goals
                    .iter()
                    .all(|id| self.goals.iter().any(|entry| entry.id == *id)),
                "Evidence refers to a missing goal"
            );
        }
        for item in &self.feedback {
            required(&item.person)?;
            required(&item.note)?;
            ensure!(
                item.evidence
                    .is_none_or(|id| self.evidence.iter().any(|entry| entry.id == id)),
                "Feedback refers to missing evidence"
            );
        }
        Ok(())
    }

    pub fn remove_collection(&mut self, id: Uuid) {
        self.collections.retain(|entry| entry.id != id);
        for item in &mut self.evidence {
            if item.collection == Some(id) {
                item.collection = None;
            }
        }
    }

    pub fn remove_evidence(&mut self, id: Uuid) {
        self.evidence.retain(|entry| entry.id != id);
        for item in &mut self.feedback {
            if item.evidence == Some(id) {
                item.evidence = None;
            }
        }
    }

    pub fn remove_goal(&mut self, id: Uuid) {
        self.goals.retain(|entry| entry.id != id);
        for item in &mut self.evidence {
            item.goals.retain(|entry| *entry != id);
        }
    }
}

fn required(value: &str) -> Result<()> {
    ensure!(!value.trim().is_empty(), "A required field is blank");
    Ok(())
}

fn unique(ids: impl Iterator<Item = Uuid>) -> Result<()> {
    let mut seen = std::collections::HashSet::new();
    ensure!(
        ids.into_iter().all(|id| seen.insert(id)),
        "Duplicate entry ID in backup"
    );
    Ok(())
}

pub fn web_url(value: &str) -> Result<url::Url> {
    let url = url::Url::parse(value).context("Enter a full HTTPS or HTTP link")?;
    ensure!(
        matches!(url.scheme(), "http" | "https")
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none(),
        "Enter a web link without embedded credentials"
    );
    Ok(url)
}

pub fn read_limited(path: &Path, max: u64) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    fs::File::open(path)?.take(max + 1).read_to_end(&mut data)?;
    ensure!(
        data.len() as u64 <= max,
        "File exceeds {} MiB",
        max / 1024 / 1024
    );
    Ok(data)
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_round_trip_and_relationship_cleanup_preserve_snapshot() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.json");
        let file = dir.path().join("draft.txt");
        fs::write(&file, "draft content")?;
        let mut workspace = Workspace::default();
        let collection = workspace.portfolio.collections[0].id;
        let goal = Uuid::new_v4();
        let evidence = Uuid::new_v4();
        workspace.portfolio.goals.push(Goal {
            id: goal,
            title: "Test a prototype".into(),
            detail: String::new(),
            status: Progress::Active,
        });
        workspace.portfolio.evidence.push(Evidence {
            id: evidence,
            title: "Prototype".into(),
            reflection: "First iteration".into(),
            url: "https://example.org/demo".into(),
            collection: Some(collection),
            goals: vec![goal],
            attachment: Some(Attachment::from_file(&file)?),
        });
        workspace.portfolio.feedback.push(Feedback {
            id: Uuid::new_v4(),
            person: "Test reviewer".into(),
            note: "Explain the design".into(),
            evidence: Some(evidence),
            recorded: "Test date".into(),
        });
        let original = workspace.portfolio.clone();
        workspace.snapshots.push(Snapshot {
            id: Uuid::new_v4(),
            title: "Checkpoint".into(),
            created: "Test date".into(),
            portfolio: original.clone(),
        });
        workspace.save(&path)?;
        let mut restored = Workspace::load(&path)?;
        assert_eq!(restored.portfolio, original);
        restored.portfolio.remove_collection(collection);
        restored.portfolio.remove_goal(goal);
        assert!(restored.portfolio.evidence[0].collection.is_none());
        assert!(restored.portfolio.evidence[0].goals.is_empty());
        restored.portfolio.remove_evidence(evidence);
        assert!(restored.portfolio.feedback[0].evidence.is_none());
        restored.save(&path)?;
        assert_eq!(Workspace::load(&path)?.snapshots[0].portfolio, original);
        Ok(())
    }

    #[test]
    fn invalid_backup_and_non_web_links_are_rejected() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("workspace.json");
        let mut workspace = Workspace::default();
        workspace.portfolio.evidence.push(Evidence {
            id: Uuid::new_v4(),
            title: "Orphaned evidence".into(),
            reflection: String::new(),
            url: String::new(),
            collection: Some(Uuid::new_v4()),
            goals: Vec::new(),
            attachment: None,
        });
        fs::write(&path, serde_json::to_vec(&workspace)?)?;
        assert!(Workspace::load(&path).is_err());
        assert!(web_url("javascript:alert(1)").is_err());
        assert!(web_url("file:///etc/hosts").is_err());
        assert!(web_url("https://name:password@example.org").is_err());
        Ok(())
    }
}
