//! The presentation enums a setting can hold: panel positions, fonts,
//! provider kinds, size units, window size and the icon variant.
//!
//! Split out of `ui/settings/mod.rs`, which had grown to 2,150 lines holding
//! three unrelated things: the presentation enums, `AppSettings` itself, and
//! generic dialog chrome used by around seventy dialogs that have nothing to
//! do with settings. Code moved unchanged.

use serde::{Deserialize, Serialize};

/// What Ctrl+R and the tab menu's Refresh do with a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RefreshBehaviour {
    /// Ask each time: this tab or a new one.
    #[default]
    Ask,
    /// Read the source again into the same tab.
    InPlace,
    /// Leave the tab alone and open a fresh copy beside it.
    NewTab,
}

impl RefreshBehaviour {
    pub const ALL: [Self; 3] = [Self::Ask, Self::InPlace, Self::NewTab];

    /// i18n key of the Settings label.
    pub fn label_key(self) -> &'static str {
        match self {
            Self::Ask => "refresh.setting_ask",
            Self::InPlace => "refresh.setting_in_place",
            Self::NewTab => "refresh.setting_new_tab",
        }
    }
}

/// Which click adds a caret in the Raw, Markdown and SQL editors
/// (`view_modes::multi_cursor`). Ctrl is for desktops where Alt+click moves
/// the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum CaretClick {
    #[default]
    Alt,
    Ctrl,
    Off,
}

impl CaretClick {
    pub const ALL: [Self; 3] = [Self::Alt, Self::Ctrl, Self::Off];

    /// i18n key of the Settings label.
    pub fn label_key(self) -> &'static str {
        match self {
            Self::Alt => "settings.caret_click_alt",
            Self::Ctrl => "settings.caret_click_ctrl",
            Self::Off => "settings.caret_click_off",
        }
    }
}

/// Where a save keeps the version of a file it replaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum VersionsPlace {
    /// `<config dir>/versions`, out of sight.
    #[default]
    Octa,
    /// `AppSettings::versions_dir`, one folder for every file.
    Folder,
    /// A `.octa-versions` folder beside each file.
    Subfolder,
    /// Right beside each file, `sales.<stamp>.csv` next to `sales.csv`.
    Beside,
}

impl VersionsPlace {
    pub const ALL: [Self; 4] = [Self::Octa, Self::Folder, Self::Subfolder, Self::Beside];

    /// i18n key of the Settings label.
    pub fn label_key(self) -> &'static str {
        match self {
            Self::Octa => "settings.versions_place_octa",
            Self::Folder => "settings.versions_place_folder",
            Self::Subfolder => "settings.versions_place_subfolder",
            Self::Beside => "settings.versions_place_beside",
        }
    }
}

/// Layout for Jupyter notebook output cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum NotebookOutputLayout {
    /// Output shown beside the source cell (side by side).
    Beside,
    /// Output shown beneath the source cell (like Jupyter).
    #[default]
    Beneath,
}

impl NotebookOutputLayout {
    pub fn label(self) -> &'static str {
        match self {
            Self::Beside => "Beside",
            Self::Beneath => "Beneath",
        }
    }

    pub fn label_t(self) -> String {
        crate::i18n::t(match self {
            Self::Beside => "enum.nb_beside",
            Self::Beneath => "enum.nb_beneath",
        })
    }
}

/// Where to dock the directory tree sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DirectoryTreePosition {
    /// Docked to the left of the main area.
    #[default]
    Left,
    /// Docked to the right of the main area.
    Right,
    /// Docked above the main area (full width).
    Top,
    /// Docked below the main area (full width).
    Bottom,
}

impl DirectoryTreePosition {
    pub const ALL: &[DirectoryTreePosition] = &[Self::Left, Self::Right, Self::Top, Self::Bottom];

    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Top => "Top",
            Self::Bottom => "Bottom",
        }
    }

    pub fn label_t(self) -> String {
        crate::i18n::t(match self {
            Self::Left => "enum.pos_left",
            Self::Right => "enum.pos_right",
            Self::Top => "enum.pos_top",
            Self::Bottom => "enum.pos_bottom",
        })
    }
}

/// Where to dock the SQL editor/result panel relative to the table view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SqlPanelPosition {
    /// Below the table (full width).
    #[default]
    Bottom,
    /// Above the table (full width).
    Top,
    /// To the left of the table (full height).
    Left,
    /// To the right of the table (full height).
    Right,
}

impl SqlPanelPosition {
    pub const ALL: &[SqlPanelPosition] = &[Self::Bottom, Self::Top, Self::Left, Self::Right];

    pub fn label(self) -> &'static str {
        match self {
            Self::Bottom => "Bottom",
            Self::Top => "Top",
            Self::Left => "Left",
            Self::Right => "Right",
        }
    }

    pub fn label_t(self) -> String {
        crate::i18n::t(match self {
            Self::Bottom => "enum.pos_bottom",
            Self::Top => "enum.pos_top",
            Self::Left => "enum.pos_left",
            Self::Right => "enum.pos_right",
        })
    }
}

/// Which LLM provider the in-GUI chat panel talks to. One wire dialect per
/// variant; `OpenAiCompatible` reuses the OpenAI dialect against a
/// user-supplied `base_url` (Ollama / OpenRouter / Groq / LM Studio / ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ChatProviderKind {
    /// Anthropic Messages API (Claude).
    #[default]
    Anthropic,
    /// OpenAI Chat Completions API.
    OpenAi,
    /// Any OpenAI-compatible endpoint reached via a configurable base URL.
    OpenAiCompatible,
    /// Google Gemini generateContent API.
    Gemini,
    /// xAI (Grok). Like the six below it speaks the OpenAI dialect at a fixed
    /// address ([`Self::api_address`]); what differs from vendor to vendor is
    /// in `providers/<vendor>.rs`.
    XAi,
    /// Mistral's API.
    Mistral,
    /// DeepSeek's API.
    DeepSeek,
    /// OpenRouter, a gateway to many vendors' models.
    OpenRouter,
    /// Groq, fast hosting of open models.
    Groq,
    /// Moonshot AI (Kimi).
    Moonshot,
    /// Z.ai (GLM).
    ZAi,
    /// Local Ollama server. Speaks the OpenAI dialect at `/v1`; Octa can
    /// start it in the background and list the models installed locally.
    Ollama,
    /// The user's own GitHub Copilot CLI, started as a child process. Runs on
    /// the Copilot plan the user signed that program in with; Octa holds no
    /// token. Tools are asked for in the text of the answer and run by Octa
    /// (`providers/cli.rs`).
    CopilotCli,
    /// The user's own Codex CLI, started as a child process. Runs on the
    /// ChatGPT plan the user signed that program in with.
    CodexCli,
    /// The user's own Claude Code CLI, started as a child process. Runs on
    /// the Claude plan the user signed that program in with.
    ClaudeCli,
}

impl ChatProviderKind {
    pub const ALL: &[ChatProviderKind] = &[
        Self::Ollama,
        Self::Anthropic,
        Self::OpenAi,
        Self::OpenAiCompatible,
        Self::Gemini,
        Self::XAi,
        Self::Mistral,
        Self::DeepSeek,
        Self::OpenRouter,
        Self::Groq,
        Self::Moonshot,
        Self::ZAi,
        Self::ClaudeCli,
        Self::CopilotCli,
        Self::CodexCli,
    ];

    /// Stable identifier used as the key in `chat_models` / `chat_api_keys`
    /// and in the keyring entry name. Never change these (they are persisted).
    pub fn id(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAi => "openai",
            Self::OpenAiCompatible => "openai_compat",
            Self::Gemini => "gemini",
            Self::XAi => "xai",
            Self::Mistral => "mistral",
            Self::DeepSeek => "deepseek",
            Self::OpenRouter => "openrouter",
            Self::Groq => "groq",
            Self::Moonshot => "moonshot",
            Self::ZAi => "zai",
            Self::Ollama => "ollama",
            Self::CopilotCli => "copilot_cli",
            Self::CodexCli => "codex_cli",
            Self::ClaudeCli => "claude_cli",
        }
    }

    /// Human-readable label for the provider picker.
    pub fn label(self) -> &'static str {
        match self {
            Self::Anthropic => "Anthropic (Claude)",
            Self::OpenAi => "OpenAI",
            Self::OpenAiCompatible => "OpenAI-compatible",
            Self::Gemini => "Google Gemini",
            Self::XAi => "xAI (Grok)",
            Self::Mistral => "Mistral",
            Self::DeepSeek => "DeepSeek",
            Self::OpenRouter => "OpenRouter",
            Self::Groq => "Groq",
            Self::Moonshot => "Moonshot AI (Kimi)",
            Self::ZAi => "Z.ai (GLM)",
            Self::Ollama => "Ollama (local)",
            Self::CopilotCli => "GitHub Copilot (subscription)",
            Self::CodexCli => "ChatGPT via Codex (subscription)",
            Self::ClaudeCli => "Anthropic (subscription)",
        }
    }

    /// The name shown in the GUI, in the user's language. [`Self::label`]
    /// stays English: it names a new profile, which is saved.
    pub fn display_name(self) -> String {
        let key = match self {
            Self::OpenAiCompatible => "gui.provider_openai_compat",
            Self::Ollama => "gui.provider_ollama",
            Self::CopilotCli => "gui.provider_copilot",
            Self::CodexCli => "gui.provider_codex",
            Self::ClaudeCli => "gui.provider_claude_sub",
            // Brand names, the same in every language.
            Self::Anthropic
            | Self::OpenAi
            | Self::Gemini
            | Self::XAi
            | Self::Mistral
            | Self::DeepSeek
            | Self::OpenRouter
            | Self::Groq
            | Self::Moonshot
            | Self::ZAi => return self.label().to_string(),
        };
        crate::i18n::t(key)
    }

    /// The environment variable consulted first for this provider's key.
    pub fn env_var(self) -> &'static str {
        match self {
            Self::Anthropic => "ANTHROPIC_API_KEY",
            Self::OpenAi => "OPENAI_API_KEY",
            Self::OpenAiCompatible => "OCTA_OPENAI_COMPAT_API_KEY",
            Self::Gemini => "GEMINI_API_KEY",
            Self::XAi => "XAI_API_KEY",
            Self::Mistral => "MISTRAL_API_KEY",
            Self::DeepSeek => "DEEPSEEK_API_KEY",
            Self::OpenRouter => "OPENROUTER_API_KEY",
            Self::Groq => "GROQ_API_KEY",
            Self::Moonshot => "MOONSHOT_API_KEY",
            Self::ZAi => "ZAI_API_KEY",
            Self::Ollama => "OLLAMA_API_KEY",
            // Never read: these run on the program's own sign-in.
            Self::CopilotCli => "OCTA_COPILOT_CLI_API_KEY",
            Self::CodexCli => "OCTA_CODEX_CLI_API_KEY",
            Self::ClaudeCli => "OCTA_CLAUDE_CLI_API_KEY",
        }
    }

    /// Whether this provider needs an API key. Ollama runs locally and does
    /// not, so the panel treats it as always ready.
    pub fn needs_api_key(self) -> bool {
        !matches!(self, Self::Ollama) && self.cli_program().is_none()
    }

    /// Where the API of a vendor that speaks the OpenAI dialect is, or `None`
    /// for every other kind. A profile may name another address (a vendor's
    /// EU endpoint, say); the global OpenAI-compatible URL never applies.
    pub fn api_address(self) -> Option<&'static str> {
        match self {
            Self::XAi => Some("https://api.x.ai/v1"),
            Self::Mistral => Some("https://api.mistral.ai/v1"),
            Self::DeepSeek => Some("https://api.deepseek.com"),
            Self::OpenRouter => Some("https://openrouter.ai/api/v1"),
            Self::Groq => Some("https://api.groq.com/openai/v1"),
            Self::Moonshot => Some("https://api.moonshot.ai/v1"),
            Self::ZAi => Some("https://api.z.ai/api/paas/v4"),
            _ => None,
        }
    }

    /// The program this kind starts instead of calling an API, or `None` for
    /// the kinds that speak HTTP. Such a kind runs on the plan the user
    /// signed that program in with and holds no key: Octa sends it one
    /// prompt per round and reads the answer.
    pub fn cli_program(self) -> Option<&'static str> {
        match self {
            Self::CopilotCli => Some("copilot"),
            Self::CodexCli => Some("codex"),
            Self::ClaudeCli => Some("claude"),
            _ => None,
        }
    }

    /// Where a user takes a complaint about generated content. Octa neither
    /// hosts nor trains a model, so content concerns belong with whoever
    /// serves it. `None` means there is no fixed page to link: Ollama runs on
    /// this machine and OpenAI-compatible is whatever URL the user typed, so
    /// the dialog names those instead. Reporting Octa itself is a separate
    /// button that is always present.
    ///
    /// Prefer a provider's dedicated reporting page over its general help
    /// centre. Where a site localises by visitor, link the locale-neutral
    /// path: Octa ships 35 languages, so a baked-in language segment would be
    /// wrong for 34 of them (openai.com resolves the locale itself). Anthropic
    /// keeps the `/en/` segment because that help centre is English-only and
    /// 301s the bare path there anyway, so dropping it only adds a hop.
    pub fn report_url(self) -> Option<&'static str> {
        match self {
            Self::Anthropic | Self::ClaudeCli => Some(
                "https://support.claude.com/en/articles/\
                 7996906-reporting-blocking-and-removing-content-from-claude",
            ),
            Self::OpenAi | Self::CodexCli => Some("https://openai.com/form/report-content/"),
            Self::CopilotCli => Some("https://support.github.com/"),
            Self::Gemini => Some("https://support.google.com/gemini/"),
            Self::XAi => Some("https://x.ai/legal/acceptable-use-policy"),
            Self::Mistral => Some("https://help.mistral.ai/"),
            // Its contact section; DeepSeek has no page of its own for this.
            Self::DeepSeek => {
                Some("https://cdn.deepseek.com/policies/en-US/deepseek-terms-of-use.html")
            }
            Self::OpenRouter => Some("https://openrouter.ai/support"),
            Self::Groq => Some("https://groq.com/contact"),
            Self::Moonshot => Some("https://www.kimi.ai/help/others/contact-support"),
            // Its section on reporting generated content.
            Self::ZAi => Some("https://docs.z.ai/legal-agreement/terms-of-use"),
            Self::OpenAiCompatible | Self::Ollama => None,
        }
    }

    /// A sensible default model when the user has not picked one yet. Cheap
    /// models on purpose: a first chat should not surprise anyone on cost,
    /// and the dropdown makes the bigger models one click away.
    pub fn default_model(self) -> &'static str {
        match self {
            Self::Anthropic => "claude-haiku-5-5",
            Self::OpenAi => "gpt-6.1-terra",
            Self::OpenAiCompatible => "deepseek/deepseek-v4-flash",
            // The price of 3.8 Flash from 2027-01-01 on, and free tier too.
            Self::Gemini => "gemini-helium",
            Self::XAi => "grok-4.7",
            Self::Mistral => "mistral-small-2603",
            Self::DeepSeek => "deepseek-flash",
            Self::OpenRouter => "deepseek/deepseek-v4-flash",
            Self::Groq => "openai/gpt-oss-20b",
            Self::Moonshot => "kimi-k3",
            Self::ZAi => "glm-5.3-flash",
            Self::Ollama => "llama3.2",
            // Empty: the program uses the model its own settings name.
            Self::CopilotCli | Self::CodexCli | Self::ClaudeCli => "",
        }
    }

    /// A short list of common / recent model names offered as quick picks in
    /// the model dropdown. Not exhaustive and model names change often, so the
    /// picker always keeps a free-text field for typing the exact current
    /// model. Ollama is dynamic (its list comes from `/api/tags`), so it
    /// returns an empty list.
    ///
    /// **Every list is ordered newest release first** (Anthropic's by family,
    /// see its arm), so the model most
    /// people want is the first thing the dropdown offers and the list reads
    /// as a timeline rather than a pile. This order IS the contract: a user's
    /// `models.toml` is rewritten to match it on load
    /// (`chat_models::merge_and_order_presets`), so a model added here later
    /// goes to the top of an existing install's list too, rather than being
    /// appended under the models it replaces. Put new entries in the right
    /// place rather than at the end. (Names the user typed, which Octa cannot
    /// date, sit above this whole block - see that function.) A model taken
    /// out of a list goes into [`Self::retired_models`].
    pub fn preset_models(self) -> &'static [&'static str] {
        match self {
            // By family, largest first (Fable, Opus, Sonnet, Haiku), and
            // inside a family the newest version first (the user's call,
            // 2026-11-11). By version number the list jumped 5.2, 5.5, 5.1,
            // 5, because Fable counts its own versions; by release day Haiku
            // 5.5 led and the lines zig-zagged. Mythos 5.2 is for approved
            // organisations only and can be typed by hand. Opus 4.7 is still
            // active; 4.6, 4.5 and Sonnet 4.6 are left out.
            Self::Anthropic => &[
                "claude-fable-5-2",
                "claude-fable-5-1",
                "claude-fable-5",
                "claude-opus-5-6",
                "claude-opus-5-5",
                "claude-opus-5",
                "claude-opus-4-8",
                "claude-opus-4-7",
                "claude-sonnet-5-6",
                "claude-sonnet-5-5",
                "claude-sonnet-5",
                "claude-haiku-5-5",
                "claude-haiku-4-5-20251001",
            ],
            // From OpenAI's API changelog: 6.3 Astra (Dec 11 2026), 6.2 Astra
            // + 6.2 Sol (Nov 17), 6.1 Terra (Oct 26), 6.1 Sol (Sep 29), 6 Sol
            // + 6 Luna (Sep 22), 6 Astra (Sep 3), the 5.6 trio (Jul 9), 5.5
            // (Apr 24). The cyber, health and life science variants are for
            // approved organisations only.
            Self::OpenAi => &[
                "gpt-6.3-astra",
                "gpt-6.2-astra",
                "gpt-6.2-sol",
                "gpt-6.1-terra",
                "gpt-6.1-sol",
                "gpt-6-sol",
                "gpt-6-luna",
                "gpt-6-astra",
                "gpt-5.6-sol",
                "gpt-5.6-terra",
                "gpt-5.6-luna",
                "gpt-5.5",
            ],
            // From the Gemini API release notes: Helium (GA Dec 18 2026), Neon
            // (Nov 18), Hydrogen (Nov 12), Carbon (Nov 10), 3.8 Flash (Sep 2),
            // 3.6 Flash + 3.5 Flash-Lite (Jul 21), 3.1 Pro preview (Feb 19).
            Self::Gemini => &[
                "gemini-helium",
                "gemini-4-neon",
                "gemini-4-hydrogen",
                "gemini-4-carbon",
                "gemini-3.8-flash",
                "gemini-3.6-flash",
                "gemini-3.5-flash-lite",
                "gemini-3.1-pro-preview",
            ],
            // Open-weight models, named the way OpenRouter names them
            // (`vendor/model`), since that is the gateway most people point the
            // OpenAI-compatible provider at. Every other gateway spells the same
            // model differently, which is exactly why the field below the
            // dropdown stays free text. Ollama is dynamic (`/api/tags`).
            // Open-weight means OpenRouter names a Hugging Face repo for it.
            //
            // Newest first like every other list here, which for ten
            // different vendors means by release date rather than by version
            // number: Muse Glimmer 1.5 (Dec 18 2026), Mistral 5 Flash + Nano
            // (Dec 17), v4.1 Flash of Dec 14, Qwen4 35B (Dec 4), GLM-5.4
            // (Dec 2), K3.1 Pro (Oct 23), M3.1 Flash (Oct 19), Nemotron
            // 3.5 Super VL + Muse Spark Open (Oct 15), v4.1 Flash (Sep 10),
            // GLM-5.3 (Aug 18), Qwen3.8 27B (Aug 14),
            // v4 Flash (Jul 31, GA after an April preview), K3 (Jul 16),
            // GLM-5.2 (Jun 13), K2.7 Code (Jun 12), M3 (Jun 1), Nemotron 3
            // (Apr 28), v4 Pro (Apr 24), Gemma 4 (Apr 2), gpt-oss (Aug 2025).
            // OpenRouter's own names, so the OpenRouter profile shows them too.
            Self::OpenAiCompatible | Self::OpenRouter => &[
                "meta/muse-glimmer-1.5",
                "mistralai/mistral-5-flash",
                "mistralai/mistral-5-nano",
                "deepseek/deepseek-v4.1-flash-1214",
                "qwen/qwen4-35b-a3b",
                "z-ai/glm-5.4",
                "moonshotai/kimi-k3.1-pro",
                "minimax/minimax-m3.1-flash",
                "nvidia/nemotron-3.5-super-vl",
                "meta/muse-spark-open",
                "deepseek/deepseek-v4.1-flash",
                "z-ai/glm-5.3",
                "qwen/qwen3.8-27b",
                "deepseek/deepseek-v4-flash",
                "moonshotai/kimi-k3",
                "z-ai/glm-5.2",
                "moonshotai/kimi-k2.7-code",
                "minimax/minimax-m3",
                "nvidia/nemotron-3-ultra-550b-a55b",
                "deepseek/deepseek-v4-pro",
                "google/gemma-4-31b-it",
                "openai/gpt-oss-120b",
            ],
            // Each vendor's own model page, read on 2026-12-25. The pages of
            // xAI and Z.ai give no dates, so those two go by version.
            Self::XAi => &["grok-4.7", "grok-4.6", "grok-4.5", "grok-4.3"],
            // From Mistral's model pages: 5 Flash + 5 Nano (Dec 17 2026,
            // public previews), Large 4 (Oct 5), Small 4 (Mar 16).
            Self::Mistral => &[
                "mistral-5-flash",
                "mistral-5-nano",
                "mistral-large-4-0",
                "mistral-small-2603",
            ],
            // V4.1 Flash of 14 December behind the first, V4 Pro of 13 August
            // behind the second.
            Self::DeepSeek => &["deepseek-flash", "deepseek-v4-pro"],
            // Chat models only. The first three are previews.
            Self::Groq => &[
                "meta-models/muse-spark-open",
                "qwen/qwen3.8-27b",
                "minimaxai/minimax-m2.7",
                "openai/gpt-oss-120b",
                "openai/gpt-oss-20b",
            ],
            // K3.2 Flash is announced, but Moonshot's own API does not serve
            // it yet.
            Self::Moonshot => &["kimi-k3.1-pro", "kimi-k3.1-pro-highspeed", "kimi-k3"],
            Self::ZAi => &[
                "glm-5.4",
                "glm-5.3",
                "glm-5.3-flashx",
                "glm-5.3-flash",
                "glm-5.2",
                "glm-5.1",
                "glm-5",
                "glm-4.7",
                "glm-4.6",
            ],
            Self::Ollama | Self::CopilotCli | Self::CodexCli | Self::ClaudeCli => &[],
        }
    }

    /// Names an earlier release listed in [`Self::preset_models`] and this one
    /// no longer does. `models.toml` still holds them, and without this list
    /// the merge (`chat_models::merge_and_order_presets`) would take them for
    /// names the user typed and put them above every current model. **Moving
    /// a model out of `preset_models` means adding it here**, and a model
    /// moves out only when its provider deprecated it or stopped serving it,
    /// or it does not belong in that list (the user's rule since 2026-10-28;
    /// the 2026-08 entries were trimmed for length).
    pub fn retired_models(self) -> &'static [&'static str] {
        match self {
            Self::Anthropic => &["claude-sonnet-4-6"],
            Self::OpenAi => &["gpt-5.5-pro", "gpt-5.4-mini", "gpt-5.4-nano", "gpt-5.2"],
            Self::Gemini => &[
                "gemini-4-argon",
                "gemini-3.7-flash",
                "gemini-3.5-flash",
                "gemini-2.5-pro",
                "gemini-3-flash-preview",
                "gemini-3.1-flash-lite",
                "gemini-2.5-flash",
            ],
            // Hosted only: Alibaba publishes no weights for the Plus tier.
            // OpenRouter stops serving the 2.4T on 2027-01-19.
            Self::OpenAiCompatible => &["qwen/qwen3.8-2.4t-a95b", "qwen/qwen3.7-plus"],
            Self::OpenRouter => &["qwen/qwen3.8-2.4t-a95b"],
            // Gone on 2027-04-30, Mistral names Large 4 instead.
            Self::Mistral => &["mistral-medium-3-5"],
            // Shut down on 2026-08-16 for everyone without a contract.
            Self::Groq => &["llama-3.3-70b-versatile", "llama-3.1-8b-instant"],
            Self::XAi | Self::DeepSeek | Self::Moonshot | Self::ZAi => &[],
            Self::Ollama | Self::CopilotCli | Self::CodexCli | Self::ClaudeCli => &[],
        }
    }
}

/// Where a dockable panel sits relative to the table. Shared by the chat
/// panel, the column navigator and the edit audit trail; the variant names
/// are what serialise into `settings.toml`, so they must not be renamed.
/// Mirrors [`SqlPanelPosition`]; kept separate so the panels can diverge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum PanelPosition {
    /// To the right of the table (full height). The chat panel's default.
    #[default]
    Right,
    /// To the left of the table (full height). The column navigator's default.
    Left,
    /// Below the table (full width). The edit audit trail's default.
    Bottom,
    /// Above the table (full width).
    Top,
}

impl PanelPosition {
    pub const ALL: &[PanelPosition] = &[Self::Right, Self::Left, Self::Bottom, Self::Top];

    pub fn label_t(self) -> String {
        crate::i18n::t(match self {
            Self::Bottom => "enum.pos_bottom",
            Self::Top => "enum.pos_top",
            Self::Left => "enum.pos_left",
            Self::Right => "enum.pos_right",
        })
    }
}

/// Font used by the SQL editor's TextEdit and its gutter. Independent of the
/// table view's font setting so users who want a code-style monospace in the
/// editor but a different font everywhere else can have both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SqlEditorFont {
    /// Bundled JetBrains Mono Regular. Recommended for code legibility.
    #[default]
    JetBrainsMono,
    /// Reuse whatever family the rest of the UI uses (proportional or
    /// custom). Picks up the user's `FontSettings.body` and any custom path.
    MatchUiFont,
    /// egui's built-in monospace (Hack Regular). Lightest weight, no extra
    /// face registered.
    SystemMonospace,
}

impl SqlEditorFont {
    pub const ALL: &[SqlEditorFont] = &[
        Self::JetBrainsMono,
        Self::MatchUiFont,
        Self::SystemMonospace,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::JetBrainsMono => "JetBrains Mono (bundled)",
            Self::MatchUiFont => "Match UI font",
            Self::SystemMonospace => "System monospace",
        }
    }

    pub fn label_t(self) -> String {
        crate::i18n::t(match self {
            Self::JetBrainsMono => "enum.sef_jetbrains",
            Self::MatchUiFont => "enum.sef_match_ui",
            Self::SystemMonospace => "enum.sef_system_mono",
        })
    }
}

/// Display unit for a byte-size setting in the Settings dialog.
/// Octa stores every such size as raw bytes in `settings.toml`; this enum only
/// governs how the value is presented and edited in the dialog. Not
/// persisted to the toml - defaults to MB at each open and the dialog
/// picks the most natural unit for the current value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SizeUnit {
    Bytes,
    KB,
    #[default]
    MB,
    GB,
}

impl SizeUnit {
    pub const ALL: &[SizeUnit] = &[Self::Bytes, Self::KB, Self::MB, Self::GB];

    pub fn label(self) -> &'static str {
        match self {
            Self::Bytes => "Bytes",
            Self::KB => "KB",
            Self::MB => "MB",
            Self::GB => "GB",
        }
    }

    pub fn label_t(self) -> String {
        match self {
            Self::Bytes => crate::i18n::t("enum.unit_bytes"),
            Self::KB => "KB".to_string(),
            Self::MB => "MB".to_string(),
            Self::GB => "GB".to_string(),
        }
    }

    pub fn factor(self) -> usize {
        match self {
            Self::Bytes => 1,
            Self::KB => 1_024,
            Self::MB => 1_024 * 1_024,
            Self::GB => 1_024 * 1_024 * 1_024,
        }
    }

    /// Pick the largest unit that represents `bytes` as an integer
    /// (so 1,073,741,824 -> 1 GB; 1,048,576 -> 1 MB; 1,500 -> 1500 Bytes).
    pub fn best_fit(bytes: usize) -> Self {
        if bytes == 0 {
            return Self::MB;
        }
        if bytes.is_multiple_of(Self::GB.factor()) {
            return Self::GB;
        }
        if bytes.is_multiple_of(Self::MB.factor()) {
            return Self::MB;
        }
        if bytes.is_multiple_of(Self::KB.factor()) {
            return Self::KB;
        }
        Self::Bytes
    }
}

/// Parse a string with optional comma thousand-separators into a `usize`.
/// Empty after stripping commas -> Err. Used by the Performance settings
/// inputs so users can type "1,000,000" the same way Octa renders numbers
/// elsewhere in the UI.
pub fn parse_comma_number(s: &str) -> Result<usize, std::num::ParseIntError> {
    s.replace(',', "").trim().parse::<usize>()
}

/// Initial window size before maximizing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum WindowSize {
    /// 400 × 300 - the window's minimum size (see `main.rs`), for parking Octa
    /// beside another window. Dragging the window small does not persist;
    /// picking it here does.
    W400x300,
    /// 640 × 480
    W640x480,
    /// 800 × 600
    W800x600,
    /// 1280 × 720
    W1280x720,
    /// 1920 × 1080
    W1920x1080,
    /// 2560 × 1440
    W2560x1440,
    /// 3840 × 2160 (4K)
    #[default]
    W3840x2160,
    /// 5120 × 2880 (5K)
    W5120x2880,
    /// 7680 × 4320 (8K)
    W7680x4320,
}

impl WindowSize {
    pub const ALL: &[WindowSize] = &[
        Self::W400x300,
        Self::W640x480,
        Self::W800x600,
        Self::W1280x720,
        Self::W1920x1080,
        Self::W2560x1440,
        Self::W3840x2160,
        Self::W5120x2880,
        Self::W7680x4320,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::W400x300 => "400 × 300",
            Self::W640x480 => "640 × 480",
            Self::W800x600 => "800 × 600",
            Self::W1280x720 => "1280 × 720",
            Self::W1920x1080 => "1920 × 1080 (FHD)",
            Self::W2560x1440 => "2560 × 1440 (QHD)",
            Self::W3840x2160 => "3840 × 2160 (4K)",
            Self::W5120x2880 => "5120 × 2880 (5K)",
            Self::W7680x4320 => "7680 × 4320 (8K)",
        }
    }

    pub fn dimensions(self) -> [f32; 2] {
        match self {
            Self::W400x300 => [400.0, 300.0],
            Self::W640x480 => [640.0, 480.0],
            Self::W800x600 => [800.0, 600.0],
            Self::W1280x720 => [1280.0, 720.0],
            Self::W1920x1080 => [1920.0, 1080.0],
            Self::W2560x1440 => [2560.0, 1440.0],
            Self::W3840x2160 => [3840.0, 2160.0],
            Self::W5120x2880 => [5120.0, 2880.0],
            Self::W7680x4320 => [7680.0, 4320.0],
        }
    }
}

/// Available icon color variants (matching assets/octa-*.svg files).
///
/// `Random` is a meta-variant: it stays as `Random` in the persisted settings,
/// but at every Octa launch it picks one of the concrete variants via
/// [`IconVariant::resolve`] and uses that for the actual app/window icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum IconVariant {
    Random,
    Rose,
    Amber,
    Blue,
    Cyan,
    Emerald,
    Indigo,
    Lime,
    Orange,
    Purple,
    Red,
    Slate,
    Teal,
    White,
    Black,
    Pink,
}

impl IconVariant {
    pub const ALL: &[IconVariant] = &[
        Self::Random,
        Self::Rose,
        Self::Amber,
        Self::Blue,
        Self::Cyan,
        Self::Emerald,
        Self::Indigo,
        Self::Lime,
        Self::Orange,
        Self::Purple,
        Self::Red,
        Self::Slate,
        Self::Teal,
        Self::White,
        Self::Black,
        Self::Pink,
    ];

    /// All concrete (non-Random) variants - what `Random` rolls between.
    pub const CONCRETE: &[IconVariant] = &[
        Self::Rose,
        Self::Amber,
        Self::Blue,
        Self::Cyan,
        Self::Emerald,
        Self::Indigo,
        Self::Lime,
        Self::Orange,
        Self::Purple,
        Self::Red,
        Self::Slate,
        Self::Teal,
        Self::White,
        Self::Black,
        Self::Pink,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Random => "Random",
            Self::Rose => "Rose",
            Self::Amber => "Amber",
            Self::Blue => "Blue",
            Self::Cyan => "Cyan",
            Self::Emerald => "Emerald",
            Self::Indigo => "Indigo",
            Self::Lime => "Lime",
            Self::Orange => "Orange",
            Self::Purple => "Purple",
            Self::Red => "Red",
            Self::Slate => "Slate",
            Self::Teal => "Teal",
            Self::White => "White",
            Self::Black => "Black",
            Self::Pink => "Pink",
        }
    }

    /// The colour's name in the user's language, for the icon picker.
    pub fn display_name(self) -> String {
        crate::i18n::t(match self {
            Self::Random => "gui.icon_random",
            Self::Rose => "gui.icon_rose",
            Self::Amber => "gui.icon_amber",
            Self::Blue => "color.blue",
            Self::Cyan => "gui.icon_cyan",
            Self::Emerald => "gui.icon_emerald",
            Self::Indigo => "color.indigo",
            Self::Lime => "color.lime",
            Self::Orange => "color.orange",
            Self::Purple => "color.purple",
            Self::Red => "color.red",
            Self::Slate => "gui.icon_slate",
            Self::Teal => "color.teal",
            Self::White => "gui.icon_white",
            Self::Black => "gui.icon_black",
            Self::Pink => "color.pink",
        })
    }

    /// Returns the SVG source for this icon variant (compile-time embedded).
    /// For `Random`, returns a multi-color rosette used only as a preview.
    /// Callers that render the actual app icon must call [`Self::resolve`] first.
    pub fn svg_source(self) -> &'static str {
        match self {
            Self::Random => include_str!("../../../assets/octa-random.svg"),
            Self::Rose => include_str!("../../../assets/octa-rose.svg"),
            Self::Amber => include_str!("../../../assets/octa-amber.svg"),
            Self::Blue => include_str!("../../../assets/octa-blue.svg"),
            Self::Cyan => include_str!("../../../assets/octa-cyan.svg"),
            Self::Emerald => include_str!("../../../assets/octa-emerald.svg"),
            Self::Indigo => include_str!("../../../assets/octa-indigo.svg"),
            Self::Lime => include_str!("../../../assets/octa-lime.svg"),
            Self::Orange => include_str!("../../../assets/octa-orange.svg"),
            Self::Purple => include_str!("../../../assets/octa-purple.svg"),
            Self::Red => include_str!("../../../assets/octa-red.svg"),
            Self::Slate => include_str!("../../../assets/octa-slate.svg"),
            Self::Teal => include_str!("../../../assets/octa-teal.svg"),
            Self::White => include_str!("../../../assets/octa-white.svg"),
            Self::Black => include_str!("../../../assets/octa-black.svg"),
            Self::Pink => include_str!("../../../assets/octa-pink.svg"),
        }
    }

    /// Resolve a concrete variant: returns `self` for any concrete variant; for
    /// `Random`, picks one of [`Self::CONCRETE`] uniformly at random.
    pub fn resolve(self) -> IconVariant {
        // rand 0.9+ moved `choose` to the `IndexedRandom` trait and renamed
        // the global RNG constructor from `thread_rng` to `rng`.
        use rand::seq::IndexedRandom;
        if self == Self::Random {
            *Self::CONCRETE
                .choose(&mut rand::rng())
                .unwrap_or(&Self::Rose)
        } else {
            self
        }
    }

    /// Preview color for the icon picker UI.
    pub fn preview_color(self) -> egui::Color32 {
        use egui::Color32;
        match self {
            Self::Random => Color32::from_rgb(0x99, 0x99, 0x99),
            Self::Rose => Color32::from_rgb(0xe1, 0x1d, 0x48),
            Self::Amber => Color32::from_rgb(0xf5, 0x9e, 0x0b),
            Self::Blue => Color32::from_rgb(0x3b, 0x82, 0xf6),
            Self::Cyan => Color32::from_rgb(0x06, 0xb6, 0xd4),
            Self::Emerald => Color32::from_rgb(0x10, 0xb9, 0x81),
            Self::Indigo => Color32::from_rgb(0x63, 0x66, 0xf1),
            Self::Lime => Color32::from_rgb(0x84, 0xcc, 0x16),
            Self::Orange => Color32::from_rgb(0xf9, 0x73, 0x16),
            Self::Purple => Color32::from_rgb(0xa8, 0x55, 0xf7),
            Self::Red => Color32::from_rgb(0xef, 0x44, 0x44),
            Self::Slate => Color32::from_rgb(0x64, 0x74, 0x8b),
            Self::Teal => Color32::from_rgb(0x14, 0xb8, 0xa6),
            Self::White => Color32::from_rgb(0xf8, 0xfa, 0xfc),
            Self::Black => Color32::from_rgb(0x0f, 0x17, 0x2a),
            Self::Pink => Color32::from_rgb(0xec, 0x48, 0x99),
        }
    }
}

/// Allocate a small filled square next to a label so the icon-color picker
/// can show its swatch without baking the color into the label text (which
/// would render `White` invisibly on light themes and `Black` on dark).
pub(crate) fn paint_icon_swatch(ui: &mut egui::Ui, color: egui::Color32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 2.0, color);
    ui.painter().rect_stroke(
        rect,
        2.0,
        egui::Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
        egui::StrokeKind::Outside,
    );
}
