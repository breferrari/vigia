//! The history list's reads and `b`'s branch point, taken off the loop thread.
//!
//! Pages come from one thread and the branch point and the named rows' facts
//! from another, so a branch point that takes a second holds no commit back.
//! Neither thread is ever joined, so quitting waits for neither.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use vigia_core::{Frame, HeadPage, Landmark, Page, Standing, Worktree};

use crate::app::App;
use crate::positions::{self, Facts};

/// How long a first draw waits: the list's for its first page and branch point,
/// and a pane's that returns to its branch point.
pub const HOLD: Duration = Duration::from_millis(50);

/// What the facts are counted under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Under {
    /// Whether the staged run is drawn.
    pub staged: bool,
    /// The paths the pane hides.
    pub hide: Option<vigia_core::Hidden>,
    /// Whether an SVG is drawn as a picture.
    pub svg: bool,
}

/// The frame the pane drew last.
#[derive(Debug, Clone)]
pub struct Here {
    /// Where the pane stands.
    pub standing: Standing,
    /// What the header says of it.
    pub drawn: Option<Facts>,
    /// What it was counted under.
    pub under: Under,
    /// Commits to a page: the pane's height, not the box's, which is as short
    /// as the rows it already holds.
    pub page: usize,
}

impl Here {
    const fn is_current(&self) -> bool {
        matches!(self.standing, Standing::Current)
    }
}

/// Which list and which opening of it an ask was made for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    list: u64,
    opening: u64,
}

#[derive(Debug)]
enum PageAsk {
    Head(usize),
    /// The page after this commit.
    More(Landmark, usize),
    /// Close the repository, and the walk kept in it.
    Drop,
}

#[derive(Debug)]
enum RunAsk {
    Count {
        /// The branch point, where the pane already has it.
        point: Option<Standing>,
        /// Whether the pane stands on the current state.
        current: bool,
        under: Under,
    },
    /// The branch point alone, for `b`.
    Point,
    /// Close the repository, and the frame kept on it.
    Drop,
}

#[derive(Debug)]
enum Read {
    Head(Result<HeadPage, String>),
    More(Result<Page, String>),
    /// The branch point this ask resolved, or why there is none.
    Point(Result<Standing, String>),
    Facts(Standing, Option<Facts>),
    /// The last answer to a [`RunAsk`].
    Done,
}

/// A first draw waiting for its first page and branch point.
#[derive(Debug, Clone, Copy)]
struct Hold {
    until: Instant,
    paged: bool,
    pointed: bool,
}

/// Where `b`'s wait for the branch point is.
#[derive(Debug, Default, PartialEq, Eq)]
enum Wait {
    #[default]
    Idle,
    Asked,
    Refused(String),
}

/// The reads the open history list and `b` have asked for, and what came back.
#[derive(Debug)]
pub struct Pager {
    pages: Sender<(Stamp, PageAsk)>,
    runs: Sender<(Stamp, RunAsk)>,
    answers: Receiver<(Stamp, Read)>,
    now: Stamp,
    open: bool,
    /// One ask of each kind is out at a time, so rows and walk cannot cross.
    page_out: bool,
    run_out: bool,
    wait: Wait,
    /// Answers taken off the channel ahead of the list's next sync.
    arrived: VecDeque<(Stamp, Read)>,
    head_owed: bool,
    more_owed: bool,
    run_owed: bool,
    /// The named rows' facts are to be taken from the header again.
    fill_owed: bool,
    hold: Option<Hold>,
    under: Option<Under>,
}

impl Pager {
    /// Two idle threads reading `workdir`, each on its own open of it. `wake` is
    /// called after each answer.
    #[must_use]
    pub fn start(workdir: PathBuf, wake: impl Fn() + Clone + Send + 'static) -> Self {
        let (pager, ends) = Self::wired();
        let (pages, runs, answers) = (ends.pages, ends.runs, ends.answers);
        let (dir, told, woken) = (workdir.clone(), answers.clone(), wake.clone());
        let _ = std::thread::Builder::new()
            .name("vigia-pages".to_owned())
            .spawn(move || {
                read_pages(&dir, &pages, &|answer| {
                    let sent = told.send(answer).is_ok();
                    woken();
                    sent
                });
            });
        let _ = std::thread::Builder::new()
            .name("vigia-runs".to_owned())
            .spawn(move || {
                read_runs(&workdir, &runs, &|answer| {
                    // `Done` follows at once, and its wake serves both.
                    let alone = !matches!(answer.1, Read::Facts(..));
                    let sent = answers.send(answer).is_ok();
                    if alone {
                        wake();
                    }
                    sent
                });
            });
        pager
    }

    fn wired() -> (Self, Ends) {
        let (pages, pages_asked) = mpsc::channel();
        let (runs, runs_asked) = mpsc::channel();
        let (answer, answers) = mpsc::channel();
        let pager = Self {
            pages,
            runs,
            answers,
            now: Stamp {
                list: 0,
                opening: 0,
            },
            open: false,
            page_out: false,
            run_out: false,
            wait: Wait::Idle,
            arrived: VecDeque::new(),
            head_owed: false,
            more_owed: false,
            run_owed: false,
            fill_owed: false,
            hold: None,
            under: None,
        };
        let ends = Ends {
            pages: pages_asked,
            runs: runs_asked,
            answers: answer,
        };
        (pager, ends)
    }

    /// The tree or the pane's standing moved, so everything is read again.
    pub const fn stale(&mut self) {
        self.head_owed = true;
        self.run_owed = true;
        self.fill_owed = true;
    }

    /// The caret moved, so the next page is read where it nears the end.
    pub const fn moved(&mut self) {
        self.more_owed = true;
    }

    /// When the first draw stops waiting, while it waits.
    #[must_use]
    pub fn held_until(&self) -> Option<Instant> {
        self.hold.map(|hold| hold.until)
    }

    /// Whether the frame at `now` is still held, ending the hold where it is not.
    pub fn holds(&mut self, now: Instant) -> bool {
        self.hold = self
            .hold
            .filter(|hold| now < hold.until && !(hold.paged && hold.pointed));
        self.hold.is_some()
    }

    /// Hold the next draw for the branch point, for a pane that returns to it.
    pub fn hold_point(&mut self, now: Instant) {
        self.hold = Some(Hold {
            until: now + HOLD,
            paged: true,
            pointed: false,
        });
    }

    /// The branch point for `b`: `held`, or `None` while it is being found, asking
    /// for it once however often this is called.
    ///
    /// # Errors
    ///
    /// Why there is none, once for each time it was asked for.
    pub fn point(&mut self, held: &mut Option<Standing>) -> Result<Option<Standing>, String> {
        self.arrive(held);
        let was = std::mem::take(&mut self.wait);
        if held.is_some() || matches!(was, Wait::Refused(_)) {
            self.pointed();
        }
        if held.is_some() {
            return Ok(held.clone());
        }
        if let Wait::Refused(e) = was {
            return Err(e);
        }
        self.wait = Wait::Asked;
        if !self.run_out {
            self.run_out = self.runs.send((self.now, RunAsk::Point)).is_ok();
            if !self.open {
                let _ = self.runs.send((self.now, RunAsk::Drop));
            }
        }
        Ok(None)
    }

    /// Whether `b` was pressed and its branch point is still to come.
    #[must_use]
    pub fn waits(&self) -> bool {
        self.wait == Wait::Asked
    }

    /// The first draw waits for the branch point no longer.
    const fn pointed(&mut self) {
        if let Some(hold) = self.hold.as_mut() {
            hold.pointed = true;
        }
    }

    /// `b` no longer waits, so a refusal still on its way says nothing.
    pub fn forget_point(&mut self) {
        self.wait = Wait::Idle;
    }

    /// Take what came back off the channel. The branch point and the end of its
    /// ask are taken in here, where a closed list has no sync to do it.
    fn arrive(&mut self, point: &mut Option<Standing>) {
        while let Ok((stamp, read)) = self.answers.try_recv() {
            let found = match read {
                Read::Point(found) => found,
                Read::Done => {
                    self.run_out = false;
                    continue;
                }
                read => {
                    self.arrived.push_back((stamp, read));
                    continue;
                }
            };
            // Held until `b` takes it, or the draw before the pane moves shows
            // the diff it is about to leave.
            if self.wait == Wait::Idle {
                self.pointed();
            }
            match found {
                Ok(found) => {
                    point.get_or_insert(found);
                }
                Err(e) if self.wait == Wait::Asked => self.wait = Wait::Refused(e),
                Err(_) => {}
            }
            // An earlier opening's counts too: the next ask carries the point, so
            // nothing answers with it again.
            self.fill_owed = true;
        }
    }

    /// Whether a closed list is owed nothing, so a frame can skip it.
    #[must_use]
    pub const fn rests(&self) -> bool {
        !self.open && !self.page_out && !self.run_out
    }

    /// Put what came back into `app`'s list, and ask for what it still lacks.
    /// `point` is the branch point the pane keeps, filled in when one is found.
    pub fn sync(&mut self, app: &mut App, here: &Here, point: &mut Option<Standing>, now: Instant) {
        let open = app.positions_open();
        if open && !self.open {
            self.now.opening += 1;
            self.more_owed = false;
            self.hold = Some(Hold {
                until: now + HOLD,
                paged: false,
                pointed: point.is_some(),
            });
            self.stale();
            // An earlier opening's.
            app.edit_places(|places| {
                places.current = None;
                if let Some((_, facts)) = places.point.as_mut() {
                    *facts = None;
                }
            });
        }
        if !open && self.open {
            self.hold = None;
            let _ = self.runs.send((self.now, RunAsk::Drop));
        }
        self.open = open;
        self.arrive(point);
        // Before the answers, or facts land on a row that is not there yet.
        if open && self.fill_owed {
            // Owed until the header has a total to give.
            self.fill_owed = here.drawn.is_none();
            fill(app, here, point.as_ref());
        }
        while let Some((stamp, read)) = self.arrived.pop_front() {
            self.take(stamp, read, app, here);
        }
        if !open {
            if app.places().frees(&here.standing) {
                self.now.list += 1;
                let _ = self.pages.send((self.now, PageAsk::Drop));
                app.edit_places(|places| places.restart(Page::default()));
            }
            return;
        }
        self.run_owed |= self.under.as_ref() != Some(&here.under);
        self.ask(app, here, point.as_ref());
    }

    fn ask(&mut self, app: &App, here: &Here, point: Option<&Standing>) {
        let want = here.page.max(1);
        if !self.page_out {
            let ask = if std::mem::take(&mut self.head_owed) {
                Some(PageAsk::Head(want))
            } else if std::mem::take(&mut self.more_owed) {
                app.positions_caret()
                    .and_then(|caret| positions::resume_from(caret, app.places()))
                    .map(|last| PageAsk::More(last.clone(), want))
            } else {
                None
            };
            if let Some(ask) = ask {
                self.page_out = self.pages.send((self.now, ask)).is_ok();
            }
        }
        if !self.run_out && std::mem::take(&mut self.run_owed) {
            self.under = Some(here.under.clone());
            let ask = RunAsk::Count {
                point: point.cloned(),
                current: here.is_current(),
                under: here.under.clone(),
            };
            self.run_out = self.runs.send((self.now, ask)).is_ok();
        }
    }

    fn take(&mut self, stamp: Stamp, read: Read, app: &mut App, here: &Here) {
        let this_opening = self.open && stamp.opening == self.now.opening;
        match read {
            Read::Head(head) => {
                self.page_out = false;
                if this_opening && let Some(hold) = self.hold.as_mut() {
                    hold.paged = true;
                }
                match head {
                    Ok(head) if stamp.list == self.now.list => {
                        self.front(head, app);
                        if this_opening {
                            app.hold_newest();
                        }
                    }
                    Ok(_) => {}
                    Err(e) => self.say(e, app),
                }
            }
            Read::More(page) => {
                self.page_out = false;
                match page {
                    Ok(page) if stamp.list == self.now.list => {
                        app.edit_places(|places| places.extend(page));
                    }
                    Ok(_) => {}
                    Err(e) => self.say(e, app),
                }
            }
            Read::Facts(of, facts) => {
                if !this_opening || self.under.as_ref() != Some(&here.under) {
                    return;
                }
                app.edit_places(|places| {
                    if of == Standing::Current {
                        if !here.is_current() {
                            places.current = facts;
                        }
                    } else if let Some((at, held)) = places.point.as_mut()
                        && *at == of
                        && here.is_current()
                    {
                        *held = facts;
                    }
                });
            }
            // Taken by `arrive`, which is the only way in here.
            Read::Point(_) | Read::Done => {}
        }
    }

    /// Take `head` as the front of the list.
    fn front(&self, head: HeadPage, app: &mut App) {
        // Not for the first rows of an empty list: the caret is owed since it
        // opened, unless the reader has moved it.
        let mut owes = false;
        app.edit_places(|places| {
            let filled = !places.commits.is_empty();
            let replaced = if head.restarted {
                places.restart(head.page);
                true
            } else {
                places.re_anchor(head.page)
            };
            owes = replaced && filled;
        });
        if owes && self.open {
            app.owe_caret();
            app.edit_places(|_| {});
        }
    }

    /// A failed read is said while the list is open, and its rows stay.
    fn say(&self, e: String, app: &mut App) {
        if self.open {
            app.warn(e);
        }
    }
}

/// The far ends of a [`Pager`]'s channels.
struct Ends {
    pages: Receiver<(Stamp, PageAsk)>,
    runs: Receiver<(Stamp, RunAsk)>,
    answers: Sender<(Stamp, Read)>,
}

/// Name the branch point, and give the row the pane stands on the header's facts.
fn fill(app: &mut App, here: &Here, point: Option<&Standing>) {
    app.edit_places(|places| {
        if places.point.as_ref().map(|(held, _)| held) != point {
            places.point = point.map(|point| (point.clone(), None));
        }
        if here.is_current() {
            places.current = here.drawn;
        } else if let Some((point, facts)) = places.point.as_mut() {
            // At the point's own commit the drawn run holds that commit too.
            let drawn =
                here.standing.at() == point.at() && matches!(here.standing, Standing::Since { .. });
            *facts = here.drawn.filter(|_| drawn);
        }
    });
}

/// Answer every page ask, on one open of `workdir` kept from the first until
/// the list is freed. A failed open is tried again at the next ask.
fn read_pages(
    workdir: &Path,
    asks: &Receiver<(Stamp, PageAsk)>,
    answer: &dyn Fn((Stamp, Read)) -> bool,
) {
    let mut opened: Option<Worktree> = None;
    let said = |e: vigia_core::Error| e.to_string();
    while let Ok((stamp, ask)) = asks.recv() {
        if opened.is_none() && !matches!(ask, PageAsk::Drop) {
            match Worktree::discover(workdir) {
                Ok(tree) => opened = Some(tree),
                Err(e) => {
                    if !answer((stamp, Read::Head(Err(said(e))))) {
                        return;
                    }
                    continue;
                }
            }
        }
        let read = match (ask, &opened) {
            (PageAsk::Head(want), Some(tree)) => Read::Head(tree.head_page(want).map_err(said)),
            (PageAsk::More(last, want), Some(tree)) => {
                Read::More(tree.commits_from(Some(last.id), want).map_err(said))
            }
            (PageAsk::Drop, _) | (_, None) => {
                opened = None;
                continue;
            }
        };
        if !answer((stamp, read)) {
            return;
        }
    }
}

/// Answer every run ask, on one open of `workdir` kept until it is dropped.
fn read_runs(
    workdir: &Path,
    asks: &Receiver<(Stamp, RunAsk)>,
    answer: &dyn Fn((Stamp, Read)) -> bool,
) {
    while let Ok(first) = asks.recv() {
        if matches!(first.1, RunAsk::Drop) {
            continue;
        }
        let worktree = match Worktree::discover(workdir) {
            Ok(worktree) => worktree,
            Err(e) => {
                if !answer((first.0, Read::Point(Err(e.to_string()))))
                    || !answer((first.0, Read::Done))
                {
                    return;
                }
                continue;
            }
        };
        let resolve = || {
            let found = worktree.branch_point().map_err(|e| e.to_string());
            found.map(|(at, named)| Standing::Since { at, named })
        };
        let mut aside: Option<(Standing, Frame<'_>)> = None;
        let mut next = Some(first);
        while let Some((stamp, ask)) = next.take().or_else(|| asks.recv().ok()) {
            let (point, current, under) = match ask {
                RunAsk::Count {
                    point,
                    current,
                    under,
                } => (point, current, under),
                RunAsk::Point => {
                    if !answer((stamp, Read::Point(resolve()))) || !answer((stamp, Read::Done)) {
                        return;
                    }
                    continue;
                }
                RunAsk::Drop => break,
            };
            // First, because the list's first draw waits for it.
            let point = point.or_else(|| {
                let found = resolve();
                answer((stamp, Read::Point(found.clone())));
                found.ok()
            });
            // Only one frame is kept, so the run the pane is not drawing: the
            // branch point's, or at a commit the current state's.
            let counted = if current {
                point
            } else {
                Some(Standing::Current)
            };
            if let Some(of) = counted {
                let facts = facts_at(&worktree, &mut aside, &of, &under);
                answer((stamp, Read::Facts(of, facts)));
            }
            if !answer((stamp, Read::Done)) {
                return;
            }
        }
    }
}

/// What one run holds, from the frame kept beside the pane's own and armed the
/// way that one is. Kept while the standing is the same, which makes each count
/// after the first cost what changed.
fn facts_at<'w>(
    worktree: &'w Worktree,
    aside: &mut Option<(Standing, Frame<'w>)>,
    standing: &Standing,
    under: &Under,
) -> Option<Facts> {
    if aside.as_ref().is_none_or(|(at, _)| at != standing) {
        let mut made = worktree.frame();
        made.stand(standing.clone());
        *aside = Some((standing.clone(), made));
    }
    let (_, held) = aside.as_mut()?;
    held.show_staged(under.staged);
    held.hide(under.hide.clone());
    held.draw_svg(under.svg);
    // No worker scores what a frame's budget leaves, so this walk does.
    held.advance_whole().ok()?;
    let churn = held.churn().ok()?.unwrap_or_default();
    Some(Facts {
        files: held.files().len(),
        added: churn.added,
        removed: churn.removed,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::Action;
    use crate::app::Asked;
    use crate::positions::Row;

    /// A temporary repository, removed on drop. The crates' shared one is outside
    /// this package, where a test in `src` cannot reach it once published.
    pub(crate) struct Scratch(PathBuf);

    fn since(tree: &Worktree) -> Standing {
        let (at, named) = tree.branch_point().expect("a branch point");
        Standing::Since { at, named }
    }

    impl Scratch {
        pub(crate) fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("vigia-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create");
            let scratch = Self(path.canonicalize().expect("canonicalize"));
            scratch.git(&["init", "-q", "-b", "main"]);
            scratch.git(&["config", "core.autocrlf", "false"]);
            scratch
        }

        pub(crate) fn git(&self, args: &[&str]) {
            let ran = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t"])
                .args(args)
                .current_dir(&self.0)
                .env("GIT_CONFIG_GLOBAL", self.0.join("no-config"))
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .expect("run git");
            assert!(ran.status.success(), "git {args:?}: {ran:?}");
        }

        pub(crate) fn write(&self, file: &str, text: impl AsRef<[u8]>) {
            std::fs::write(self.0.join(file), text).expect("write");
        }

        pub(crate) fn worktree(&self) -> Worktree {
            Worktree::discover(&self.0).expect("discover")
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A pane whose reads are answered by the test, when the test says.
    struct Pane<'w> {
        app: App,
        frame: Frame<'w>,
        pager: Pager,
        ends: Ends,
        /// The worktree the page thread would have open.
        tree: &'w Worktree,
        point: Option<Standing>,
        now: Instant,
    }

    impl<'w> Pane<'w> {
        fn new(tree: &'w Worktree) -> Self {
            let (pager, ends) = Pager::wired();
            let mut frame = tree.frame();
            frame.advance().expect("walk");
            Self {
                app: App::new(),
                frame,
                pager,
                ends,
                tree,
                point: None,
                now: Instant::now(),
            }
        }

        fn sync(&mut self) {
            let here = here(self.frame.standing().clone());
            self.pager
                .sync(&mut self.app, &here, &mut self.point, self.now);
        }

        fn act(&mut self, action: Action) {
            self.app.apply(action, &mut self.frame, 20).expect("apply");
        }

        fn toggle(&mut self) {
            self.act(Action::TogglePositions);
            self.sync();
        }

        /// Read the page asked for, as the thread does, and hold the answer.
        fn read_page(&self, rows: usize) -> (Stamp, Read) {
            let (stamp, ask) = std::iter::from_fn(|| self.ends.pages.try_recv().ok())
                .find(|(_, ask)| !matches!(ask, PageAsk::Drop))
                .expect("no page was asked for");
            let read = match ask {
                PageAsk::Head(_) => {
                    Read::Head(self.tree.head_page(rows).map_err(|e| e.to_string()))
                }
                PageAsk::More(from, _) => Read::More(
                    self.tree
                        .commits_from(Some(from.id), rows)
                        .map_err(|e| e.to_string()),
                ),
                PageAsk::Drop => unreachable!("passed over above"),
            };
            (stamp, read)
        }

        fn land(&mut self, answer: (Stamp, Read)) {
            self.ends.answers.send(answer).expect("the pager is gone");
            self.sync();
        }

        fn page(&mut self, rows: usize) {
            let answer = self.read_page(rows);
            self.land(answer);
        }

        /// Answer the branch point ask in full.
        fn find_point(&mut self) {
            let (stamp, ask) = self.ends.runs.try_recv().expect("no point was asked for");
            assert!(matches!(ask, RunAsk::Count { .. }), "{ask:?}");
            self.land((stamp, Read::Point(Ok(since(self.tree)))));
            self.land((stamp, Read::Done));
        }

        fn stale(&mut self) {
            self.pager.stale();
            self.sync();
        }

        fn caret_row(&self) -> Option<Row> {
            self.app
                .places()
                .row_at(self.app.positions_caret().expect("the list is closed").at)
        }

        fn subjects(&self) -> Vec<String> {
            let places = self.app.places();
            (0..places.rows())
                .filter_map(|at| places.commit_at(places.row_at(at)?))
                .map(|commit| commit.subject.clone())
                .collect()
        }
    }

    fn here(standing: Standing) -> Here {
        Here {
            standing,
            drawn: Some(Facts::default()),
            under: Under {
                staged: false,
                hide: None,
                svg: false,
            },
            page: 20,
        }
    }

    fn commit(scratch: &Scratch, subject: &str) {
        scratch.write("base.rs", format!("{subject}\n"));
        scratch.git(&["add", "-A"]);
        scratch.git(&["commit", "-m", subject]);
    }

    /// Four commits on `main`, then two on `work`, which is checked out.
    fn branched(name: &str) -> Scratch {
        let scratch = Scratch::new(name);
        for nth in 0..4 {
            commit(&scratch, &format!("main {nth}"));
        }
        scratch.git(&["checkout", "-b", "work"]);
        commit(&scratch, "work 0");
        commit(&scratch, "work 1");
        scratch
    }

    /// The list opened while a large file is still being counted.
    #[test]
    fn late_total_fills() {
        let scratch = Scratch::new("pager-late");
        commit(&scratch, "one");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.act(Action::TogglePositions);
        let mut here = here(Standing::Current);
        for drawn in [
            None,
            Some(Facts {
                files: 1,
                added: 9,
                removed: 0,
            }),
        ] {
            here.drawn = drawn;
            pane.pager
                .sync(&mut pane.app, &here, &mut pane.point, pane.now);
            assert_eq!(pane.app.places().current, drawn);
        }
    }

    #[test]
    fn first_page_fills_pane() {
        let scratch = branched("pager-page");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        assert!(
            matches!(pane.ends.pages.try_recv(), Ok((_, PageAsk::Head(20)))),
            "the first page is as short as the empty box it opens in"
        );
    }

    #[test]
    fn closed_before_answer() {
        let scratch = branched("pager-closed");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        let late = pane.read_page(8);
        pane.toggle();
        assert!(
            !pane.pager.rests(),
            "a read still out would never be taken in"
        );
        pane.land(late);

        assert!(!pane.app.positions_open(), "a late page opened the list");
        assert!(
            pane.app.places().commits.is_empty(),
            "a late page filled a closed list, so it reopens on old rows"
        );
        assert_eq!(
            pane.pager.held_until(),
            None,
            "a closed list holds the draw"
        );
    }

    #[test]
    fn freed_list_drops_answers() {
        let scratch = branched("pager-freed");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        pane.page(8);
        pane.stale();
        let late = pane.read_page(8);
        pane.toggle();
        assert!(
            pane.app.places().commits.is_empty(),
            "the rows were not freed"
        );
        pane.act(Action::TogglePositions);
        pane.land(late);

        assert!(
            pane.app.places().commits.is_empty(),
            "a page of the walk that was dropped landed in the new list"
        );
    }

    #[test]
    fn head_moved_mid_read() {
        let scratch = branched("pager-head");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        pane.find_point();
        let old = pane.read_page(8);
        scratch.git(&["checkout", "-b", "other", "main"]);
        commit(&scratch, "other 0");
        // The tick lands while the first read is still out.
        pane.stale();
        pane.land(old);
        pane.page(8);

        assert_eq!(
            pane.subjects(),
            ["other 0"],
            "rows of the branch HEAD left were kept"
        );
    }

    #[test]
    fn single_page_out() {
        let scratch = branched("pager-single");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        let first = pane.read_page(8);
        for _ in 0..5 {
            pane.stale();
        }
        assert!(
            pane.ends.pages.try_recv().is_err(),
            "a second page was asked for while one was out"
        );
        pane.land(first);
        let _ = pane.read_page(8);
        assert!(
            pane.ends.pages.try_recv().is_err(),
            "five ticks asked for more than one page"
        );
        let _ = pane.ends.runs.try_recv().expect("no count was asked for");
        assert!(
            pane.ends.runs.try_recv().is_err(),
            "a second count was asked for while one was out"
        );
    }

    #[test]
    fn late_rows_keep_caret() {
        let scratch = branched("pager-caret");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        pane.page(8);
        pane.act(Action::PositionsMove(2));
        assert_eq!(pane.caret_row(), Some(Row::Commit(1)));
        let above = pane.subjects()[..2].to_vec();
        pane.stale();
        pane.page(8);
        assert_eq!(
            pane.caret_row(),
            Some(Row::Commit(1)),
            "a page read again moved the caret"
        );

        // Two commits are this branch's own; the point takes the rest away.
        pane.find_point();
        assert_eq!(
            pane.caret_row(),
            Some(Row::Commit(1)),
            "the branch point moved a caret on a row that stays"
        );
        assert_eq!(pane.subjects(), above, "rows above the point moved");
    }

    #[test]
    fn leaving_caret_takes_point() {
        let scratch = branched("pager-leaving");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        pane.page(8);
        pane.act(Action::PositionsMove(5));
        assert_eq!(pane.caret_row(), Some(Row::Commit(4)));
        pane.find_point();
        assert_eq!(
            pane.caret_row(),
            Some(Row::Point),
            "a caret on a row that left is not on the branch point"
        );
        let places = pane.app.places();
        let caret = pane.app.positions_caret().expect("open");
        for fit in 1..=places.lines() {
            let top = places.window(caret, fit);
            assert_eq!(
                top + fit,
                places.lines(),
                "the window does not end on the branch point in {fit} lines"
            );
        }
    }

    #[test]
    fn early_pick_stands() {
        let scratch = branched("pager-pick");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        pane.page(8);
        pane.act(Action::PositionsMove(5));
        pane.act(Action::PositionsPick);
        let picked = pane.app.asked().clone();
        assert!(matches!(picked, Asked::At(_)), "{picked:?}");
        pane.find_point();
        assert_eq!(
            *pane.app.asked(),
            picked,
            "the branch point undid a commit the reader picked"
        );
    }

    #[test]
    fn moved_caret_kept() {
        let scratch = branched("pager-moved");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.point = tree
            .branch_point()
            .ok()
            .map(|(at, named)| Standing::Since { at, named });
        pane.toggle();
        pane.act(Action::PositionsMove(1));
        assert_eq!(pane.caret_row(), Some(Row::Point));
        pane.page(8);
        assert_eq!(
            pane.caret_row(),
            Some(Row::Point),
            "the first page took back a caret the reader had moved"
        );
    }

    #[test]
    fn point_caret_owed() {
        let scratch = branched("pager-owed");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.app.stands(Asked::BranchPoint);
        pane.toggle();
        pane.page(8);
        pane.find_point();
        assert_eq!(
            pane.caret_row(),
            Some(Row::Point),
            "a pane at the branch point opened the list on another row"
        );
    }

    #[test]
    fn late_page_marks_new() {
        let scratch = branched("pager-new");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        pane.page(8);
        pane.app.mark_seen();
        // Standing at a commit keeps the rows, so the list reopens on old ones.
        let tip = pane.app.places().commits[0].clone();
        pane.frame.stand(Standing::From {
            at: tip.id,
            named: tip.named,
        });
        pane.toggle();
        commit(&scratch, "made while closed");
        pane.toggle();
        pane.page(8);
        let places = pane.app.places();
        assert_eq!(places.commits[0].subject, "made while closed");
        assert_eq!(
            (0..3).map(|nth| places.is_new(nth)).collect::<Vec<_>>(),
            [true, false, false],
            "a late first page marks other commits than the ones made while closed"
        );
    }

    #[test]
    fn standing_walk_kept() {
        let scratch = branched("pager-kept");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        pane.page(2);
        pane.act(Action::PositionsMove(2));
        pane.pager.moved();
        pane.sync();
        pane.page(2);
        let deep = pane.app.places().commits[3].clone();
        let standing = Standing::From {
            at: deep.id,
            named: deep.named,
        };
        pane.app.stands(Asked::At(standing.clone()));
        pane.frame.stand(standing);
        pane.toggle();
        pane.toggle();
        pane.page(2);
        assert_eq!(
            pane.caret_row(),
            Some(Row::Commit(3)),
            "the list lost the row of the commit the pane stands at"
        );
    }

    #[test]
    fn slow_point_holds_nothing() {
        let scratch = branched("pager-slow");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        pane.page(3);
        assert_eq!(pane.subjects().len(), 3, "the commits wait for the point");
        commit(&scratch, "made meanwhile");
        pane.stale();
        pane.page(3);
        pane.act(Action::PositionsMove(4));
        pane.pager.moved();
        pane.sync();
        pane.page(3);
        assert_eq!(
            pane.subjects().len(),
            7,
            "the point being out stopped later pages"
        );
        pane.find_point();
        assert_eq!(pane.subjects(), ["made meanwhile", "work 1", "work 0"]);
    }

    #[test]
    fn first_draw_held() {
        let scratch = branched("pager-hold");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        assert!(!pane.pager.holds(pane.now), "a closed list holds the draw");
        pane.toggle();
        assert!(pane.pager.holds(pane.now), "the list draws before its rows");
        pane.page(8);
        assert!(
            pane.pager.holds(pane.now),
            "the list draws before its point"
        );
        pane.find_point();
        assert!(!pane.pager.holds(pane.now), "a full list is still held");

        let mut pointed = Pane::new(&tree);
        pointed.toggle();
        pointed.find_point();
        assert!(
            pointed.pager.holds(pointed.now),
            "a list with its point and no commits draws"
        );

        let mut late = Pane::new(&tree);
        late.toggle();
        assert!(late.pager.holds(late.now + HOLD / 2));
        assert!(
            !late.pager.holds(late.now + HOLD),
            "a list whose rows are late is never drawn"
        );
        assert_eq!(
            late.pager.held_until(),
            None,
            "a spent hold is still a deadline, so the loop spins"
        );
    }

    #[test]
    fn merge_restarts_list() {
        let scratch = branched("pager-merge");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        pane.page(3);
        pane.act(Action::PositionsMove(3));
        pane.pager.moved();
        pane.sync();
        pane.page(3);
        assert_eq!(pane.subjects().len(), 6);
        scratch.git(&["checkout", "-q", "-b", "side", "main"]);
        scratch.write("side.rs", "side\n");
        scratch.git(&["add", "-A"]);
        scratch.git(&["commit", "-q", "-m", "side 0"]);
        scratch.git(&["checkout", "-q", "work"]);
        scratch.git(&["merge", "-q", "--no-ff", "-m", "merged", "side"]);
        pane.stale();
        pane.page(3);
        assert_eq!(
            pane.subjects().len(),
            3,
            "rows of the walk before the merge were kept, so the next page skips some"
        );
        assert_eq!(pane.subjects()[0], "merged");
    }

    #[test]
    fn reopened_without_old_facts() {
        let scratch = branched("pager-facts");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        pane.find_point();
        let point = pane.point.clone().expect("found");
        pane.stale();
        let (old, _) = pane.ends.runs.try_recv().expect("asked again");
        let counted = Some(Facts {
            files: 9,
            ..Facts::default()
        });
        pane.land((old, Read::Facts(point.clone(), counted)));
        assert_eq!(pane.app.places().point, Some((point.clone(), counted)));

        pane.toggle();
        pane.toggle();
        assert_eq!(
            pane.app.places().point,
            Some((point.clone(), None)),
            "the list reopened on facts counted before it closed"
        );
        pane.land((old, Read::Facts(point.clone(), counted)));
        assert_eq!(
            pane.app.places().point,
            Some((point, None)),
            "facts counted for the last opening landed in this one"
        );
    }

    #[test]
    fn point_counts_stay() {
        let scratch = branched("pager-only");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        let (at, named) = tree.branch_point().expect("a branch point");
        let point = Standing::Since {
            at,
            named: named.clone(),
        };
        pane.point = Some(point.clone());
        pane.frame.stand(point.clone());
        pane.toggle();
        assert_eq!(
            pane.app.places().point,
            Some((point.clone(), Some(Facts::default()))),
            "the row the pane stands on does not carry the header's facts"
        );
        let from = Standing::From {
            at,
            named: named.clone(),
        };
        for other in [Standing::Only { at, named }, from] {
            pane.frame.stand(point.clone());
            pane.stale();
            pane.frame.stand(other.clone());
            pane.stale();
            assert_eq!(
                pane.app.places().point,
                Some((point.clone(), None)),
                "the counts of {other:?} were drawn on the branch point's row"
            );
        }
    }

    #[test]
    fn point_asked_once() {
        let scratch = branched("pager-b");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        for _ in 0..3 {
            assert_eq!(pane.pager.point(&mut pane.point), Ok(None));
        }
        let asks: Vec<_> = pane.ends.runs.try_iter().map(|(_, ask)| ask).collect();
        assert!(
            matches!(asks[..], [RunAsk::Point, RunAsk::Drop]),
            "each key asks again, or the repository stays open: {asks:?}"
        );
        assert!(!pane.pager.rests(), "the answer would never be taken in");

        let found = since(&tree);
        pane.land((pane.pager.now, Read::Point(Ok(found.clone()))));
        pane.land((pane.pager.now, Read::Done));
        assert_eq!(pane.pager.point(&mut pane.point), Ok(Some(found)));
        assert!(
            pane.ends.runs.try_recv().is_err(),
            "a branch point already found was asked for again"
        );
        assert!(pane.pager.rests(), "a closed list is left waiting");
    }

    #[test]
    fn refusal_said_once() {
        let scratch = Scratch::new("pager-refused");
        commit(&scratch, "only");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        let refuse = |pane: &mut Pane<'_>| {
            pane.land((pane.pager.now, Read::Point(Err("none".to_owned()))));
            pane.land((pane.pager.now, Read::Done));
        };
        assert_eq!(pane.pager.point(&mut pane.point), Ok(None));
        refuse(&mut pane);
        assert_eq!(
            pane.pager.point(&mut pane.point),
            Err("none".to_owned()),
            "the key was refused and nothing says why"
        );
        assert_eq!(
            pane.pager.point(&mut pane.point),
            Ok(None),
            "the next press repeats an old refusal in place of looking again"
        );
        pane.pager.forget_point();
        refuse(&mut pane);
        assert_eq!(
            pane.pager.point(&mut pane.point),
            Ok(None),
            "a press taken back is refused later"
        );
    }

    #[test]
    fn b_after_refusal() {
        let scratch = Scratch::new("pager-late");
        commit(&scratch, "only");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        pane.ends.runs.try_iter().for_each(drop);
        let stamp = pane.pager.now;
        pane.land((stamp, Read::Point(Err("none".to_owned()))));
        assert_eq!(pane.pager.point(&mut pane.point), Ok(None));
        pane.land((stamp, Read::Done));
        assert_eq!(pane.pager.point(&mut pane.point), Ok(None));
        assert!(
            matches!(pane.ends.runs.try_recv(), Ok((_, RunAsk::Point))),
            "a key pressed while a count ended is never answered"
        );
    }

    #[test]
    fn list_count_answers_b() {
        let scratch = branched("pager-shared");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        assert_eq!(pane.pager.point(&mut pane.point), Ok(None));
        pane.find_point();
        assert!(matches!(
            pane.pager.point(&mut pane.point),
            Ok(Some(Standing::Since { .. }))
        ));
        assert!(
            !pane
                .ends
                .runs
                .try_iter()
                .any(|(_, ask)| matches!(ask, RunAsk::Point)),
            "the branch point was looked for twice"
        );
    }

    #[test]
    fn return_held_for_point() {
        let scratch = branched("pager-return");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        assert_eq!(pane.pager.point(&mut pane.point), Ok(None));
        pane.pager.hold_point(pane.now);
        assert!(pane.pager.holds(pane.now), "the current diff flashes first");
        assert!(
            !pane.pager.holds(pane.now + HOLD),
            "a slow branch point keeps the pane blank"
        );
        pane.pager.hold_point(pane.now);
        pane.land((pane.pager.now, Read::Point(Ok(since(&tree)))));
        assert!(
            pane.pager.holds(pane.now),
            "the current diff is drawn before the pane moves"
        );
        assert!(matches!(pane.pager.point(&mut pane.point), Ok(Some(_))));
        assert!(!pane.pager.holds(pane.now), "a known place is still held");
    }

    #[test]
    fn threads_find_point() {
        let scratch = branched("pager-live");
        let tree = scratch.worktree();
        let (tell, told) = mpsc::channel();
        let mut pager = Pager::start(scratch.0.clone(), move || {
            let _ = tell.send(());
        });
        let mut held = None;
        while pager.point(&mut held) == Ok(None) {
            told.recv_timeout(Duration::from_secs(10))
                .expect("no answer woke the pane");
        }
        assert_eq!(held, Some(since(&tree)));
    }

    #[test]
    fn reopened_point_lands() {
        let scratch = branched("pager-reopen");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        pane.page(8);
        let (stamp, _) = pane.ends.runs.try_recv().expect("no point was asked for");
        pane.toggle();
        pane.toggle();
        pane.land((stamp, Read::Point(Ok(since(&tree)))));
        pane.page(8);
        assert_eq!(
            pane.app.places().point_name(),
            Some("main"),
            "the branch point found for the last opening has no row in this one"
        );
        assert_eq!(pane.subjects(), ["work 1", "work 0"]);
        assert!(!pane.pager.holds(pane.now), "a full list is still held");
    }

    #[test]
    fn hidden_pick_opens_on_point() {
        let scratch = branched("pager-hidden");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        pane.page(8);
        pane.act(Action::PositionsMove(5));
        pane.act(Action::PositionsPick);
        let Asked::At(picked) = pane.app.asked().clone() else {
            panic!("nothing was picked");
        };
        pane.frame.stand(picked);
        pane.sync();
        pane.find_point();
        while pane.app.positions_open() {
            pane.toggle();
        }
        // The point is known from the first frame of every opening after it.
        for _ in 0..3 {
            pane.toggle();
        }
        assert_eq!(
            pane.caret_row(),
            Some(Row::Point),
            "the caret opens on now while the pane stands at an older commit"
        );
    }

    #[test]
    fn runs_reopen_after_drop() {
        let scratch = branched("pager-runs");
        let tree = scratch.worktree();
        let (at, named) = tree.branch_point().expect("a branch point");
        let stamp = Stamp {
            list: 0,
            opening: 1,
        };
        let count = || {
            let ask = RunAsk::Count {
                point: Some(Standing::Since {
                    at,
                    named: named.clone(),
                }),
                current: false,
                under: here(Standing::Current).under,
            };
            (stamp, ask)
        };
        let (asks, asked) = mpsc::channel();
        for ask in [count(), (stamp, RunAsk::Drop), count()] {
            asks.send(ask).expect("send");
        }
        drop(asks);
        let answers = std::cell::RefCell::new(Vec::new());
        read_runs(tree.workdir(), &asked, &|(_, read)| {
            // Gone between the two asks, which only a thread that opens the
            // repository again can notice.
            if matches!(read, Read::Done) && answers.borrow().len() == 1 {
                std::fs::remove_file(scratch.0.join(".git/HEAD")).expect("remove");
            }
            answers.borrow_mut().push(read);
            true
        });
        let answers = answers.into_inner();
        assert!(
            matches!(
                answers[..],
                [
                    Read::Facts(Standing::Current, Some(_)),
                    Read::Done,
                    Read::Point(Err(_)),
                    Read::Done,
                ]
            ),
            "at a commit the current state is counted, and a closed list keeps no \
             repository open: {answers:?}"
        );
    }

    #[test]
    fn moved_files_counted_once() {
        const MOVED: usize = 40;
        let scratch = Scratch::new("pager-renames");
        let body = |nth: usize, last: &str| {
            let lines: String = (0..800)
                .map(|line| format!("file {nth} line {line}\n"))
                .collect();
            lines + last
        };
        for nth in 0..MOVED {
            scratch.write(&format!("old{nth}"), body(nth, "before\n"));
        }
        scratch.git(&["add", "-A"]);
        scratch.git(&["commit", "-q", "-m", "base"]);
        scratch.git(&["checkout", "-q", "-b", "work"]);
        commit(&scratch, "work 0");
        for nth in 0..MOVED {
            scratch.git(&["mv", &format!("old{nth}"), &format!("new{nth}")]);
            scratch.write(&format!("new{nth}"), body(nth, "after\n"));
        }
        scratch.git(&["add", "-A"]);
        scratch.git(&["commit", "-q", "-m", "moved"]);
        let tree = scratch.worktree();
        let facts = facts_at(
            &tree,
            &mut None,
            &since(&tree),
            &here(Standing::Current).under,
        )
        .expect("counted");
        assert_eq!(
            facts.files,
            MOVED + 1,
            "files moved and edited are counted as removed and added"
        );
    }

    #[test]
    fn stale_settings_dropped() {
        let scratch = branched("pager-under");
        let tree = scratch.worktree();
        let mut pane = Pane::new(&tree);
        pane.toggle();
        pane.find_point();
        let point = pane.point.clone().expect("found");
        pane.stale();
        let (stamp, _) = pane.ends.runs.try_recv().expect("asked again");

        let mut staged = here(Standing::Current);
        staged.under.staged = true;
        let counted = Some(Facts {
            files: 9,
            ..Facts::default()
        });
        pane.ends
            .answers
            .send((stamp, Read::Facts(point.clone(), counted)))
            .expect("send");
        pane.ends.answers.send((stamp, Read::Done)).expect("send");
        pane.pager
            .sync(&mut pane.app, &staged, &mut pane.point, pane.now);
        assert_eq!(
            pane.app.places().point,
            Some((point, None)),
            "facts counted without the staged run were drawn beside it"
        );
        assert!(
            matches!(
                pane.ends.runs.try_recv(),
                Ok((_, RunAsk::Count { under, .. })) if under.staged
            ),
            "the facts were not counted again under the new setting"
        );
    }

    /// Sync until `done`, or fail after ten seconds.
    fn wait(
        pager: &mut Pager,
        app: &mut App,
        woken: &Receiver<()>,
        done: impl Fn(&App, &Pager) -> bool,
    ) {
        let here = here(Standing::Current);
        let mut point = None;
        pager.sync(app, &here, &mut point, Instant::now());
        while !done(app, pager) {
            woken
                .recv_timeout(Duration::from_secs(10))
                .expect("the threads stopped answering");
            pager.sync(app, &here, &mut point, Instant::now());
        }
    }

    #[test]
    fn threads_fill_list() {
        let scratch = branched("pager-threads");
        scratch.write("base.rs", "edited\n");
        let tree = scratch.worktree();
        let mut frame = tree.frame();
        let mut app = App::new();
        let (wake, woken) = mpsc::channel();
        let mut pager = Pager::start(tree.workdir().to_path_buf(), move || {
            let _ = wake.send(());
        });
        app.apply(Action::TogglePositions, &mut frame, 20)
            .expect("open");
        wait(&mut pager, &mut app, &woken, |app, pager| {
            !pager.page_out && !pager.run_out && app.places().point.is_some()
        });
        let places = app.places();
        assert_eq!(places.commits[0].subject, "work 1");
        assert_eq!(places.point_name(), Some("main"));
        assert_eq!(
            places.point.as_ref().and_then(|(_, facts)| *facts),
            Some(Facts {
                files: 1,
                added: 1,
                removed: 1,
            }),
            "the branch point row does not count what the branch holds"
        );
    }

    #[test]
    fn open_failure_said() {
        let scratch = branched("pager-unopened");
        let tree = scratch.worktree();
        let mut frame = tree.frame();
        let mut app = App::new();
        let (wake, woken) = mpsc::channel();
        let nowhere = std::env::temp_dir().join("vigia-pager-nowhere");
        let mut pager = Pager::start(nowhere, move || {
            let _ = wake.send(());
        });
        app.apply(Action::TogglePositions, &mut frame, 20)
            .expect("open");
        wait(&mut pager, &mut app, &woken, |_, pager| {
            !pager.page_out && !pager.run_out
        });
        assert!(
            app.notice().is_some(),
            "a repository that would not open said nothing"
        );
        assert!(
            !pager.holds(Instant::now()),
            "the list waits for a repository that would not open"
        );
    }

    #[test]
    fn quit_not_held() {
        let scratch = branched("pager-quit");
        let tree = scratch.worktree();
        let mut frame = tree.frame();
        let mut app = App::new();
        // Both threads stop inside their first answer, as a slow walk would.
        let (reached, at) = mpsc::channel();
        let (release, held) = mpsc::channel::<()>();
        let held = std::sync::Arc::new(std::sync::Mutex::new(held));
        let mut pager = Pager::start(tree.workdir().to_path_buf(), move || {
            let _ = reached.send(());
            let _ = held.lock().map(|held| held.recv());
        });
        app.apply(Action::TogglePositions, &mut frame, 20)
            .expect("open");
        let mut point = None;
        pager.sync(
            &mut app,
            &here(Standing::Current),
            &mut point,
            Instant::now(),
        );
        at.recv_timeout(Duration::from_secs(10))
            .expect("no thread answered");

        let (gone, dropped) = mpsc::channel();
        std::thread::spawn(move || {
            drop(pager);
            let _ = gone.send(());
        });
        assert!(
            dropped.recv_timeout(Duration::from_secs(10)).is_ok(),
            "leaving waits for a read that is still running"
        );
        drop(release);
    }
}
