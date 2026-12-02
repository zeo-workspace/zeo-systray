//! Account notices from kyomei: an account Zeo logs its agents in with needs a
//! login. Shown as a popup, a history row and a tray row of its own until the
//! operator clicks it or a day passes -- kyomei repeats the notice daily while
//! the account stays broken, so a row that outlived that would be stale.
//!
//! A child of `state`, so it uses the same private history writer as tasks,
//! jails and events.

use std::time::{Duration, SystemTime};

use super::{Notification, TrayState};
use crate::protocol::{AccountNeedsLogin, LoginReason};

/// How long an alert row stays without a fresh notice: kyomei's day between
/// notices, plus an hour for its ten-minute timer to come round.
pub const ACCOUNT_ALERT_TTL: Duration = Duration::from_secs(25 * 3_600);

/// One account that needs the operator, as the tray shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountAlert {
    pub number: u32,
    pub alias: Option<String>,
    pub reason: LoginReason,
    pub at: SystemTime,
}

impl AccountAlert {
    /// `Claude account 2 (work)`, or without the alias when there is none.
    pub fn name(&self) -> String {
        match self.alias.as_deref().filter(|alias| !alias.is_empty()) {
            Some(alias) => format!("Claude account {} ({alias})", self.number),
            None => format!("Claude account {}", self.number),
        }
    }

    /// The tray row and the popup's title.
    pub fn menu_label(&self) -> String {
        match self.reason {
            LoginReason::Refused => format!("{} needs login", self.name()),
            LoginReason::RenewalFailing => format!("{} cannot renew", self.name()),
        }
    }
}

impl TrayState {
    /// Folds in an account notice: the row is added or refreshed, the history
    /// records it, and the popup offers the Claude Accounts settings.
    pub fn apply_account(&mut self, notice: AccountNeedsLogin) -> Option<Notification> {
        self.apply_account_at(notice, SystemTime::now())
    }

    pub(crate) fn apply_account_at(
        &mut self,
        notice: AccountNeedsLogin,
        now: SystemTime,
    ) -> Option<Notification> {
        let alert = AccountAlert {
            number: notice.number,
            alias: notice.alias.clone(),
            reason: notice.reason(),
            at: now,
        };
        let (body, icon, history) = match alert.reason {
            LoginReason::Refused => (
                "Its login was refused. Log in again in Zeo's Claude Accounts settings, or with: kyomei add",
                "dialog-error",
                "needs login",
            ),
            LoginReason::RenewalFailing => (
                "Renewing it keeps failing and its token expires within 30 minutes. Check the network, or log in again.",
                "dialog-warning",
                "cannot renew",
            ),
        };
        let notification = Notification {
            summary: alert.menu_label(),
            body: body.into(),
            icon,
            // Every agent on this account stops when the token runs out, and
            // only a person can log in: the popup waits for one.
            critical: true,
            history_summary: history.into(),
            history_label: alert.name(),
            session_id: String::new(),
            cwd: String::new(),
            openable: false,
            open_button: false,
            opens_settings: true,
        };
        self.accounts.insert(alert.number, alert);
        self.record(&notification);
        // Same rule as every other notice: muting silences the popup, never
        // the record -- and here, never the row.
        (!self.muted).then_some(notification)
    }

    /// The live alerts, by account number.
    pub fn account_alerts(&self) -> Vec<&AccountAlert> {
        self.account_alerts_at(SystemTime::now())
    }

    pub(crate) fn account_alerts_at(&self, now: SystemTime) -> Vec<&AccountAlert> {
        self.accounts
            .values()
            // A notice from the future (a clock stepped back) stays live.
            .filter(|alert| match now.duration_since(alert.at) {
                Ok(age) => age < ACCOUNT_ALERT_TTL,
                Err(_) => true,
            })
            .collect()
    }

    /// The operator acted on the row: it goes until kyomei says otherwise.
    pub fn dismiss_account(&mut self, number: u32) {
        self.accounts.remove(&number);
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use super::ACCOUNT_ALERT_TTL;
    use crate::protocol::{AccountNeedsLogin, LoginReason};
    use crate::state::{SessionStatus, TrayState};

    fn notice(number: u32, alias: Option<&str>, reason: &str) -> AccountNeedsLogin {
        AccountNeedsLogin {
            number,
            alias: alias.map(str::to_owned),
            reason: reason.into(),
        }
    }

    #[test]
    fn a_refused_account_notifies_offers_settings_and_shows_a_row() {
        let mut state = TrayState::default();
        let notification = state
            .apply_account(notice(2, Some("work"), "refused"))
            .expect("notifies");
        assert_eq!(notification.summary, "Claude account 2 (work) needs login");
        assert!(notification.critical, "a person has to log in");
        assert!(notification.opens_settings);
        assert!(!notification.open_button, "there is no thread to open");
        assert_eq!(state.history.len(), 1);
        assert_eq!(state.history[0].label, "Claude account 2 (work)");
        let rows = state.account_alerts();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].menu_label(), "Claude account 2 (work) needs login");
    }

    #[test]
    fn a_renewal_failing_account_reads_cannot_renew_and_no_alias_reads_the_number() {
        let mut state = TrayState::default();
        let notification = state
            .apply_account(notice(3, None, "renewal_failing"))
            .expect("notifies");
        assert_eq!(notification.summary, "Claude account 3 cannot renew");
        assert_eq!(
            state.account_alerts()[0].reason,
            LoginReason::RenewalFailing
        );
    }

    #[test]
    fn an_alert_turns_the_icon_to_needs_you_even_with_no_session() {
        let mut state = TrayState::default();
        assert_eq!(state.aggregate(), SessionStatus::Done);
        state.apply_account(notice(1, None, "refused"));
        assert_eq!(state.aggregate(), SessionStatus::NeedsYou);
    }

    #[test]
    fn a_second_notice_refreshes_the_row_instead_of_adding_one() {
        let mut state = TrayState::default();
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_900_000_000);
        state.apply_account_at(notice(1, Some("a"), "renewal_failing"), t0);
        state.apply_account_at(
            notice(1, Some("a"), "refused"),
            t0 + Duration::from_secs(60),
        );
        let rows = state.account_alerts_at(t0 + Duration::from_secs(120));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].reason, LoginReason::Refused);
    }

    #[test]
    fn a_row_expires_after_a_day_and_goes_when_dismissed() {
        let mut state = TrayState::default();
        let t0 = SystemTime::UNIX_EPOCH + Duration::from_secs(1_900_000_000);
        state.apply_account_at(notice(1, None, "refused"), t0);
        state.apply_account_at(notice(2, None, "refused"), t0);
        assert_eq!(state.account_alerts_at(t0 + ACCOUNT_ALERT_TTL).len(), 0);
        assert_eq!(
            state
                .account_alerts_at(t0 + Duration::from_secs(3_600))
                .len(),
            2
        );
        state.dismiss_account(1);
        let rows = state.account_alerts_at(t0);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].number, 2);
    }

    #[test]
    fn muting_silences_the_popup_but_keeps_the_row_and_the_record() {
        let mut state = TrayState {
            muted: true,
            ..TrayState::default()
        };
        assert!(state.apply_account(notice(1, None, "refused")).is_none());
        assert_eq!(state.history.len(), 1);
        assert_eq!(state.account_alerts().len(), 1);
    }
}
