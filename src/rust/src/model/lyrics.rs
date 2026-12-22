//! Lyrics payloads and provider selection types crossing the bridge.

/// A word inside a word-synced (karaoke) lyric line.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LyricsWordDto {
    /// The word text as it should be highlighted.
    pub text: String,
    /// Start of the word on the track timeline, in milliseconds.
    pub start_ms: i64,
    /// End of the word on the track timeline, in milliseconds.
    pub end_ms: i64,
}

/// One line of lyrics with optional word-level timing.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LyricsLineDto {
    /// Start of the line on the track timeline, in milliseconds.
    pub start_ms: i64,
    /// Line text.
    pub text: String,
    /// Word timing; empty for line-synced sources.
    pub words: Vec<LyricsWordDto>,
}

/// One item of the pre-built lyric timeline: a line or a pause/timer.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LyricItemDto {
    /// Start of the item on the track timeline, in milliseconds.
    pub time_ms: i64,
    /// How long the item stays current: the text of a line, or a pause.
    pub duration_ms: i64,
    /// `None` means a pause/timer between lines, not a lyric line.
    pub line: Option<LyricsLineDto>,
}

/// Lyrics result together with the source that provided them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LyricsResultDto {
    /// Ready-to-render timeline sorted by start time.
    pub timeline: Vec<LyricItemDto>,
    /// Human-readable provider name shown in the UI.
    pub provider_name: String,
}

/// Selectable lyrics provider. Yandex Music is the always-on primary source
/// and is intentionally not user-toggleable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum LyricsProviderId {
    BetterLyrics,
    LrcLib,
    LrcMux,
    Yandex,
}

impl LyricsProviderId {
    /// All providers in the order they are queried (word-sync-capable first).
    pub(crate) const ALL: [LyricsProviderId; 4] = [
        LyricsProviderId::BetterLyrics,
        LyricsProviderId::LrcMux,
        LyricsProviderId::Yandex,
        LyricsProviderId::LrcLib,
    ];

    /// Stable key used in the persisted provider-enabled map.
    pub(crate) fn key(&self) -> &'static str {
        match self {
            Self::Yandex => "yandex",
            Self::LrcLib => "lrclib",
            Self::LrcMux => "lrcmux",
            Self::BetterLyrics => "betterlyrics",
        }
    }

    /// Name shown to the user in provider lists and notifications.
    pub(crate) fn display_name(&self) -> &'static str {
        match self {
            Self::Yandex => "Яндекс Музыка",
            Self::LrcLib => "LrcLib",
            Self::LrcMux => "LrcMux",
            Self::BetterLyrics => "BetterLyrics",
        }
    }

    /// Parses the stable persisted key back into a provider (tests).
    #[cfg(test)]
    pub(crate) fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.key() == key)
    }

    /// Whether the provider can return word-level (karaoke) timing.
    pub(crate) fn supports_word_sync(&self) -> bool {
        matches!(self, Self::BetterLyrics | Self::LrcMux | Self::LrcLib)
    }
}

/// One toggleable provider row in the lyrics settings dialog.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LyricsProviderSettingDto {
    /// Which provider this row controls.
    pub id: LyricsProviderId,
    /// Display name of the provider.
    pub name: String,
    /// Whether the provider participates in lookups (Yandex is always on and
    /// is not listed here).
    pub enabled: bool,
}
