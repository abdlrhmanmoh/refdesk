//! Which AIs are at the board and what they do, for the person to see.
//! Only the window shows it; without one it is kept and never read.

use crate::theme;
use refdesk_core::{Item, View, document::Comment};
use refdesk_mcp::Agent;
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// The most AIs remembered, unless more are open, and changes.
const AIS: usize = 32;
const CHANGES: usize = 100;
/// How much of the name that an AI gives itself is shown, in letters.
const NAME: usize = 28;
/// The same of the folder it works in, and what stands before that. The app always
/// comes first, and a folder cannot have this in its name.
const FOLDER: usize = 20;
pub const IN: char = '·';
/// How long after a call an AI still counts as working: it thinks in between.
pub const WORKING: Duration = Duration::from_secs(15);
/// The same to tell which of several AIs a comment is about. It may think for long.
const LATELY: Duration = Duration::from_secs(120);

/// Who that is, as a person would say it.
pub fn who(agent: &str) -> &str {
    match agent {
        "" | "AI" => "An AI",
        "Terminal" => "A command in a terminal",
        name => name,
    }
}

/// The same in the middle of a sentence.
pub fn whom(agent: &str) -> &str {
    match who(agent) {
        "An AI" => "an AI",
        "A command in a terminal" => "a command in a terminal",
        name => name,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Doing {
    Working,
    /// Its app is open, but it is not at the board.
    Here,
    /// It was closed, or has not called for a while.
    Nothing,
}

struct Ai {
    id: String,
    /// The name it gives itself.
    name: String,
    folder: Option<String>,
    /// What the window calls it: see [`State::label`].
    called: String,
    /// Which of the colors for AIs is its own while its app is open.
    color: Option<usize>,
    /// Its calls that are not done, by number.
    calls: Vec<u64>,
    last: Instant,
    /// How many connections say that its app is open.
    links: usize,
    /// They have all ended.
    left: bool,
}

impl Ai {
    /// Whether it calls, or has within this time.
    fn called_within(&self, time: Duration) -> bool {
        !self.calls.is_empty() || self.last.elapsed() < time
    }
    fn doing(&self) -> Doing {
        if self.called_within(WORKING) {
            Doing::Working
        } else if self.links > 0 {
            Doing::Here
        } else {
            Doing::Nothing
        }
    }
    fn is_gone(&self) -> bool {
        self.doing() == Doing::Nothing
    }
    fn is_open(&self) -> bool {
        self.links > 0
    }
}

/// An AI, as the window shows it.
pub struct Seen {
    pub id: String,
    /// The name it gives itself, which another can have too.
    pub name: String,
    pub called: String,
    pub doing: Doing,
    pub color: Option<usize>,
}

/// What an AI did to the items of the board.
#[derive(Clone)]
pub struct Done {
    /// What the AI was called then.
    pub by: String,
    pub id: String,
    pub what: String,
    /// Which change of the board it was, to take it back.
    pub step: Option<u64>,
}

/// Something an AI just did that the person may not have noticed.
#[derive(Debug)]
pub enum News {
    Changed {
        by: String,
        what: String,
    },
    Moved {
        from: View,
        selection: Vec<u64>,
        to: View,
        by: String,
    },
}

/// Who is there, in a few words.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub text: String,
    pub doing: Doing,
    /// That of the AI, if the words are about one.
    pub color: Option<usize>,
}

#[derive(Default)]
struct State {
    /// The latest to call comes last.
    ais: Vec<Ai>,
    done: Vec<Done>,
    news: Vec<News>,
    off: bool,
    /// Goes up with every call.
    calls: u64,
    /// Which AI wrote this part of a comment, and what it was called then. The
    /// board itself only has the name that it gives itself.
    wrote: HashMap<(u64, usize), (String, String)>,
}

impl State {
    fn find(&self, id: &str) -> Option<&Ai> {
        self.ais.iter().find(|a| a.id == id)
    }

    /// What to call the AI `id`, which gives itself this name and works in this
    /// folder: both, or with a number where another that is here is called so.
    fn label(&self, id: &str, name: &str, folder: Option<&str>) -> String {
        let mut name = short(plainly(name), NAME);
        if name.is_empty() {
            name = "AI".into();
        }
        let folder = plainly(folder.unwrap_or_default()).replace(IN, " ");
        let words: Vec<&str> = folder.split_whitespace().collect();
        if !words.is_empty() {
            name = format!("{name} {IN} {}", short(words.join(" "), FOLDER));
        }
        let others = self.ais.iter().filter(|a| a.id != id && !a.is_gone());
        let taken: Vec<&str> = others.map(|a| &*a.called).collect();
        let mut called = name.clone();
        let mut number = 1;
        while taken.contains(&&*called) {
            number += 1;
            called = format!("{name} {number}");
        }
        called
    }

    /// Where this AI is among them, also if it only comes now.
    fn place_of(&mut self, agent: &Agent) -> usize {
        if let Some(n) = self.ais.iter().position(|a| a.id == agent.id) {
            return n;
        }
        // Those that are open are kept, however many they are.
        let over = |a: &Ai| !a.is_open() && a.calls.is_empty();
        while self.ais.len() >= AIS
            && let Some(n) = self.ais.iter().position(over)
        {
            self.ais.remove(n);
        }
        let called = self.called(agent);
        self.ais.push(Ai {
            id: agent.id.clone(),
            name: agent.name.clone(),
            folder: agent.folder.clone(),
            called,
            color: None,
            calls: Vec::new(),
            last: Instant::now(),
            links: 0,
            left: false,
        });
        self.ais.len() - 1
    }

    /// The color that the fewest of those that are open have.
    fn free_color(&self) -> Option<usize> {
        let count = |color| self.ais.iter().filter(|a| a.color == Some(color)).count();
        (0..theme::AIS).min_by_key(|&color| count(color))
    }

    fn called(&self, agent: &Agent) -> String {
        match self.find(&agent.id) {
            Some(ai) if !ai.is_gone() => ai.called.clone(),
            _ => self.label(&agent.id, &agent.name, agent.folder.as_deref()),
        }
    }
}

#[derive(Default)]
pub struct Company(Mutex<State>);

impl Company {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// An AI calls, until the visit is dropped.
    pub fn enter(&self, agent: &Agent) -> Visit<'_> {
        let mut state = self.state();
        let last = state.ais.last().is_some_and(|a| a.id == agent.id);
        let before = state.find(&agent.id).map(|a| (last, a.doing()));
        let n = state.place_of(agent);
        let mut ai = state.ais.remove(n);
        // Kept while it is here, whoever else comes and goes.
        let same = ai.name == agent.name && ai.folder == agent.folder;
        if !same || ai.is_gone() {
            ai.called = state.label(&agent.id, &agent.name, agent.folder.as_deref());
        }
        ai.name.clone_from(&agent.name);
        ai.folder.clone_from(&agent.folder);
        ai.last = Instant::now();
        state.calls += 1;
        let number = state.calls;
        ai.calls.push(number);
        let news = before != Some((true, ai.doing()));
        state.ais.push(ai);
        Visit {
            company: self,
            id: agent.id.clone(),
            number,
            news,
        }
    }

    /// The AIs, the latest to call first.
    pub fn ais(&self) -> Vec<Seen> {
        let state = self.state();
        let ais = state.ais.iter().rev().map(|a| Seen {
            id: a.id.clone(),
            name: a.name.clone(),
            called: a.called.clone(),
            doing: a.doing(),
            color: a.color,
        });
        ais.collect()
    }

    /// What the window calls the AI with this id.
    pub fn name(&self, id: &str) -> Option<String> {
        self.state().find(id).map(|a| a.called.clone())
    }

    /// The color of the AI with this id, while its app is open.
    pub fn color(&self, id: &str) -> Option<usize> {
        self.state().find(id)?.color
    }

    /// The same for one that may only be about to come.
    pub fn called(&self, agent: &Agent) -> String {
        self.state().called(agent)
    }

    /// This AI has written part `n` of a comment.
    pub fn commented(&self, by: &Agent, comment: u64, n: usize) {
        let mut state = self.state();
        let called = state.called(by);
        state.wrote.insert((comment, n), (by.id.clone(), called));
    }

    /// Which AI wrote part `n` of a comment, as the window calls it, and its id.
    /// `None` for the person, and for what was there before the board was opened.
    pub fn author(&self, comment: u64, n: usize) -> Option<(String, String)> {
        let state = self.state();
        let (id, called) = state.wrote.get(&(comment, n))?;
        Some((called.clone(), id.clone()))
    }

    /// Which AI should hear at once of what the person writes under this comment: the
    /// one that wrote there last, or if that is closed the one for a new comment.
    pub fn answers(&self, comment: &Comment) -> Option<String> {
        let last = comment.thread.iter().rposition(|m| !m.by.is_empty());
        let author = last.and_then(|n| self.author(comment.id, n));
        let open = author.filter(|(_, id)| self.is_here(id));
        open.map(|(_, id)| id).or_else(|| self.at_work())
    }

    /// Which AI should hear at once of a new comment: the only one that is open, or
    /// the only one of several that works. Else nobody knows which one it is about,
    /// and the person tells one in its app.
    pub fn at_work(&self) -> Option<String> {
        let state = self.state();
        let open: Vec<&Ai> = state.ais.iter().filter(|a| a.is_open()).collect();
        let mut work = open.iter().filter(|a| a.called_within(LATELY));
        match (&open[..], work.next(), work.next()) {
            ([one], ..) => Some(one.id.clone()),
            (_, Some(one), None) => Some(one.id.clone()),
            _ => None,
        }
    }

    /// Those that work, or else those that are there.
    pub fn summary(&self) -> Summary {
        let state = self.state();
        let all = |doing| -> Vec<&Ai> {
            let all = state.ais.iter().filter(|a| a.doing() == doing);
            all.collect()
        };
        let (working, here) = (all(Doing::Working), all(Doing::Here));
        let (doing, does, ais) = match working.is_empty() {
            false => (Doing::Working, "working", working),
            true => (Doing::Here, "connected", here),
        };
        match &ais[..] {
            [] => Summary {
                // Not "connected": an app is known here only once it has used the board.
                text: "No AI at the board".into(),
                doing: Doing::Nothing,
                color: None,
            },
            [ai] => Summary {
                text: format!("{} is {does}", who(&ai.called)),
                doing,
                color: ai.color,
            },
            several => Summary {
                text: format!("{} AIs are {does}", several.len()),
                doing,
                color: None,
            },
        }
    }

    /// When what an AI does changes without a call.
    pub fn settles(&self) -> Option<Duration> {
        let state = self.state();
        // Only one that is done with its calls goes from working to nothing.
        let left = state
            .ais
            .iter()
            .filter(|a| a.calls.is_empty())
            .map(|a| WORKING.saturating_sub(a.last.elapsed()));
        left.filter(|d| !d.is_zero()).min()
    }

    /// The app of an AI is open from now on, or closed. True if the window has
    /// something new to show for it.
    pub fn here(&self, agent: &Agent, there: bool) -> bool {
        let id = &agent.id;
        let mut state = self.state();
        let before = state.find(id).map(|a| (a.doing(), a.is_open()));
        // This can come before its first call. Kept out, it is a stranger.
        if before.is_none() && (!there || state.off) {
            return false;
        }
        let n = state.place_of(agent);
        // Another may have come by that name while nothing was heard of this one.
        let called = there.then(|| state.called(agent));
        let color = state.ais[n].color.or_else(|| state.free_color());
        let ai = &mut state.ais[n];
        ai.called = called.unwrap_or_else(|| ai.called.clone());
        match there {
            true => ai.links += 1,
            false => ai.links = ai.links.saturating_sub(1),
        }
        ai.color = color.filter(|_| ai.is_open());
        ai.left = !ai.is_open();
        if ai.links == 0 && !there {
            // Nothing more comes from it.
            ai.last = Instant::now().checked_sub(WORKING).unwrap_or(ai.last);
        }
        before != Some((ai.doing(), ai.is_open()))
    }

    pub fn is_here(&self, id: &str) -> bool {
        self.state().find(id).is_some_and(Ai::is_open)
    }

    /// Whether the app of this AI was open and has been closed.
    pub fn has_left(&self, id: &str) -> bool {
        self.state().find(id).is_some_and(|a| a.left)
    }

    /// An AI changed something. `step` is the change in the history of the board.
    pub fn did(&self, by: &Agent, what: &str, step: Option<u64>) {
        let mut state = self.state();
        if state.done.len() >= CHANGES {
            state.done.remove(0);
        }
        let by = Done {
            by: state.called(by),
            id: by.id.clone(),
            what: what.into(),
            step,
        };
        state.done.push(by);
    }

    /// Who made this change of the board, and what it was.
    pub fn change(&self, step: u64) -> Option<String> {
        let state = self.state();
        let done = state.done.iter().find(|d| d.step == Some(step))?;
        Some(done.sentence())
    }

    /// What the AIs changed, in order.
    pub fn done(&self) -> Vec<Done> {
        self.state().done.clone()
    }

    pub fn tell(&self, news: News) {
        self.state().news.push(news);
    }

    pub fn take_news(&self) -> Vec<News> {
        std::mem::take(&mut self.state().news)
    }

    /// The person keeps every AI out, or lets them in again. Those that were here
    /// are strangers then.
    pub fn switch(&self, on: bool) {
        let mut state = self.state();
        state.off = !on;
        if !on {
            state.ais.clear();
        }
    }

    pub fn is_off(&self) -> bool {
        self.state().off
    }

    /// What was done was about the board before.
    pub fn forget(&self) {
        let mut state = self.state();
        state.done.clear();
        state.wrote.clear();
        state.news.clear();
    }
}

pub struct Visit<'a> {
    company: &'a Company,
    id: String,
    number: u64,
    /// Whether the window has something new to show for it.
    pub news: bool,
}

impl Visit<'_> {
    /// End it. True if the window has something new to show for that.
    pub fn leave(self) -> bool {
        let kind = || {
            let state = self.company.state();
            state.ais.iter().find(|a| a.id == self.id).map(Ai::doing)
        };
        let before = kind();
        self.end();
        before != kind()
    }

    /// Safe to do twice.
    fn end(&self) {
        let mut state = self.company.state();
        let Some(ai) = state.ais.iter_mut().find(|a| a.id == self.id) else {
            return;
        };
        ai.calls.retain(|c| *c != self.number);
        ai.last = Instant::now();
    }
}

/// Also when the call panics.
impl Drop for Visit<'_> {
    fn drop(&mut self) {
        self.end();
    }
}

impl Done {
    /// The same with the name of the AI.
    pub fn sentence(&self) -> String {
        format!("{} {}", who(&self.by), self.what)
    }
}

/// What a call did to the items, in words. `None` if nothing.
pub fn difference(before: &[Item], after: &[Item]) -> Option<String> {
    let mut old: HashMap<u64, &Item> = before.iter().map(|i| (i.id, i)).collect();
    let (mut added, mut changed) = (0, 0);
    for item in after {
        match old.remove(&item.id) {
            None => added += 1,
            Some(was) if was != item => changed += 1,
            Some(_) => {}
        }
    }
    let deleted = old.len();
    Some(match (added, changed, deleted) {
        (0, 0, 0) => {
            let ids = |all: &[Item]| all.iter().map(|i| i.id).collect::<Vec<_>>();
            if ids(before) == ids(after) {
                return None;
            }
            "changed what lies on top".into()
        }
        (n, 0, 0) => format!("added {}", items(n)),
        (0, n, 0) => format!("changed {}", items(n)),
        (0, 0, n) => format!("deleted {}", items(n)),
        (0, n, d) => format!("changed {} and deleted {d}", items(n)),
        (a, n, 0) => format!("added {} and changed {n}", items(a)),
        (a, 0, d) => format!("added {} and deleted {d}", items(a)),
        (a, n, d) => format!("added {}, changed {n} and deleted {d}", items(a)),
    })
}

/// "1 item" or "5 items".
pub fn items(count: usize) -> String {
    match count {
        1 => "1 item".into(),
        n => format!("{n} items"),
    }
}

/// With no more than so many letters.
fn short(mut text: String, most: usize) -> String {
    if text.chars().count() > most {
        text = text.chars().take(most - 1).collect();
        text.push('…');
    }
    text
}

/// A name from the outside, with what could make it look like another spelled
/// out: line breaks, and letters that turn or hide the text around them.
pub fn plainly(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        let hides = matches!(c,
            '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}');
        if c.is_control() || hides {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use refdesk_core::Shape;

    fn agent(id: &str) -> Agent {
        Agent {
            id: id.into(),
            name: id.into(),
            folder: None,
        }
    }

    fn long_ago(c: &Company, time: Duration) {
        for ai in &mut c.state().ais {
            ai.last = Instant::now().checked_sub(time).unwrap();
        }
    }

    #[test]
    fn the_summary_is_about_those_that_work_or_else_those_that_are_there() {
        let c = Company::default();
        let is = |text: &str, doing| {
            let summary = c.summary();
            assert_eq!((&*summary.text, summary.doing), (text, doing));
        };
        is("No AI at the board", Doing::Nothing);
        let first = c.enter(&agent("One"));
        is("One is working", Doing::Working);
        drop(c.enter(&agent("Two")));
        is("2 AIs are working", Doing::Working);
        assert_eq!(c.summary().color, None);
        long_ago(&c, WORKING);
        is("One is working", Doing::Working);
        assert_eq!(c.settles(), None, "it does not go by itself");
        drop(first);
        assert!(c.settles().is_some());
        long_ago(&c, WORKING);
        is("No AI at the board", Doing::Nothing);
        assert_eq!(c.settles(), None);
        c.here(&agent("One"), true);
        is("One is connected", Doing::Here);
        assert_eq!(c.summary().color, c.color("One"));
        c.here(&agent("Two"), true);
        is("2 AIs are connected", Doing::Here);
        // Another tab of it was closed, and then its app.
        c.here(&agent("One"), true);
        assert!(!c.here(&agent("One"), false));
        assert!(c.here(&agent("One"), false));
        is("Two is connected", Doing::Here);
        // One that is closed just after a call is gone at once.
        drop(c.enter(&agent("Two")));
        assert!(c.here(&agent("Two"), false));
        is("No AI at the board", Doing::Nothing);
    }

    /// Also when the few words at the bottom of the window stay the same.
    #[test]
    fn a_visit_says_whether_the_window_has_something_new_to_show() {
        let c = Company::default();
        let first = c.enter(&agent("One"));
        assert!(first.news && !first.leave(), "still working");
        assert!(!c.enter(&agent("One")).news);
        assert!(c.enter(&agent("Two")).news, "another AI is there");
    }

    #[test]
    fn a_comment_is_told_at_once_only_where_it_is_clear_which_ai_it_is_about() {
        let c = Company::default();
        let comes = |id: &str| {
            drop(c.enter(&agent(id)));
            c.here(&agent(id), true);
        };
        assert_eq!(c.at_work(), None);
        comes("One");
        long_ago(&c, 10 * LATELY);
        assert_eq!(c.at_work().as_deref(), Some("One"), "the only one");
        comes("Two");
        assert_eq!(
            c.at_work().as_deref(),
            Some("Two"),
            "the only one that works"
        );
        // It thinks for longer than it is shown as working.
        long_ago(&c, 2 * WORKING);
        assert_eq!(c.at_work(), None, "both do");
        long_ago(&c, LATELY);
        assert_eq!(c.at_work(), None, "neither does");
        // An answer goes to whoever wrote there, as long as that is open.
        let said = |by: &str| refdesk_core::document::Message {
            by: by.into(),
            text: "a".into(),
            time: 0.,
            extra: Default::default(),
        };
        let comment = Comment {
            id: 7,
            at: [0., 0.],
            on: None,
            uv: None,
            done: false,
            thread: vec![said(""), said("One"), said("")],
            extra: Default::default(),
        };
        assert_eq!(c.answers(&comment), None, "nobody knows which that was");
        c.commented(&agent("One"), 7, 1);
        assert_eq!(c.answers(&comment).as_deref(), Some("One"));
        c.here(&agent("One"), false);
        assert_eq!(c.answers(&comment).as_deref(), Some("Two"));
    }

    #[test]
    fn only_the_latest_changes_are_kept() {
        let c = Company::default();
        for n in 0..2 * CHANGES as u64 {
            c.did(&agent("One"), "added 1 item", Some(n));
        }
        let done = c.done();
        assert_eq!((done.len(), done[0].step), (CHANGES, Some(CHANGES as u64)));
        assert_eq!(c.change(0), None);
        assert_eq!(c.change(150).unwrap(), "One added 1 item");
        c.forget();
        assert!(c.done().is_empty());
    }

    #[test]
    fn a_change_is_said_in_words() {
        let item = |id, x| Item::new(id, Shape::Rect, [x, 0., 1., 1.], "#ffffff", 1.);
        let [a, b, c] = [1, 2, 3].map(|id| item(id, 0.));
        let said = |before: &[&Item], after: &[&Item]| {
            let [before, after] =
                [before, after].map(|l| l.iter().map(|i| (*i).clone()).collect::<Vec<_>>());
            difference(&before, &after)
        };
        let moved = item(1, 9.);
        assert_eq!(said(&[&a, &b], &[&a, &b]), None);
        assert_eq!(said(&[&a], &[&a, &b]).unwrap(), "added 1 item");
        assert_eq!(said(&[&a, &b, &c], &[&b]).unwrap(), "deleted 2 items");
        assert_eq!(
            said(&[&a, &b], &[&b, &a]).unwrap(),
            "changed what lies on top"
        );
        assert_eq!(
            said(&[&a, &b], &[&moved, &c]).unwrap(),
            "added 1 item, changed 1 and deleted 1"
        );
    }

    #[test]
    fn a_crowd_does_not_push_out_one_that_is_open_or_calls() {
        let c = Company::default();
        drop(c.enter(&agent("open")));
        c.here(&agent("open"), true);
        let calls = c.enter(&agent("calls"));
        for n in 0..2 * AIS {
            drop(c.enter(&agent(&n.to_string())));
        }
        assert!(c.is_here("open"));
        assert!(c.name("calls").is_some());
        assert!(c.ais().len() <= AIS);
        drop(calls);
    }

    fn of(id: &str, name: &str, folder: Option<&str>) -> Agent {
        Agent {
            id: id.into(),
            name: name.into(),
            folder: folder.map(str::to_owned),
        }
    }

    #[test]
    fn those_of_one_app_and_folder_get_a_number_that_stays() {
        let c = Company::default();
        let comes = |id: &str, name: &str, folder: Option<&str>| {
            let agent = of(id, name, folder);
            assert_eq!(c.called(&agent), {
                drop(c.enter(&agent));
                c.name(id).unwrap()
            });
            if !c.is_here(id) {
                c.here(&agent, true);
            }
            c.name(id).unwrap()
        };
        assert_eq!(comes("a", "Pi", None), "Pi");
        assert_eq!(comes("b", "Pi", None), "Pi 2");
        assert_eq!(comes("c", "Pi 2", None), "Pi 2 2", "it calls itself that");
        assert_eq!(comes("a", "Pi", None), "Pi");
        assert_eq!(comes("w", "Pi", Some("website")), "Pi · website");
        assert_eq!(comes("x", "Pi", Some("game")), "Pi · game");
        assert_eq!(comes("y", "Pi", Some("game")), "Pi · game 2");
        assert_eq!(comes("z", "Codex", Some("game")), "Codex · game");
        // Also while it is silent for long.
        for ai in &mut c.state().ais {
            ai.last = Instant::now().checked_sub(LATELY).unwrap();
        }
        c.here(&agent("a"), false);
        assert_eq!(comes("b", "Pi", None), "Pi 2");
        // The next one takes the place of the one that has gone, also if that
        // comes back.
        assert_eq!(comes("d", "Pi", None), "Pi");
        assert_eq!(comes("a", "Pi", None), "Pi 3");
        assert_eq!(comes("e", "", None), "AI");
        assert_eq!(comes("f", "", None), "AI 2");
    }

    #[test]
    fn each_that_is_open_has_a_color_of_its_own_while_there_are_enough() {
        let c = Company::default();
        let comes = |id: &str| {
            c.here(&agent(id), true);
            c.color(id).unwrap()
        };
        drop(c.enter(&agent("a")));
        assert_eq!(c.color("a"), None, "nobody knows whether it is open");
        let mut colors: Vec<usize> = ["a", "b", "c", "d", "e", "f"].map(comes).into();
        let b = colors[1];
        assert_eq!(comes("a"), colors[0], "it keeps it");
        colors.sort_unstable();
        colors.dedup();
        assert_eq!(colors.len(), theme::AIS);
        c.here(&agent("b"), false);
        assert_eq!(c.color("b"), None);
        assert_eq!(comes("g"), b, "the one that is free");
        comes("h");
    }

    #[test]
    fn a_strange_name_is_shown_plainly_and_not_at_any_length() {
        let c = Company::default();
        let long = "An assistant with quite a long name";
        for (id, name, folder, called) in [
            ("a", "Pi\u{202e}xedoC", None, "Pi\\u{202e}xedoC"),
            ("b", long, None, "An assistant with quite a l…"),
            ("c", long, None, "An assistant with quite a l… 2"),
            // A folder never looks like an app, nor like more than one word of it.
            ("d", "Pi", Some("Codex"), "Pi · Codex"),
            ("e", "Pi", Some("a · Codex\u{a0}   b"), "Pi · a Codex b"),
            (
                "f",
                "Pi",
                Some("\u{202e}etis\n"),
                "Pi · \\u{202e}etis\\u{a}",
            ),
            (
                "g",
                "Pi",
                Some("a folder with a long name"),
                "Pi · a folder with a lon…",
            ),
            ("h", "Pi", Some(" · "), "Pi"),
        ] {
            drop(c.enter(&of(id, name, folder)));
            assert_eq!(c.name(id).unwrap(), called);
        }
    }
}
