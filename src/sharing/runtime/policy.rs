use std::collections::HashSet;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareMode {
    Download,
    Seed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyDenial {
    NotOptedIn,
    ReadOnlyDownload,
    NotVerified,
}

impl fmt::Display for PolicyDenial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotOptedIn => write!(f, "item is not opted in for sharing"),
            Self::ReadOnlyDownload => write!(f, "a read-only volume cannot receive a download"),
            Self::NotVerified => write!(f, "item is not complete and verified for seeding"),
        }
    }
}

impl std::error::Error for PolicyDenial {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyDecision {
    Allow(ShareMode),
    Deny(PolicyDenial),
}

#[derive(Debug, Clone, Default)]
pub struct SharingPolicy {
    opted_in: HashSet<String>,
}

impl SharingPolicy {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn opt_in(&mut self, item_id: impl Into<String>) {
        self.opted_in.insert(item_id.into());
    }

    pub fn opt_out(&mut self, item_id: &str) {
        self.opted_in.remove(item_id);
    }

    pub fn is_opted_in(&self, item_id: &str) -> bool {
        self.opted_in.contains(item_id)
    }

    pub fn len(&self) -> usize {
        self.opted_in.len()
    }

    pub fn is_empty(&self) -> bool {
        self.opted_in.is_empty()
    }

    pub fn decide(
        &self,
        item_id: &str,
        mode: ShareMode,
        read_only: bool,
        verified: bool,
    ) -> PolicyDecision {
        if !self.is_opted_in(item_id) {
            return PolicyDecision::Deny(PolicyDenial::NotOptedIn);
        }
        match mode {
            ShareMode::Download if read_only => {
                PolicyDecision::Deny(PolicyDenial::ReadOnlyDownload)
            }
            ShareMode::Seed if !verified => PolicyDecision::Deny(PolicyDenial::NotVerified),
            _ => PolicyDecision::Allow(mode),
        }
    }
}
