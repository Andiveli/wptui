use std::time::{Duration, Instant};

const CONFIRMATION_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ConnectionFeedback {
    Connecting { deadline: Instant },
    Connected,
    Offline,
    RelinkRequired,
}

impl ConnectionFeedback {
    pub(crate) fn connecting(now: Instant) -> Self {
        Self::Connecting {
            deadline: now + CONFIRMATION_TIMEOUT,
        }
    }

    pub(crate) fn deadline(self) -> Option<Instant> {
        match self {
            Self::Connecting { deadline } => Some(deadline),
            _ => None,
        }
    }

    pub(crate) fn expire(&mut self, now: Instant) -> bool {
        if self.deadline().is_some_and(|deadline| now >= deadline) {
            *self = Self::Offline;
            true
        } else {
            false
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Connecting { .. } => "WhatsApp: Connecting…",
            Self::Connected => "WhatsApp: Connected",
            Self::Offline => "WhatsApp: Offline · showing local history",
            Self::RelinkRequired => "WhatsApp: Session ended · restart to link again",
        }
    }
}
