use std::borrow::Cow;
use std::fmt;
use std::sync::OnceLock;

use fig_os_shim::Context;
use serde::{
    Deserialize,
    Serialize,
};
use strum::{
    EnumIter,
    IntoEnumIterator,
};

/// Terminals that macOS supports
pub const MACOS_TERMINALS: &[Terminal] = &[
    Terminal::Iterm,
    Terminal::Ghostty,
    Terminal::Rex,
    Terminal::Tabby,
    Terminal::TerminalApp,
    Terminal::VSCodeInsiders,
    Terminal::VSCode,
    Terminal::VSCodium,
    Terminal::Cursor,
    Terminal::CursorNightly,
    Terminal::Windsurf,
    Terminal::WindsurfNext,
    Terminal::Positron,
    Terminal::Trae,
];

/// Bundle ids of every supported macOS terminal ([`MACOS_TERMINALS`]), including alternate
/// bundle identifiers handled by [`Terminal::from_bundle_id`].
///
/// Injected into `WindowServer::new` so AX observers are only registered on terminals rather than
/// every running macOS application.
pub fn tracked_bundle_ids() -> &'static [&'static str] {
    static IDS: OnceLock<Vec<&'static str>> = OnceLock::new();
    IDS.get_or_init(|| {
        let mut ids: Vec<&'static str> = MACOS_TERMINALS
            .iter()
            .filter_map(|terminal| match terminal.to_bundle_id() {
                Some(Cow::Borrowed(id)) => Some(id),
                Some(Cow::Owned(_)) | None => None,
            })
            .collect();
        // Alternate bundle IDs accepted by `Terminal::from_bundle_id`.
        for extra in ["com.mitchellh.ghostty.debug", "com.visualstudio.code.oss"] {
            if !ids.contains(&extra) {
                ids.push(extra);
            }
        }
        ids
    })
}

/// Bundle ids of every [`Terminal`] that renders its UI in a webview ([`Terminal::is_xterm`])
/// and therefore needs `AXManualAccessibility` switched on before the caret can be read.
///
/// Derived from the enum rather than written out, so it cannot drift from
/// [`Terminal::is_xterm`]. `macos-utils` owns the window server but deliberately depends on
/// neither this crate nor `fig_desktop`, so `fig_desktop` injects this list into
/// `WindowServer::new`. (There is no dependency cycle to avoid: `macos-utils` is not in
/// `fig_util`'s dependency list.)
pub fn xterm_bundle_ids() -> &'static [&'static str] {
    static IDS: OnceLock<Vec<&'static str>> = OnceLock::new();
    IDS.get_or_init(|| {
        Terminal::iter()
            .filter(Terminal::is_xterm)
            .filter_map(|terminal| match terminal.to_bundle_id() {
                // every `to_bundle_id` arm is a string literal, so this never drops one
                Some(Cow::Borrowed(id)) => Some(id),
                Some(Cow::Owned(_)) | None => None,
            })
            .collect()
    })
}

/// Where a terminal exposes a reliable completion anchor through accessibility.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompletionAnchor {
    TextRange,
    /// Query bounds for the empty insertion range, including at the end of the buffer.
    InsertionPoint,
    Xterm,
    /// The terminal exposes its caret through the macOS text input client.
    InputMethod,
}

/// All supported terminals
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, EnumIter)]
#[serde(rename_all = "kebab-case")]
pub enum Terminal {
    /// iTerm 2
    Iterm,
    /// Ghostty native terminal
    Ghostty,
    Rex,
    /// Native macOS terminal
    TerminalApp,
    /// Hyper terminal
    Hyper,
    /// VSCode terminal
    VSCode,
    /// VSCode Insiders
    VSCodeInsiders,
    /// VSCodium
    VSCodium,
    /// Tabby
    Tabby,
    /// Cursor
    Cursor,
    /// Cursor Nightly
    CursorNightly,

    // Other pseudoterminal that we want to launch within
    /// Tmux
    Tmux,
    /// Vim
    Vim,
    /// Nvim
    Nvim,
    /// Zellij
    Zellij,
    /// Windsurf
    Windsurf,
    /// Windsurf Next
    WindsurfNext,
    /// Positron
    Positron,
    /// Trae
    Trae,
}

impl fmt::Display for Terminal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Terminal::Iterm => write!(f, "iTerm 2"),
            Terminal::Ghostty => write!(f, "Ghostty"),
            Terminal::Rex => write!(f, "Rex"),
            Terminal::TerminalApp => write!(f, "macOS"),
            Terminal::Hyper => write!(f, "Hyper"),
            Terminal::VSCode => write!(f, "VSCode"),
            Terminal::VSCodeInsiders => write!(f, "VSCode Insiders"),
            Terminal::VSCodium => write!(f, "VSCodium"),
            Terminal::Tabby => write!(f, "Tabby"),
            Terminal::Tmux => write!(f, "Tmux"),
            Terminal::Vim => write!(f, "Vim"),
            Terminal::Nvim => write!(f, "Nvim"),
            Terminal::Zellij => write!(f, "Zellij"),
            Terminal::Cursor => write!(f, "Cursor"),
            Terminal::CursorNightly => write!(f, "Cursor Nightly"),
            Terminal::Windsurf => write!(f, "Windsurf"),
            Terminal::WindsurfNext => write!(f, "Windsurf Next"),
            Terminal::Positron => write!(f, "Positron"),
            Terminal::Trae => write!(f, "Trae"),
        }
    }
}

impl Terminal {
    /// Attempts to return the suspected terminal emulator for the current process.
    ///
    /// Note that "special" pseudoterminals like tmux will not be returned.
    pub fn parent_terminal(ctx: &Context) -> Option<Self> {
        let env = ctx.env();

        if let Ok(bundle_id) = env.get("__CFBundleIdentifier")
            && let Some(term) = Self::from_bundle_id(bundle_id)
        {
            return Some(term);
        }

        if let Ok(term_program) = env.get("TERM_PROGRAM")
            && let Some(terminal) = Self::from_term_program(&term_program, env)
        {
            return Some(terminal);
        }

        Self::from_process_info(ctx, MACOS_TERMINALS)
    }

    /// Attempts to return the suspected terminal emulator for the current process according to the
    /// process hierarchy. Only the list provided in `terminals` will be searched for.
    fn from_process_info(ctx: &Context, terminals: &[Terminal]) -> Option<Self> {
        let mut option_pid = Some(Box::new(ctx.process_info().current_pid()));
        let (mut curr_depth, max_depth) = (0, 5);
        while curr_depth < max_depth {
            if let Some(pid) = option_pid {
                if let Some(exe) = pid.exe()
                    && let Some(name) = exe.file_name().and_then(|s| s.to_str())
                {
                    for terminal in terminals {
                        if terminal.executable_names().contains(&name) {
                            return Some(terminal.clone());
                        }
                    }
                }
                if let Some(cmdline) = pid.cmdline()
                    && let Some(terminal) = Self::try_from_cmdline(&cmdline, terminals)
                {
                    return Some(terminal.clone());
                }
                option_pid = pid.parent();
                curr_depth += 1;
            } else {
                break;
            }
        }
        None
    }

    /// Attempts to find the suspected terminal according to the provided `cmdline` - ie,
    /// the value from /proc/pid/cmdline except with null bytes replaced with space.
    ///
    /// Only the list provided in `terminals` will be searched for.
    fn try_from_cmdline(cmdline: &str, terminals: &[Terminal]) -> Option<Self> {
        // Default logic that checks the final path element of the first argument.
        let first_arg_name = cmdline
            .split(' ')
            .take(1)
            .next()
            .and_then(|cmd| cmd.split('/').next_back())
            .map(str::to_string);
        if let Some(first_arg_name) = first_arg_name {
            for terminal in terminals {
                if terminal.executable_names().contains(&first_arg_name.as_str()) {
                    return Some(terminal.clone());
                }
            }
        }

        None
    }

    pub fn internal_id(&self) -> Cow<'static, str> {
        match self {
            Terminal::Iterm => "iterm".into(),
            Terminal::Ghostty => "ghostty".into(),
            Terminal::Rex => "rex".into(),
            Terminal::TerminalApp => "terminal".into(),
            Terminal::Hyper => "hyper".into(),
            Terminal::VSCode => "vscode".into(),
            Terminal::VSCodeInsiders => "vscode-insiders".into(),
            Terminal::VSCodium => "vscodium".into(),
            Terminal::Tabby => "tabby".into(),
            Terminal::Tmux => "tmux".into(),
            Terminal::Vim => "vim".into(),
            Terminal::Nvim => "nvim".into(),
            Terminal::Zellij => "zellij".into(),
            Terminal::Cursor => "cursor".into(),
            Terminal::CursorNightly => "cursor-nightly".into(),
            Terminal::Windsurf => "windsurf".into(),
            Terminal::WindsurfNext => "windsurf-next".into(),
            Terminal::Positron => "positron".into(),
            Terminal::Trae => "trae".into(),
        }
    }

    /// Get the bundle identifier for the terminal
    /// Note: this does not gracefully handle terminals that have changed bundle identifiers
    /// recently such as VSCodium. We default to the current identifier.
    pub fn to_bundle_id(&self) -> Option<Cow<'static, str>> {
        match self {
            Terminal::Iterm => Some("com.googlecode.iterm2".into()),
            Terminal::Ghostty => Some("com.mitchellh.ghostty".into()),
            Terminal::Rex => Some("com.superlogical.rex".into()),
            Terminal::TerminalApp => Some("com.apple.Terminal".into()),
            Terminal::Hyper => Some("co.zeit.hyper".into()),
            Terminal::VSCode => Some("com.microsoft.VSCode".into()),
            Terminal::VSCodeInsiders => Some("com.microsoft.VSCodeInsiders".into()),
            Terminal::VSCodium => Some("com.vscodium".into()),
            Terminal::Tabby => Some("org.tabby".into()),
            Terminal::Cursor => Some("com.todesktop.230313mzl4w4u92".into()),
            Terminal::CursorNightly => Some("com.todesktop.23052492jqa5xjo".into()),
            Terminal::Windsurf => Some("com.exafunction.windsurf".into()),
            Terminal::WindsurfNext => Some("com.exafunction.windsurf-next".into()),
            Terminal::Positron => Some("co.posit.positron".into()),
            Terminal::Trae => Some("com.trae.app".into()),
            _ => None,
        }
    }

    pub fn from_bundle_id(bundle: impl AsRef<str>) -> Option<Self> {
        let bundle = bundle.as_ref();
        let res = match bundle {
            "com.googlecode.iterm2" => Terminal::Iterm,
            "com.mitchellh.ghostty" | "com.mitchellh.ghostty.debug" => Terminal::Ghostty,
            "com.superlogical.rex" => Terminal::Rex,
            "com.apple.Terminal" => Terminal::TerminalApp,
            "co.zeit.hyper" => Terminal::Hyper,
            "com.microsoft.VSCode" => Terminal::VSCode,
            "com.microsoft.VSCodeInsiders" => Terminal::VSCodeInsiders,
            "com.vscodium" | "com.visualstudio.code.oss" => Terminal::VSCodium,
            "org.tabby" => Terminal::Tabby,
            "com.todesktop.230313mzl4w4u92" => Terminal::Cursor,
            "com.todesktop.23052492jqa5xjo" => Terminal::CursorNightly,
            "com.exafunction.windsurf" => Terminal::Windsurf,
            "com.exafunction.windsurf-next" => Terminal::WindsurfNext,
            "co.posit.positron" => Terminal::Positron,
            "com.trae.app" => Terminal::Trae,
            _ => return None,
        };

        Some(res)
    }

    pub fn completion_anchor(&self) -> CompletionAnchor {
        if matches!(self, Self::Ghostty) {
            CompletionAnchor::InputMethod
        } else if matches!(self, Self::Rex) {
            CompletionAnchor::InsertionPoint
        } else if self.is_xterm() {
            CompletionAnchor::Xterm
        } else {
            CompletionAnchor::TextRange
        }
    }

    pub fn is_xterm(&self) -> bool {
        matches!(
            self,
            Terminal::VSCode
                | Terminal::VSCodeInsiders
                | Terminal::VSCodium
                | Terminal::Hyper
                | Terminal::Tabby
                | Terminal::Cursor
                | Terminal::CursorNightly
                | Terminal::Windsurf
                | Terminal::WindsurfNext
                | Terminal::Positron
                | Terminal::Trae
        )
    }

    pub fn executable_names(&self) -> &'static [&'static str] {
        match self {
            Terminal::Ghostty => &["ghostty", "Ghostty"],
            Terminal::Rex => &["Rex"],
            Terminal::VSCode => &["code"],
            Terminal::VSCodeInsiders => &["code-insiders"],
            Terminal::Hyper => &["hyper"],
            Terminal::Tabby => &["tabby"],
            Terminal::Cursor => &["Cursor", "cursor"],
            Terminal::CursorNightly => &["Cursor Nightly", "cursor-nightly"],
            Terminal::Windsurf => &["windsurf"],
            Terminal::WindsurfNext => &["windsurf-next"],
            Terminal::Positron => &["positron"],
            Terminal::Trae => &["trae"],

            Terminal::Tmux => &["tmux", "tmux: server"],
            Terminal::Vim => &["vim"],
            Terminal::Nvim => &["nvim"],
            Terminal::Zellij => &["zellij"],

            _ => &[],
        }
    }

    /// The terminal a `$TERM_PROGRAM` value names, if any.
    ///
    /// Kept next to the enum rather than inline in `parent_terminal` so that the strings a
    /// terminal identifies itself by live in one place, with `to_bundle_id`/`from_bundle_id` and
    /// `executable_names`.
    pub fn from_term_program(term_program: &str, env: &fig_os_shim::Env) -> Option<Self> {
        Some(match term_program {
            "iTerm.app" => Terminal::Iterm,
            "ghostty" => Terminal::Ghostty,
            "rex" => Terminal::Rex,
            "Apple_Terminal" => Terminal::TerminalApp,
            "Hyper" => Terminal::Hyper,
            "Tabby" => Terminal::Tabby,
            "vscode" => match env.get("TERM_PROGRAM_VERSION").ok() {
                Some(v) if v.contains("insiders") => Terminal::VSCodeInsiders,
                _ => Terminal::VSCode,
            },
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rex_shell_and_app_select_the_same_native_insertion_point() {
        let terminal = Terminal::from_term_program("rex", Context::new().env());
        assert_eq!(terminal, Some(Terminal::Rex));
        assert_eq!(Terminal::from_bundle_id("com.superlogical.rex"), terminal);
        assert_eq!(Terminal::Rex.to_bundle_id().as_deref(), Some("com.superlogical.rex"));
        assert!(MACOS_TERMINALS.contains(&Terminal::Rex));
        assert_eq!(Terminal::Rex.completion_anchor(), CompletionAnchor::InsertionPoint);
        assert_eq!(
            Terminal::try_from_cmdline("/Applications/Rex.app/Contents/MacOS/Rex", MACOS_TERMINALS),
            terminal
        );
        assert_eq!(Terminal::try_from_cmdline("/usr/local/bin/rex", MACOS_TERMINALS), None);
    }

    #[test]
    fn ghostty_identification_uses_native_caret_path() {
        assert_eq!(
            Terminal::from_bundle_id("com.mitchellh.ghostty"),
            Some(Terminal::Ghostty)
        );
        assert_eq!(
            Terminal::from_bundle_id("com.mitchellh.ghostty.debug"),
            Some(Terminal::Ghostty)
        );
        assert_eq!(
            Terminal::from_term_program("ghostty", Context::new().env()),
            Some(Terminal::Ghostty)
        );
        assert_eq!(
            Terminal::try_from_cmdline("/Applications/Ghostty.app/Contents/MacOS/ghostty", MACOS_TERMINALS),
            Some(Terminal::Ghostty)
        );
        assert!(!Terminal::Ghostty.is_xterm());
        assert_eq!(Terminal::Ghostty.completion_anchor(), CompletionAnchor::InputMethod);
        assert_eq!(Terminal::Ghostty.internal_id(), "ghostty");
    }

    #[test]
    fn test_from_process_info() {
        Terminal::from_process_info(&Context::new(), MACOS_TERMINALS);
    }

    #[test]
    fn test_tracked_bundle_ids() {
        let ids = tracked_bundle_ids();
        for terminal in MACOS_TERMINALS {
            let id = terminal.to_bundle_id().expect("MACOS_TERMINALS entry has bundle id");
            assert!(ids.contains(&id.as_ref()), "missing tracked bundle id for {terminal:?}");
        }
        assert!(ids.contains(&"com.mitchellh.ghostty.debug"));
        assert!(ids.contains(&"com.visualstudio.code.oss"));
    }

    #[test]
    fn test_xterm_bundle_ids() {
        let ids = xterm_bundle_ids();
        // every xterm terminal has a bundle id, so nothing is silently dropped
        assert_eq!(ids.len(), Terminal::iter().filter(Terminal::is_xterm).count());
        assert!(Terminal::Positron.is_xterm());
        assert_eq!(Terminal::Positron.completion_anchor(), CompletionAnchor::Xterm);
        assert!(ids.contains(&"co.posit.positron"));
        for id in ids {
            assert!(Terminal::from_bundle_id(id).is_some_and(|t| t.is_xterm()));
        }
    }
}
