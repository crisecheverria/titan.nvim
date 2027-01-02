//! The agents Titan can run in claude's place: what each is called, how it
//! is started, signed in to and installed.

use std::path::PathBuf;

/// The agents Titan runs in claude's place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AcpAgent {
    /// Google's Antigravity CLI, `agy acp`.
    Antigravity,
    /// Mistral's Vibe, `vibe-acp`.
    Mistral,
    /// Pi, `pi --mode rpc`: lean, for local models (`pi.rs`).
    Pi,
}

impl AcpAgent {
    pub const ALL: [AcpAgent; 3] = [AcpAgent::Antigravity, AcpAgent::Mistral, AcpAgent::Pi];

    /// Those with a company's own models and sign-in, offered by name: in
    /// Titan's palette (`acp-agents`) and in Benji's chats.
    pub const PROVIDERS: [AcpAgent; 2] = [AcpAgent::Antigravity, AcpAgent::Mistral];

    /// As saved and passed to the bridge.
    pub fn key(self) -> &'static str {
        match self {
            Self::Antigravity => "antigravity",
            Self::Mistral => "mistral",
            Self::Pi => "pi",
        }
    }

    pub fn parse(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.key() == key)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Antigravity => "Antigravity",
            Self::Mistral => "Mistral",
            Self::Pi => "Pi",
        }
    }

    /// The command that serves it on stdio.
    pub fn command(self) -> &'static str {
        match self {
            Self::Antigravity => "agy",
            Self::Mistral => "vibe-acp",
            Self::Pi => "pi",
        }
    }

    /// Its arguments; pi's depend on the session (`pi::arguments`).
    pub fn arguments(self) -> &'static [&'static str] {
        match self {
            Self::Antigravity => &["acp"],
            Self::Mistral => &[],
            Self::Pi => &["--mode", "rpc"],
        }
    }

    /// Where its command is installed, looked for as `claude` is.
    pub fn executable(self) -> Option<PathBuf> {
        crate::executable::find(self.command(), None)
    }

    /// What to run once in a terminal to sign in.
    pub fn sign_in(self) -> &'static str {
        match self {
            Self::Antigravity => "agy",
            Self::Mistral => "vibe --setup",
            Self::Pi => "pi",
        }
    }

    /// Who gets what is said to it.
    pub fn company(self) -> &'static str {
        match self {
            Self::Antigravity => "Google",
            Self::Mistral => "Mistral",
            Self::Pi => "the model Pi is set up with",
        }
    }

    /// How to get it, where it isn't installed.
    pub fn install(self) -> &'static str {
        match self {
            Self::Antigravity => "Get it at antigravity.google, then send your message again.",
            Self::Mistral => "Get Mistral's Vibe CLI at docs.mistral.ai/vibe/code/cli, then send your message again.",
            Self::Pi => "Install it (npm install -g @earendil-works/pi-coding-agent), then send your message again.",
        }
    }

    /// Its own sign-in in the person's browser, among the ways it says it has.
    pub(super) fn browser_sign_in(self) -> Option<&'static str> {
        match self {
            Self::Antigravity => Some("oauth-personal"),
            Self::Mistral => Some("browser-auth"),
            Self::Pi => None,
        }
    }
}
