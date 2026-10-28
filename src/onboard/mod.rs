//! Onboarding: the sources an agent may read to draft notes about the owner and a project.

pub mod redact;
pub mod sources;

pub use redact::redact;
pub use sources::{collect, Item, Source, SourceKind};

use crate::interview;
use anyhow::Result;

/// What an onboarding run is about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Scope {
    Me,
    Project(String),
    Review,
}

impl Scope {
    /// `me` and `review` are reserved; any other name is a project name.
    pub fn parse(s: &str) -> Result<Scope> {
        match s {
            "me" => Ok(Scope::Me),
            "review" => Ok(Scope::Review),
            p => {
                interview::check_project(p)?;
                Ok(Scope::Project(p.to_string()))
            }
        }
    }
}
