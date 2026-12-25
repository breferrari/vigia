//! What the footer says, for how long, and what waits for the line.

use std::time::Instant;

use tachyonfx::pattern::{AnyPattern, RadialPattern, SweepPattern};

use super::Shell;
use crate::app::Voice;
use crate::motion::{
    ALERT_ARRIVING, ARRIVED_LINGER, NOTICE_ARRIVING, NOTICE_LINGER, SAID_ARRIVING,
};
use crate::render::voice_style;
use crate::theme::Theme;
use crate::{clipboard, input, motion, notes, post, theme};

/// The alert for what the walk could not read, worded as git warns of it: a
/// folder it left out because it could not be entered, shown with its slash,
/// or an ignore or attributes file.
pub(super) fn unreadable_alert(name: &str) -> String {
    format!("'{name}' could not be read: permission denied")
}

/// The entries of `now` not in `said`, which becomes `now`. `said` is not
/// replaced while the two agree, which is every paint but the one that
/// changes them.
pub(super) fn newly_said<T: Clone + PartialEq>(now: &[T], said: &mut Vec<T>) -> Vec<T> {
    if now == said.as_slice() {
        return Vec::new();
    }
    let before = std::mem::replace(said, now.to_vec());
    now.iter()
        .filter(|name| !before.contains(name))
        .cloned()
        .collect()
}

/// Said when the walk lists no untracked files.
const UNTRACKED_NOT_LISTED: &str = "untracked files not listed";

/// The alert for a rule file that cannot be read: what the pane leaves out
/// because of it.
pub(super) fn rule_alert(rule: &vigia_core::UnreadableRule) -> String {
    let name = &rule.name;
    match &rule.cost {
        vigia_core::RuleCost::Folder(folder) => {
            format!("'{name}' could not be read: '{folder}/' is left out")
        }
        vigia_core::RuleCost::Untracked => {
            format!("'{name}' could not be read: {UNTRACKED_NOT_LISTED}")
        }
        vigia_core::RuleCost::Denied => unreadable_alert(name),
    }
}

/// The alert for untracked files the walk lost, unless a named rule file
/// lost them and says so in its own line.
pub(super) fn untracked_line(why: &str, rules: &[vigia_core::UnreadableRule]) -> Option<String> {
    let caused = rules
        .iter()
        .any(|rule| rule.cost == vigia_core::RuleCost::Untracked);
    (!caused).then(|| format!("{UNTRACKED_NOT_LISTED}: {why}"))
}

/// A failed first walk's message, followed by the alerts for the rule files
/// it could not read.
pub(super) fn with_rules(
    failed: String,
    named: &[vigia_core::UnreadableRule],
    past_cap: bool,
) -> String {
    let mut said = failed;
    for rule in named {
        said = format!("{said}\n{}", rule_alert(rule));
    }
    if past_cap {
        said = format!("{said}\n{RULES_PAST_CAP}");
    }
    said
}

/// What Send says with no note to take.
pub(super) const NOTHING_DUE: &str = "nothing to send";

/// The alert for a rule file the search stopped before finding.
pub(super) const RULES_PAST_CAP: &str = "unreadable ignore file: run git status";

/// The alert for folders a walk could not read that the search did not name.
pub(super) fn more_alert(more: usize) -> String {
    if more == 1 {
        "1 more folder could not be read".to_owned()
    } else {
        format!("{more} more folders could not be read")
    }
}

/// How long the direction arrows stay lit after the last scroll.
pub const SCROLL_LINGER: std::time::Duration = std::time::Duration::from_millis(220);

/// How long a message in `voice` holds the footer, both transitions included.
#[must_use]
pub fn linger_for(voice: Voice) -> std::time::Duration {
    match voice {
        Voice::Said | Voice::Alert => NOTICE_LINGER,
        Voice::Arrived => ARRIVED_LINGER,
    }
}

/// How each voice arrives: the text crossfading into place, glyphs never moving,
/// because revealing characters leaves the line unreadable while it runs. Which
/// colour travels which way, and `None`'s meaning, are §11.1.
#[doc(hidden)]
pub fn arrival(voice: Voice, theme: &Theme) -> Option<tachyonfx::Effect> {
    let from = travels_from(voice, theme)?;
    Some(motion::fading(
        from,
        duration_for(voice),
        travelling(voice),
        false,
    ))
}

/// How each voice leaves: back to the hints' colour, by the road it came. The
/// message stays drawn throughout, or this lands on the hints instead.
#[doc(hidden)]
pub fn departure(voice: Voice, theme: &Theme) -> Option<tachyonfx::Effect> {
    let to = travels_from(voice, theme)?;
    Some(motion::fading(
        to,
        duration_for(voice),
        travelling(voice),
        true,
    ))
}

/// The road each voice's colour takes across the message: a receipt's from the
/// end it was typed at, a warning's from both ends at once, an announcement's
/// all at once, because it is the one nobody is watching arrive.
fn travelling(voice: Voice) -> AnyPattern {
    match voice {
        Voice::Said => SweepPattern::right_to_left(TRAVEL).into(),
        Voice::Arrived => AnyPattern::default(),
        Voice::Alert => RadialPattern::center()
            .with_transition_width(TRAVEL_IN)
            .into(),
    }
}

/// Columns the colour's leading edge is soft over as it crosses the message.
const TRAVEL: u16 = 12;

/// The same, for the warning that resolves from both ends at once.
const TRAVEL_IN: f32 = 10.0;

/// The colour a message travels from, and back to: the hints it replaces.
fn travels_from(voice: Voice, theme: &Theme) -> Option<ratatui::style::Color> {
    theme::contrast(theme.chrome_dim, voice_style(voice, theme))
}

/// How long a voice takes, arriving or leaving. One table: copies drift.
const fn duration_for(voice: Voice) -> std::time::Duration {
    match voice {
        Voice::Said => SAID_ARRIVING,
        Voice::Arrived => NOTICE_ARRIVING,
        Voice::Alert => ALERT_ARRIVING,
    }
}

const NOTICE_KEY: &str = "notice";

/// The least an alert gets when it comes back after a receipt cut in: its
/// arrival and departure are 0.9s of it, and under 1s still is a flash.
const ALERT_RETURN: std::time::Duration = std::time::Duration::from_secs(2);

/// What waits for the footer line: alerts in the order they came, each with the
/// time it is owed, and the latest receipt or announcement.
#[derive(Debug, Default)]
pub(super) struct Waiting {
    alerts: std::collections::VecDeque<(String, std::time::Duration)>,
    notice: Option<(String, Voice)>,
}

/// The line when a message arrives.
#[derive(Debug)]
struct Showing {
    /// The flashed message and what it is still owed, departure included, or
    /// `None` for a standing warning.
    flashed: Option<(String, std::time::Duration)>,
    voice: Voice,
    leaving: bool,
}

/// What a message whose settled time ends at `spent` is still owed at `now`,
/// its departure included.
fn owed(spent: Instant, voice: Voice, now: Instant) -> std::time::Duration {
    (spent + duration_for(voice)).saturating_duration_since(now)
}

/// What an arrival asks of the line.
#[derive(Debug, PartialEq, Eq)]
enum Arrival {
    /// The line is free: show [`Waiting::next`].
    Next,
    /// Send what is showing away, in this voice; [`Waiting::next`] follows.
    Leave(Voice),
    /// The line is taken, and the message waits its turn.
    Wait,
}

impl Waiting {
    /// Take `message` in. An alert is never dropped, and one already showing or
    /// waiting is not taken twice. A receipt cuts in on an alert at once, and the
    /// alert waits first in line with what it had left.
    fn arrive(&mut self, message: String, voice: Voice, showing: Option<Showing>) -> Arrival {
        if voice == Voice::Alert {
            let shown = showing.as_ref().is_some_and(|s| {
                !s.leaving
                    && s.flashed
                        .as_ref()
                        .is_some_and(|(shown, _)| *shown == message)
            });
            if shown || self.alerts.iter().any(|(waiting, _)| *waiting == message) {
                return Arrival::Wait;
            }
            self.alerts.push_back((message, linger_for(Voice::Alert)));
        } else {
            self.notice = Some((message, voice));
        }
        let Some(showing) = showing else {
            return Arrival::Next;
        };
        // With no more than its departure left, its time is up and the next
        // paint sends it away.
        let spent = showing
            .flashed
            .as_ref()
            .is_some_and(|(_, left)| *left <= duration_for(showing.voice));
        if showing.leaving || spent {
            return Arrival::Wait;
        }
        match (showing.voice, showing.flashed) {
            (Voice::Alert, Some((alert, left))) if voice == Voice::Said => {
                self.alerts.push_front((alert, left.max(ALERT_RETURN)));
                Arrival::Leave(Voice::Alert)
            }
            (Voice::Alert, Some(_)) => Arrival::Wait,
            // An announcement is read when the reader looks back, so an alert
            // puts it back in line rather than ending it.
            (Voice::Arrived, Some((announced, _))) if voice == Voice::Alert => {
                self.notice.get_or_insert((announced, Voice::Arrived));
                Arrival::Leave(Voice::Arrived)
            }
            (shown, _) => Arrival::Leave(shown),
        }
    }

    /// Take back advice about the worktree the pane is leaving.
    pub(super) fn leave_worktree(&mut self) {
        if let Some((message, _)) = &mut self.notice {
            *message = post::after_leaving(std::mem::take(message));
        }
    }

    /// What the line shows next and for how long: a receipt first, since it
    /// answers a key, then the oldest alert, then an announcement.
    fn next(&mut self) -> Option<(String, Voice, std::time::Duration)> {
        let receipt = matches!(self.notice, Some((_, Voice::Said)));
        if !receipt && let Some((message, owed)) = self.alerts.pop_front() {
            return Some((message, Voice::Alert, owed));
        }
        self.notice
            .take()
            .map(|(message, voice)| (message, voice, linger_for(voice)))
    }
}

impl Shell {
    /// Write what a gesture asked for, and say so for `NOTICE_LINGER`, which is
    /// what a receipt gets.
    ///
    /// It says **sent** rather than copied, which is honest and not modest on the
    /// escape's route: OSC 52 has no reply and several terminals ship it disabled.
    /// The tmux route has an exit status, so there the word is checked.
    /// A failed write is reported rather than propagated: a draw that fails has taken
    /// the pane with it, but a copy is one a reader can go on watching without.
    pub(super) fn settle_send(&mut self, now: Instant) {
        if let Some(sending) = self.app.take_sending() {
            let said = sending.said;
            let plan = clipboard::plan(
                std::env::var_os("TMUX").as_deref(),
                clipboard::remote(|name| std::env::var_os(name).is_some()),
            );
            let (told, voice) = match clipboard::put(&mut self.session, &sending.text, &plan) {
                Ok(()) => (format!("sent {said} to the clipboard"), Voice::Said),
                Err(e) => (format!("could not send {said}: {e}"), Voice::Alert),
            };
            self.say(told, voice, now);
        }
    }

    /// Take the footer through one frame: retire what is spent, start whatever
    /// was waiting behind it, then write what a gesture asked for. Stating that
    /// order once is what stops the two paths to a paint disagreeing about it.
    pub(super) fn settle_footer(&mut self, now: Instant) {
        self.settle_leaving(now);
        self.settle_send(now);
    }

    /// Retire a spent message and start what replaces it, in the same frame so
    /// there is no gap. The message stays drawn until its departure has run.
    fn settle_leaving(&mut self, now: Instant) {
        if let Some(gone) = self.leaving {
            if now < gone {
                return;
            }
            self.app.clear_flash();
            self.leaving = None;
            self.show_next(now);
            return;
        }
        if !input::settled(self.app.flash_until(), now) {
            return;
        }
        if let Some(voice) = self.app.voice() {
            self.begin_leaving(voice, now);
        }
    }

    /// Say `message`, in the order [`Waiting`] keeps. A message sent away leaves
    /// over its departure, so a change is one thing fading into another rather
    /// than a swap between frames.
    pub(super) fn say(&mut self, message: String, voice: Voice, now: Instant) {
        let showing = self.app.voice().map(|shown| Showing {
            flashed: self
                .app
                .flashed()
                .zip(self.app.flash_until())
                .map(|(message, spent)| (message.to_owned(), owed(spent, shown, now))),
            voice: shown,
            leaving: self.leaving.is_some(),
        });
        match self.waiting.arrive(message, voice, showing) {
            Arrival::Next => self.show_next(now),
            Arrival::Leave(shown) => self.begin_leaving(shown, now),
            Arrival::Wait => {}
        }
    }

    /// Put what waits first on the line, if anything does.
    fn show_next(&mut self, now: Instant) {
        if let Some((message, voice, linger)) = self.waiting.next() {
            self.show(message, voice, linger, now);
        }
    }

    /// Send what is on the line away, over the frames its voice takes.
    fn begin_leaving(&mut self, voice: Voice, now: Instant) {
        if let Some(effect) = departure(voice, &self.theme) {
            self.notice_effects
                .add_unique_effect(NOTICE_KEY.to_owned(), effect);
        }
        self.leaving = Some(now + duration_for(voice));
    }

    /// Put `message` on the footer now, in `voice`, and arm its arrival.
    ///
    /// The one place a notice is armed, so the one place its effect is.
    fn show(&mut self, message: String, voice: Voice, linger: std::time::Duration, now: Instant) {
        self.leaving = None;
        if let Some(narrow) = notes::ended_narrow(&message) {
            self.app.flash_narrow(message.clone(), narrow.to_owned());
        } else if let Some((narrow, press)) = post::shown(&message) {
            self.app.flash_narrow(message.clone(), narrow.to_owned());
            self.app.point_at_claude(press);
        }
        // The departure comes out of the linger, so it is the whole of the time.
        let spent = now + linger.saturating_sub(duration_for(voice));
        self.app.flash(message, spent, voice);
        if let Some(effect) = arrival(voice, &self.theme) {
            self.notice_effects
                .add_unique_effect(NOTICE_KEY.to_owned(), effect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::time::Duration;

    const FULL: Duration = NOTICE_LINGER;

    fn on(message: &str, voice: Voice, left: u64) -> Option<Showing> {
        Some(Showing {
            flashed: Some((message.to_owned(), Duration::from_secs(left))),
            voice,
            leaving: false,
        })
    }

    fn leaving() -> Option<Showing> {
        Some(Showing {
            flashed: Some(("gone".to_owned(), Duration::ZERO)),
            voice: Voice::Said,
            leaving: true,
        })
    }

    fn said(waiting: &mut Waiting) -> Vec<(String, Voice, Duration)> {
        std::iter::from_fn(|| waiting.next()).collect()
    }

    fn line(rows: &[(&str, Voice, Duration)]) -> Vec<(String, Voice, Duration)> {
        rows.iter()
            .map(|(m, v, d)| ((*m).to_owned(), *v, *d))
            .collect()
    }

    #[test]
    fn alert_over_notice() {
        let mut waiting = Waiting::default();
        let asked = waiting.arrive("A".into(), Voice::Alert, on("copied", Voice::Said, 3));
        assert_eq!(
            asked,
            Arrival::Leave(Voice::Said),
            "an alert waited behind a receipt"
        );
        assert_eq!(said(&mut waiting), line(&[("A", Voice::Alert, FULL)]));
    }

    #[test]
    fn notice_over_alert() {
        let mut waiting = Waiting::default();
        let asked = waiting.arrive("copied".into(), Voice::Said, on("A", Voice::Alert, 3));
        assert_eq!(
            asked,
            Arrival::Leave(Voice::Alert),
            "a receipt waited behind an alert"
        );
        assert_eq!(
            said(&mut waiting),
            line(&[
                ("copied", Voice::Said, linger_for(Voice::Said)),
                ("A", Voice::Alert, Duration::from_secs(3)),
            ]),
            "the receipt did not answer first, or the alert lost what it had left"
        );
    }

    #[test]
    fn leaving_alert_then_notice() {
        let mut waiting = Waiting::default();
        assert_eq!(
            waiting.arrive("A".into(), Voice::Alert, leaving()),
            Arrival::Wait
        );
        assert_eq!(
            waiting.arrive("copied".into(), Voice::Said, leaving()),
            Arrival::Wait
        );
        assert_eq!(
            said(&mut waiting),
            line(&[
                ("copied", Voice::Said, linger_for(Voice::Said)),
                ("A", Voice::Alert, FULL),
            ]),
            "an alert said while the line was leaving was lost"
        );
    }

    #[test]
    fn leaving_notice_then_alert() {
        let mut waiting = Waiting::default();
        waiting.arrive("copied".into(), Voice::Said, leaving());
        waiting.arrive("A".into(), Voice::Alert, leaving());
        assert_eq!(
            said(&mut waiting),
            line(&[
                ("copied", Voice::Said, linger_for(Voice::Said)),
                ("A", Voice::Alert, FULL),
            ])
        );
    }

    #[test]
    fn alert_over_alert() {
        let mut waiting = Waiting::default();
        let asked = waiting.arrive("A2".into(), Voice::Alert, on("A1", Voice::Alert, 3));
        assert_eq!(asked, Arrival::Wait, "an alert cut another short");
        assert_eq!(said(&mut waiting), line(&[("A2", Voice::Alert, FULL)]));
    }

    #[test]
    fn leaving_two_alerts() {
        let mut waiting = Waiting::default();
        waiting.arrive("A1".into(), Voice::Alert, leaving());
        waiting.arrive("A2".into(), Voice::Alert, leaving());
        assert_eq!(
            said(&mut waiting),
            line(&[("A1", Voice::Alert, FULL), ("A2", Voice::Alert, FULL)]),
            "the first of two alerts was lost"
        );
    }

    #[test]
    fn same_alert_once() {
        let mut waiting = Waiting::default();
        assert_eq!(
            waiting.arrive("A".into(), Voice::Alert, on("A", Voice::Alert, 3)),
            Arrival::Wait
        );
        waiting.arrive("B".into(), Voice::Alert, leaving());
        waiting.arrive("B".into(), Voice::Alert, leaving());
        assert_eq!(said(&mut waiting), line(&[("B", Voice::Alert, FULL)]));
    }

    #[test]
    fn notice_over_notice() {
        let mut waiting = Waiting::default();
        let asked = waiting.arrive("sent".into(), Voice::Said, on("copied", Voice::Said, 3));
        assert_eq!(asked, Arrival::Leave(Voice::Said));
        assert_eq!(
            said(&mut waiting),
            line(&[("sent", Voice::Said, linger_for(Voice::Said))])
        );
    }

    #[test]
    fn notices_over_suspended() {
        let mut waiting = Waiting::default();
        waiting.arrive("copied".into(), Voice::Said, on("A", Voice::Alert, 3));
        let first = waiting.next();
        assert_eq!(first.map(|(m, ..)| m).as_deref(), Some("copied"));
        let asked = waiting.arrive("sent".into(), Voice::Said, on("copied", Voice::Said, 2));
        assert_eq!(asked, Arrival::Leave(Voice::Said));
        assert_eq!(
            said(&mut waiting),
            line(&[
                ("sent", Voice::Said, linger_for(Voice::Said)),
                ("A", Voice::Alert, Duration::from_secs(3)),
            ]),
            "a second receipt lost the alert that was waiting"
        );
    }

    #[test]
    fn alert_while_suspended() {
        let mut waiting = Waiting::default();
        waiting.arrive("copied".into(), Voice::Said, on("A1", Voice::Alert, 3));
        waiting.next();
        let asked = waiting.arrive("A2".into(), Voice::Alert, on("copied", Voice::Said, 2));
        assert_eq!(asked, Arrival::Leave(Voice::Said));
        assert_eq!(
            said(&mut waiting),
            line(&[
                ("A1", Voice::Alert, Duration::from_secs(3)),
                ("A2", Voice::Alert, FULL),
            ]),
            "the suspended alert did not come back before the new one"
        );
    }

    #[test]
    fn return_floor() {
        let mut waiting = Waiting::default();
        let little = Some(Showing {
            flashed: Some(("A".to_owned(), Duration::from_millis(600))),
            voice: Voice::Alert,
            leaving: false,
        });
        waiting.arrive("copied".into(), Voice::Said, little);
        waiting.next();
        assert_eq!(
            waiting.next(),
            Some(("A".to_owned(), Voice::Alert, ALERT_RETURN)),
            "an alert with almost nothing left came back as a flash"
        );
    }

    #[test]
    fn arrived_waits() {
        let mut waiting = Waiting::default();
        let asked = waiting.arrive("note".into(), Voice::Arrived, on("A", Voice::Alert, 3));
        assert_eq!(asked, Arrival::Wait, "an announcement cut an alert short");
        waiting.arrive("B".into(), Voice::Alert, leaving());
        assert_eq!(
            said(&mut waiting),
            line(&[
                ("B", Voice::Alert, FULL),
                ("note", Voice::Arrived, linger_for(Voice::Arrived)),
            ])
        );
    }

    #[test]
    fn alert_over_arrived() {
        let mut waiting = Waiting::default();
        let asked = waiting.arrive("A".into(), Voice::Alert, on("update", Voice::Arrived, 50));
        assert_eq!(asked, Arrival::Leave(Voice::Arrived));
        assert_eq!(
            said(&mut waiting),
            line(&[
                ("A", Voice::Alert, FULL),
                ("update", Voice::Arrived, linger_for(Voice::Arrived)),
            ]),
            "an alert ended an announcement for good"
        );
    }

    #[test]
    fn receipt_over_arrived() {
        let mut waiting = Waiting::default();
        let asked = waiting.arrive(
            "copied".into(),
            Voice::Said,
            on("update", Voice::Arrived, 50),
        );
        assert_eq!(
            asked,
            Arrival::Leave(Voice::Arrived),
            "a receipt waited behind an announcement"
        );
        assert_eq!(
            said(&mut waiting),
            line(&[("copied", Voice::Said, linger_for(Voice::Said))])
        );
    }

    #[test]
    fn spent_alert() {
        let mut waiting = Waiting::default();
        let spent = Some(Showing {
            flashed: Some(("A".to_owned(), ALERT_ARRIVING)),
            voice: Voice::Alert,
            leaving: false,
        });
        assert_eq!(
            waiting.arrive("copied".into(), Voice::Said, spent),
            Arrival::Wait
        );
        assert_eq!(
            said(&mut waiting),
            line(&[("copied", Voice::Said, linger_for(Voice::Said))]),
            "an alert whose time was up came back"
        );
    }

    #[test]
    fn owed_time() {
        let now = Instant::now();
        let spent = now + Duration::from_secs(2);
        assert_eq!(
            owed(spent, Voice::Alert, now),
            Duration::from_secs(2) + ALERT_ARRIVING,
            "the departure was not counted in what the alert is owed"
        );
        assert_eq!(
            owed(now, Voice::Alert, now + ALERT_ARRIVING * 2),
            Duration::ZERO
        );
    }

    #[test]
    fn left_worktree() {
        let mut waiting = Waiting::default();
        let connect = "saved · press m to connect Claude Code";
        waiting.arrive(connect.into(), Voice::Said, leaving());
        waiting.arrive("A".into(), Voice::Alert, leaving());
        waiting.leave_worktree();
        let left: Vec<String> = said(&mut waiting).into_iter().map(|it| it.0).collect();
        assert_eq!(left, ["saved, but no agent got it", "A"]);
    }

    #[test]
    fn no_cap() {
        let mut waiting = Waiting::default();
        for n in 0..10 {
            waiting.arrive(format!("A{n}"), Voice::Alert, leaving());
        }
        assert_eq!(said(&mut waiting).len(), 10, "an alert was dropped");
    }

    #[test]
    fn standing_warning() {
        let mut waiting = Waiting::default();
        let standing = Some(Showing {
            flashed: None,
            voice: Voice::Alert,
            leaving: false,
        });
        let asked = waiting.arrive("copied".into(), Voice::Said, standing);
        assert_eq!(asked, Arrival::Leave(Voice::Alert));
        assert_eq!(
            said(&mut waiting),
            line(&[("copied", Voice::Said, linger_for(Voice::Said))]),
            "a standing warning was queued as if it were flashed"
        );
    }

    #[test]
    fn unreadable_words() {
        assert_eq!(
            super::unreadable_alert("deep/a/"),
            "'deep/a/' could not be read: permission denied"
        );
        assert_eq!(
            super::unreadable_alert("sub/.gitignore"),
            "'sub/.gitignore' could not be read: permission denied"
        );
        assert_eq!(super::more_alert(1), "1 more folder could not be read");
        use vigia_core::{RuleCost, UnreadableRule};
        let rule = |name: &str, cost| UnreadableRule {
            name: name.to_owned(),
            cost,
        };
        assert_eq!(
            super::with_rules(
                "walk failed".to_owned(),
                &[rule("sub/.gitattributes", RuleCost::Denied)],
                false
            ),
            "walk failed\n'sub/.gitattributes' could not be read: permission denied"
        );
        assert_eq!(
            super::with_rules("walk failed".to_owned(), &[], true),
            "walk failed\nunreadable ignore file: run git status"
        );
        assert_eq!(
            super::with_rules("walk failed".to_owned(), &[], false),
            "walk failed"
        );
        let left_out = rule("sub/.gitattributes", RuleCost::Folder("sub".to_owned()));
        assert_eq!(
            super::rule_alert(&left_out),
            "'sub/.gitattributes' could not be read: 'sub/' is left out"
        );
        let ignore = rule("sub/.gitignore", RuleCost::Untracked);
        assert_eq!(
            super::rule_alert(&ignore),
            "'sub/.gitignore' could not be read: untracked files not listed"
        );
        assert_eq!(
            super::rule_alert(&rule(".gitattributes", RuleCost::Denied)),
            "'.gitattributes' could not be read: permission denied"
        );
        // The generic line goes only when a named file is the cause.
        assert_eq!(super::untracked_line("why", &[ignore]), None);
        assert_eq!(
            super::untracked_line("why", &[left_out]),
            Some("untracked files not listed: why".to_owned())
        );
        assert_eq!(super::more_alert(3), "3 more folders could not be read");
    }
}
