//! Opening the thing a menu entry points at.
//!
//! The default target is `zed://agent?session=<id>&cwd=<dir>`, the deep link
//! that reopens an agent thread by its session id — the same id the hook already
//! gives us, so nothing has to be looked up or mapped. The directory rides along
//! so Zed can pick the window holding that project for a thread it has no
//! record of yet; for one it knows, its own record decides.
//!
//! The link goes to the installed editor's CLI -- see [`EDITOR_CLIS`] for why
//! not `xdg-open`, and why `zed://` even for Zeo.
//!
//! It is configurable because the link is not universal: it needs a Zed that
//! understands `?session=`, and someone running a different editor (or an
//! unpatched Zed) wants the working directory instead. `ZEO_SYSTRAY_OPEN_CMD`
//! takes a command line with `{session}`, `{cwd}` and `{cwd_query}`
//! placeholders — the last is the directory percent-encoded for a URL query,
//! since a path with a space, `&` or `+` would otherwise end the parameter or
//! change it.
//!
//! Under systemd the opener is launched through a transient unit rather than
//! as a child, because a child inherits the daemon's sandbox and the opener is
//! the one thing the daemon runs that must not be sandboxed: `kde-open` writes
//! `~/.config/kde-openrc` (read-only under `ProtectHome`), and an editor it
//! launches would inherit `PrivateTmp` and `RestrictAddressFamilies=AF_UNIX`,
//! which is an editor with no network.

use std::process::{Command, Stdio};

const OPEN_CMD_ENV: &str = "ZEO_SYSTRAY_OPEN_CMD";
const DEFAULT_LINK: &str = "zed://agent?session={session}&cwd={cwd_query}";

/// Editor CLIs tried for the default link, in order: `zeo` (app-editors/zeo
/// and zeo-bin), `zedit` (zed), `zedit-bin` (zed-bin). Only one of those
/// packages installs at a time.
///
/// The link is handed to the CLI, not to `xdg-open`, and always spelled
/// `zed://`. Zeo registers `zeo://` with the desktop, so `xdg-open zed://`
/// finds nobody once Zeo replaces Zed; and Zeo's own handler matches agent
/// links only in their `zed://` spelling. Both CLIs accept `zed://`, which is
/// what makes one link work in both editors.
const EDITOR_CLIS: [&str; 3] = ["zeo", "zedit", "zedit-bin"];

/// The `ZEO_SYSTRAY_OPEN_CMD` template, when one is set.
pub fn open_cmd_template() -> Option<String> {
    std::env::var(OPEN_CMD_ENV).ok()
}

/// Whether an opener template works for any session, Zeo's or not.
///
/// Only one that never takes `{session}`: an opener that does -- the default
/// link, or the KDE raise script this package ships -- opens a Zeo thread by
/// its id, and a session Zeo did not start has none. One that takes only the
/// directory (`xdg-open {cwd}`, another editor) works for every session.
pub fn opens_any_session(template: Option<&str>) -> bool {
    template.is_some_and(|template| !template.trim().is_empty() && !template.contains("{session}"))
}

/// The command used when `ZEO_SYSTRAY_OPEN_CMD` is unset: the first editor
/// CLI on `PATH`, else `xdg-open`.
fn default_open_cmd() -> String {
    let program = editor_cli(&path_dirs()).unwrap_or("xdg-open");
    format!("{program} {DEFAULT_LINK}")
}

fn path_dirs() -> Vec<std::path::PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path).collect()
}

/// The first of [`EDITOR_CLIS`] found in `dirs`.
fn editor_cli(dirs: &[std::path::PathBuf]) -> Option<&'static str> {
    EDITOR_CLIS
        .into_iter()
        .find(|cli| dirs.iter().any(|dir| dir.join(cli).is_file()))
}

/// Zeo's Claude Accounts settings page (patch `0219`, the setting path
/// `zed_actions::KYOMEI_ACCOUNTS_SETTINGS_PATH`), as Zed's own settings deep
/// link: `zed://settings/<path>` opens the settings window at that setting.
const ACCOUNTS_SETTINGS_PATH: &str = "claude_accounts.default";

/// The command that opens the Claude Accounts settings: the editor CLI with
/// the `zed://` link, which Zeo accepts in both spellings. Without a CLI on
/// `PATH`, `xdg-open` with the `zeo://` spelling -- the scheme Zeo registers
/// with the desktop, so the desktop can find it at all.
fn accounts_settings_command(dirs: &[std::path::PathBuf]) -> (String, Vec<String>) {
    match editor_cli(dirs) {
        Some(cli) => (
            cli.to_string(),
            vec![format!("zed://settings/{ACCOUNTS_SETTINGS_PATH}")],
        ),
        None => (
            "xdg-open".to_string(),
            vec![format!("zeo://settings/{ACCOUNTS_SETTINGS_PATH}")],
        ),
    }
}

/// Opens Zeo's Claude Accounts settings, where an account kyomei reported is
/// logged in again.
pub fn claude_accounts() {
    let (program, args) = accounts_settings_command(&path_dirs());
    tracing::info!(program = %program, "opening the Claude Accounts settings");
    spawn_detached(program, args, String::from("claude-accounts"));
}

/// Spawns the configured opener for a session.
///
/// Split on whitespace into an argv and executed directly — never through a
/// shell. The values substituted in are a session id and a path, and a path can
/// contain anything; handing that to `sh -c` would be a command injection with
/// extra steps.
pub fn session(session_id: &str, cwd: &str) {
    let template = std::env::var(OPEN_CMD_ENV).unwrap_or_else(|_| default_open_cmd());

    let cwd_query = query_encode(cwd);
    let mut parts = template.split_whitespace().map(|part| {
        part.replace("{cwd_query}", &cwd_query)
            .replace("{session}", session_id)
            .replace("{cwd}", cwd)
    });

    let Some(program) = parts.next() else {
        tracing::warn!(env = OPEN_CMD_ENV, "open command is empty");
        return;
    };
    let args: Vec<String> = parts.collect();

    tracing::info!(program = %program, session = %session_id, "opening session");
    spawn_detached(program, args, session_id.to_string());
}

/// Spawns an opener outside the daemon's sandbox, detached and silent. `what`
/// names it in the log: a session id, or what else was opened.
fn spawn_detached(program: String, args: Vec<String>, what: String) {
    let (program, args) = escape_sandbox(program, args, under_systemd());

    // Detached and silent: the tray must not gain a zombie child, and the
    // opener's own chatter has no business in the journal.
    match Command::new(&program)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            // Reap on a thread so the daemon never blocks on the editor. The
            // opener's output is discarded, so its exit status is the only
            // trace of a failure -- a systemd-run that cannot reach the user
            // bus otherwise fails without a word.
            std::thread::spawn(move || match child.wait() {
                Ok(status) if !status.success() => {
                    tracing::warn!(program = %program, %status, target = %what, "opener failed");
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(%error, program = %program, "could not wait for the opener")
                }
            });
        }
        Err(error) => tracing::warn!(%error, program = %program, "could not run the opener"),
    }
}

/// Percent-encodes a value for a URL query, keeping `/` readable.
///
/// Everything outside RFC 3986's unreserved set is encoded, byte by byte, so a
/// non-ASCII path survives as its UTF-8. `+` is encoded too: form decoding,
/// which is what Zed's URL handler uses, reads a bare `+` as a space.
fn query_encode(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                encoded.push(char::from(byte));
            }
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// `INVOCATION_ID` is set by systemd for every service it starts and by
/// nothing else, so its presence is the one reliable "we are inside a unit"
/// signal. Under OpenRC it is absent and the opener is spawned directly.
fn under_systemd() -> bool {
    std::env::var_os("INVOCATION_ID").is_some()
}

/// Wraps the opener in `systemd-run --user` when running as a systemd service.
///
/// The transient unit gets the user manager's defaults, not this unit's
/// sandbox. `--collect` so a failed opener leaves no unit behind, `--quiet` so
/// systemd-run's own "Running as unit" line stays out of the journal.
fn escape_sandbox(
    program: String,
    args: Vec<String>,
    under_systemd: bool,
) -> (String, Vec<String>) {
    if !under_systemd {
        return (program, args);
    }
    let mut wrapped: Vec<String> = ["--user", "--collect", "--quiet", "--"]
        .into_iter()
        .map(String::from)
        .collect();
    wrapped.push(program);
    wrapped.extend(args);
    ("systemd-run".to_string(), wrapped)
}

#[cfg(test)]
mod tests {
    use super::{accounts_settings_command, escape_sandbox, opens_any_session, query_encode};

    /// kyomei's account notice opens the Claude Accounts settings through the
    /// editor CLI, as the `zed://` settings link Zeo's settings window reads.
    #[test]
    fn the_accounts_settings_open_through_the_editor_cli() {
        let dir = std::env::temp_dir().join(format!("zeo-systray-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        std::fs::write(dir.join("zeo"), b"").expect("fake cli");
        let (program, args) = accounts_settings_command(std::slice::from_ref(&dir));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(program, "zeo");
        assert_eq!(args, vec!["zed://settings/claude_accounts.default"]);
    }

    /// Without an editor CLI the desktop is asked, and it knows Zeo only by
    /// the scheme Zeo registers.
    #[test]
    fn without_an_editor_cli_xdg_open_gets_the_zeo_scheme() {
        let (program, args) = accounts_settings_command(&[]);
        assert_eq!(program, "xdg-open");
        assert_eq!(args, vec!["zeo://settings/claude_accounts.default"]);
    }

    /// Story 050, round 2: an opener that still takes `{session}` -- the KDE
    /// raise script this package ships -- opens a Zeo thread and needs one
    /// behind it; only an opener that never names the session opens any row.
    #[test]
    fn only_an_opener_without_session_opens_any_row() {
        let kde = "/usr/share/zeo-systray/zeo-systray-open-kde.sh {session} {cwd}";
        assert!(!opens_any_session(Some(kde)));
        assert!(opens_any_session(Some("xdg-open {cwd}")));
        assert!(!opens_any_session(None));
        assert!(!opens_any_session(Some("")));
        assert!(!opens_any_session(Some("   ")));
    }

    #[test]
    fn outside_systemd_the_opener_runs_as_given() {
        let (program, args) = escape_sandbox("xdg-open".into(), vec!["zed://x".into()], false);
        assert_eq!(program, "xdg-open");
        assert_eq!(args, vec!["zed://x"]);
    }

    /// The `--` matters: without it an opener whose first token starts with a
    /// dash would be parsed as a systemd-run option.
    #[test]
    fn under_systemd_the_opener_is_wrapped_in_a_transient_unit() {
        let (program, args) = escape_sandbox("xdg-open".into(), vec!["zed://x".into()], true);
        assert_eq!(program, "systemd-run");
        assert_eq!(
            args,
            vec![
                "--user",
                "--collect",
                "--quiet",
                "--",
                "xdg-open",
                "zed://x"
            ]
        );
    }

    /// The substitution is textual, so this pins the shape of the default link
    /// rather than trusting it to stay right by inspection.
    #[test]
    fn the_default_command_builds_the_expected_deep_link() {
        let built = super::DEFAULT_LINK
            .replace("{session}", "abc-123")
            .replace("{cwd_query}", &query_encode("/home/me/project"));
        assert_eq!(built, "zed://agent?session=abc-123&cwd=/home/me/project");
    }

    /// Each of these would end or change the query parameter if left bare:
    /// a space splits nothing here but is not valid in a URL, `&` starts the
    /// next parameter, `+` decodes as a space and `%` as an escape.
    #[test]
    fn the_directory_is_encoded_for_a_query() {
        assert_eq!(
            query_encode("/home/me/my project&co+%/ção"),
            "/home/me/my%20project%26co%2B%25/%C3%A7%C3%A3o"
        );
    }
}
