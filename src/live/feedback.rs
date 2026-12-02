use anyhow::{Context, Result};
use uuid::Uuid;

use super::{Connection, Event};

#[derive(Clone, PartialEq, Eq)]
pub enum FeedbackTarget {
    Collection(String),
    Evidence(String),
}

pub enum FeedbackCommand {
    Read,
    Replies(String),
    Recipients,
    Send { people: Vec<u64>, question: String },
}

pub struct FeedbackEntry {
    pub id: String,
    pub author: String,
    pub date: String,
    pub text: String,
    pub request: bool,
    pub recipients: Vec<String>,
    pub replies: u64,
    pub hidden: bool,
}

pub enum FeedbackResult {
    Entries(Vec<FeedbackEntry>),
    Recipients(Vec<(u64, String)>),
    Sent,
}

#[derive(Clone, Copy)]
pub enum FeedbackError {
    Session,
    Read,
    Send,
    Unconfirmed,
}

impl FeedbackError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Session => "Sign in to Portflow again to continue.",
            Self::Read => "Portflow couldn’t load this feedback.",
            Self::Send => "Portflow didn’t accept the feedback request.",
            Self::Unconfirmed => {
                "Portflow didn’t confirm the request. Check the feedback before sending again."
            }
        }
    }
}

impl Connection {
    pub fn feedback_available(&self) -> bool {
        self.connected() && self.native_session.is_some()
    }

    pub fn load_feedback(
        &mut self,
        target: FeedbackTarget,
        command: FeedbackCommand,
    ) -> Result<Uuid> {
        let session = self
            .native_session
            .clone()
            .context("Connect directly to Portflow first")?;
        let portfolio = self
            .portfolio
            .id
            .clone()
            .context("Open your Portflow portfolio first")?;
        let bridge = self.bridge.as_ref().context("Connect to Portflow first")?;
        let ticket = Uuid::new_v4();
        bridge.run_native(move |cancelled| Event::Feedback {
            ticket,
            result: session.feedback(&portfolio, target, command, cancelled),
        })?;
        self.feedback_ticket = Some(ticket);
        self.feedback = None;
        Ok(ticket)
    }
}
