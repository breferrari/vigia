//! The config menu's changes and the file they are kept in.

use std::path::PathBuf;
use std::time::Instant;

use vigia_core::Worktree;

use super::Shell;
use super::wake::Wake;
use crate::app::Voice;
use crate::config::Config;
use crate::input::Action;
use crate::{VERSION, config, menu, pictures, update};

impl Shell {
    /// Esc, or a press anywhere outside the box: the keys are the pane's again
    /// now, and the rows stay drawn while the entrance plays backwards.
    /// Apply one of the menu's own actions, which move nothing and read no height.
    pub(super) fn apply_menu(
        &mut self,
        action: Action,
        frame: &mut vigia_core::Frame,
        worktree: &Worktree,
    ) {
        // The height is not read by any of them, and asking for one would walk the
        // diff to answer a question about a box drawn over it.
        if let Err(e) = self.apply(action, frame, worktree, 0) {
            self.app.warn(e.to_string());
        }
    }

    /// Flip a row, and arm the receipt a three-character word needs.
    ///
    /// The cell is armed before the action rather than after it, so the effect runs
    /// over the row the reader aimed at even when flipping it moves the caret.
    pub(super) fn flip_menu(
        &mut self,
        action: Action,
        frame: &mut vigia_core::Frame,
        worktree: &Worktree,
    ) {
        let before = self.app.settings();
        let was = self.app.config();
        self.apply_menu(action, frame, worktree);
        let (wanted, append) = self.app.menu_writes(&was);
        if !wanted.is_empty() {
            self.save(&wanted, append);
        }
        if self.app.take_cleanup() {
            self.clean_config();
        }
        if self.app.take_claude() {
            self.ask_claude(worktree, true);
        }
        let after = self.app.settings();
        self.settings_moved(before, frame);
        // A pointer can land on the rule and the air around it, and a receipt over a
        // cell that did not change is a receipt for nothing.
        if after == before {
            return;
        }
        self.arm_receipt();
    }

    /// Count the lines of the reader's file this version does not use, for the
    /// cleanup row. A file that is missing or will not read has none.
    pub(super) fn count_unused(&mut self) {
        let source = self
            .config_path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .unwrap_or_default();
        self.app
            .set_unused(config::unused_in(&source).map_err(|why| why.to_string()));
    }

    /// Remove the lines of the reader's file this version does not use, and say
    /// how many went.
    fn clean_config(&mut self) {
        let removed = match &self.config_path {
            Some(path) => self.file.clean(path),
            None => Ok(0),
        };
        match removed {
            Ok(removed) => {
                let said = if removed == 0 {
                    "nothing to remove".to_owned()
                } else {
                    format!("removed {} from config", menu::lines(removed))
                };
                self.say(said, Voice::Said, Instant::now());
                self.app.set_unused(Ok(0));
            }
            Err(alert) => {
                if let Some(alert) = alert {
                    self.app.warn(alert);
                }
                self.count_unused();
            }
        }
    }

    /// Write `wanted` into the reader's own file, on the change rather than on exit:
    /// the process can be ended in ways it runs no code for.
    ///
    /// A refusal keeps the change for the session and says so once for each cause in
    /// a row, as [`config::alert`] decides.
    fn save(&mut self, wanted: &[(&str, &str)], append: bool) {
        let alert = match &self.config_path {
            Some(path) => self.file.write(path, wanted, append),
            None => self.file.wrote(
                wanted,
                Err(config::ConfigError::Unwritable {
                    path: PathBuf::from(config::CONFIG_FILE),
                    why: "no home directory".to_owned(),
                }),
            ),
        };
        let landed = alert.is_none() && self.config_path.is_some();
        if let Some(alert) = alert {
            self.app.warn(alert);
        }
        // A write replaces a word the file had, which can be one this version
        // does not read.
        self.count_unused();
        // The first write made the folder, so there is something to watch.
        if landed && (!self.config_armed || self.config_rearm()) {
            self.watch_config(Instant::now());
        }
    }

    /// What follows a change of settings beyond the pane's own state: the picture
    /// protocol, and the update check.
    fn settings_moved(&mut self, before: crate::menu::Settings, frame: &mut vigia_core::Frame) {
        let after = self.app.settings();
        if after.protocol != before.protocol {
            let protocol = self.use_protocol(frame);
            self.pictures.repick(protocol);
        }
        if after.updates && !before.updates {
            self.ask_update();
        }
    }

    /// Whether the config watch waits for the file's folder to be made, or is on a
    /// folder that is gone, so it has to be armed again.
    fn config_rearm(&self) -> bool {
        let Some(watch) = &self.config_watch else {
            return false;
        };
        let folder = self
            .config_path
            .as_deref()
            .and_then(std::path::Path::parent);
        watch.waiting() || watch.lost() || folder.is_some_and(|folder| !folder.is_dir())
    }

    /// Watch the reader's config file, from its folder or the one above it.
    pub(super) fn watch_config(&mut self, now: Instant) {
        let Some(path) = &self.config_path else {
            return;
        };
        let tx = self.wakes.clone();
        match vigia_core::watch_file(path, move || {
            let _ = tx.send(Wake::Config);
        }) {
            Ok(watch) => {
                let _ = self.file.armed(Ok(()));
                self.config_armed = watch.is_some();
                // A save between the last read and the arm has no event of its own.
                self.config_stale |= self.config_armed;
                self.config_watch = watch;
            }
            Err(e) => {
                self.config_armed = true;
                if let Some(alert) = self.file.armed(Err(e.to_string())) {
                    self.say(alert, Voice::Alert, now);
                }
            }
        }
    }

    /// Read the config file back if a wake said it changed or a read caught it
    /// mid-save, and take what the reader changed in it.
    pub(super) fn settle_config(&mut self, frame: &mut vigia_core::Frame, now: Instant) {
        if self.config_stale && self.config_rearm() {
            self.watch_config(now);
        }
        let due = self.file.due().is_some_and(|at| at <= now);
        if !std::mem::take(&mut self.config_stale) && !due {
            return;
        }
        let Some(path) = &self.config_path else {
            return;
        };
        match self.file.read(path, now) {
            config::Reread::Quiet => {}
            config::Reread::Alert(alert) => self.app.warn(alert),
            config::Reread::Adopt { to, keys } => self.adopt_file(&to, &keys, frame),
        }
        // An edit that adds or removes an unused line changes no setting.
        if self.app.menu_open() {
            self.count_unused();
        }
    }

    /// Take `to`'s value for each of `keys`, as the file now says it.
    fn adopt_file(&mut self, to: &Config, keys: &[&str], frame: &mut vigia_core::Frame) {
        let before = self.app.settings();
        // Before the rest, so a `staged` change below walks with the new pattern.
        let hidden = keys.contains(&"hide");
        if hidden {
            self.hide.clone_from(&to.hide);
            self.counter = None;
            frame.hide(to.hide.clone());
            if let Some(hider) = &self.hider {
                hider.hide(to.hide.clone());
            }
            if let Some(others) = &self.others {
                others.hide(to.hide.clone());
            }
            self.places_stale = true;
            self.elsewhere_stale = true;
        }
        if let Err(e) = self.app.adopt(to, |key| keys.contains(&key), frame, 0) {
            self.app.warn(e.to_string());
        }
        // The one key whose taking can fail: a refused walk is tried again on the
        // next read rather than left behind the file.
        if keys.contains(&"staged") && self.app.settings().staged != to.staged {
            self.file.refused("staged", &self.app.config());
        }
        // What the walk keeps changed, and no event says so.
        if hidden
            && self.app.settings().staged == before.staged
            && let Err(e) = frame.advance()
        {
            self.walk_failed(frame, &e);
        }
        self.settings_moved(before, frame);
    }

    /// The protocol the menu's row names, with the pane told whether it draws
    /// pictures and SVG with it.
    pub(super) fn use_protocol(
        &mut self,
        frame: &mut vigia_core::Frame,
    ) -> ratatui_image::picker::ProtocolType {
        let auto = pictures::detected(self.answer, &|key: &str| std::env::var(key).ok());
        let protocol = pictures::named(self.app.settings().protocol).unwrap_or(auto);
        let drawn = pictures::drawn(self.truecolour, protocol);
        self.app
            .detected_protocol(pictures::Picked::of(self.truecolour, auto));
        self.app.draw_pictures(drawn);
        frame.draw_svg(drawn);
        protocol
    }

    /// Ask the registry for a newer version, once a session.
    pub(super) fn ask_update(&mut self) {
        let tx = self.wakes.clone();
        update::once(&mut self.update_asked, || {
            update::watch(
                || update::check(VERSION),
                move |version| {
                    let _ = tx.send(Wake::Update(version));
                },
            );
        });
    }
}
