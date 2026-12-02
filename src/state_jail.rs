//! Jail notices (Zeo 0.39.0, patch `0225`): a connection an agent's jail
//! refused, folded into the history and shown as a popup.
//!
//! A child of `state`, so it uses the same private history writer as tasks and
//! events.

use super::{Notification, TrayState};
use crate::protocol::{JailNotice, JailNoticeKind};

impl TrayState {
    /// Folds in a jail notice. Like a task outcome it is history, not a session
    /// transition; unlike one, the operator has something to decide -- allow the
    /// host for the project or not -- so the popup offers the thread when Zeo
    /// named one.
    pub fn apply_jail(&mut self, notice: JailNotice) -> Option<Notification> {
        let JailNoticeKind::Blocked = notice.jail;
        let target = format!("{}:{}", notice.host, notice.port);
        let attempts = if notice.count == 1 {
            String::from("1 attempt")
        } else {
            format!("{} attempts", notice.count)
        };
        let has_thread = !notice.session_id.is_empty();
        let notification = Notification {
            summary: format!("Jail blocked {target} — {}", notice.project),
            body: format!("{attempts} · {}", notice.reason),
            icon: "dialog-warning",
            // The agent goes on without the host; nobody is blocked waiting.
            critical: false,
            history_summary: format!("blocked {target} ({attempts})"),
            history_label: notice.project.clone(),
            session_id: notice.session_id,
            cwd: notice.cwd,
            openable: has_thread,
            // The decision lives in the thread's card: offer to open it.
            open_button: has_thread,
            opens_settings: false,
        };
        self.record(&notification);
        (!self.muted).then_some(notification)
    }
}

#[cfg(test)]
mod tests {
    use crate::protocol::{JailNotice, JailNoticeKind};
    use crate::state::TrayState;

    fn notice(session: &str, count: u32) -> JailNotice {
        JailNotice {
            jail: JailNoticeKind::Blocked,
            session_id: session.into(),
            cwd: "/w/app".into(),
            project: "app".into(),
            host: "example.com".into(),
            port: 443,
            count,
            reason: "not-in-allowlist".into(),
        }
    }

    #[test]
    fn a_blocked_host_notifies_and_is_recorded() {
        let mut state = TrayState::default();
        let notification = state.apply_jail(notice("s1", 3)).expect("notifies");
        assert_eq!(notification.summary, "Jail blocked example.com:443 — app");
        assert_eq!(notification.body, "3 attempts · not-in-allowlist");
        assert!(notification.open_button, "the decision is in the thread");
        assert!(!notification.critical);
        assert_eq!(state.history.len(), 1);
        assert_eq!(
            state.history[0].summary,
            "blocked example.com:443 (3 attempts)"
        );
    }

    #[test]
    fn one_attempt_reads_singular_and_no_thread_offers_no_button() {
        let mut state = TrayState::default();
        let notification = state.apply_jail(notice("", 1)).expect("notifies");
        assert_eq!(notification.body, "1 attempt · not-in-allowlist");
        assert!(!notification.open_button);
        assert!(!notification.openable);
    }

    #[test]
    fn muting_silences_the_popup_but_keeps_the_record() {
        let mut state = TrayState {
            muted: true,
            ..TrayState::default()
        };
        assert!(state.apply_jail(notice("s1", 2)).is_none());
        assert_eq!(state.history.len(), 1);
    }
}
