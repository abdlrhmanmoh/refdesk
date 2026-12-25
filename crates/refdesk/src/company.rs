//! Which AIs are at the board and what they do and say, for the person to see.
//! Only the window shows it; without one it is kept and never read.

use refdesk_core::{Item, View};
use refdesk_mcp::Agent;
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// The most AIs, and messages and as many changes, remembered.
const AIS: usize = 32;
const MESSAGES: usize = 100;
/// How long after a call an AI still counts as working: it thinks in between.
pub const WORKING: Duration = Duration::from_secs(15);
/// The same once its wait was answered with a message. Its app may have given up
/// on that wait, and then nobody works.
pub const STARTING: Duration = Duration::from_secs(60);
/// The same once it has come for a message, until it waits for the next one. It
/// may also have been stopped in its own app, which nobody tells us.
pub const THINKING: Duration = Duration::from_secs(600);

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
    /// It gets the person's next message.
    Listening,
    Working,
    /// Its app is open, but it is not at the board.
    Here,
    /// It called this long ago, and may have been closed.
    Nothing(Duration),
}

struct Ai {
    id: String,
    name: String,
    /// Its calls that are not done, by number, and since when it waits in them.
    calls: Vec<(u64, Option<Instant>)>,
    last: Instant,
    /// How long after its last call it still counts as working.
    works: Duration,
    /// How many connections say that its app is open.
    links: usize,
}

impl Ai {
    /// Since when it waits for the person.
    fn waits(&self) -> Option<Instant> {
        self.calls.iter().filter_map(|c| c.1).max()
    }

    /// What it does, without since when.
    fn kind(&self) -> u8 {
        match self.doing() {
            Doing::Listening => 0,
            Doing::Working => 1,
            Doing::Here => 2,
            Doing::Nothing(_) => 3,
        }
    }
    fn doing(&self) -> Doing {
        let ago = self.last.elapsed();
        if self.waits().is_some() {
            Doing::Listening
        } else if !self.calls.is_empty() || ago < self.works {
            Doing::Working
        } else if self.links > 0 {
            Doing::Here
        } else {
            Doing::Nothing(ago)
        }
    }
}

/// What an AI said to the person, or they to it, or what an AI did.
#[derive(Clone)]
pub struct Said {
    /// The AI, or `None` for the person.
    pub by: Option<String>,
    pub text: String,
    pub kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Words,
    /// Which change of the board it was, unless it is one that has no undo.
    Change(Option<u64>),
}

impl Said {
    pub fn is_change(&self) -> bool {
        self.kind != Kind::Words
    }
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
    /// The one that gets a message sent now.
    pub listener: Option<String>,
    /// Else the one that is there.
    pub near: Option<String>,
    pub working: bool,
}

#[derive(Default)]
struct State {
    /// The latest to call comes last.
    ais: Vec<Ai>,
    said: Vec<Said>,
    total: usize,
    /// How many of the last of `said` the person has not put away.
    unread: usize,
    news: Vec<News>,
    off: bool,
    /// Goes up with every call.
    calls: u64,
}

impl State {
    fn keep(&mut self, by: Option<String>, text: &str, kind: Kind) {
        let said = Said {
            by,
            text: text.into(),
            kind,
        };
        // Many changes must not push out what was said.
        let all = self.said.iter().enumerate();
        let same = all.filter(|s| s.1.is_change() == said.is_change());
        let same: Vec<usize> = same.map(|s| s.0).collect();
        if same.len() >= MESSAGES {
            self.said.remove(same[0]);
        }
        self.said.push(said);
    }
}

#[derive(Default)]
pub struct Company(Mutex<State>);

impl Company {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// An AI calls, or starts to wait for the person. Until the visit is dropped.
    pub fn enter(&self, agent: &Agent, waits: bool) -> Visit<'_> {
        let mut state = self.state();
        let now = Instant::now();
        let known = state.ais.iter().position(|a| a.id == agent.id);
        let before = known.map(|n| (n + 1 == state.ais.len(), state.ais[n].kind()));
        let mut ai = match known {
            Some(n) => state.ais.remove(n),
            None => {
                if state.ais.len() >= AIS {
                    state.ais.remove(0);
                }
                Ai {
                    id: agent.id.clone(),
                    name: String::new(),
                    calls: Vec::new(),
                    last: now,
                    works: WORKING,
                    links: 0,
                }
            }
        };
        ai.name.clone_from(&agent.name);
        ai.last = now;
        if waits {
            ai.works = WORKING;
        }
        state.calls += 1;
        let number = state.calls;
        ai.calls.push((number, waits.then_some(now)));
        let news = before != Some((true, ai.kind()));
        state.ais.push(ai);
        Visit {
            company: self,
            id: agent.id.clone(),
            number,
            news,
        }
    }

    /// The AIs, the latest to call first.
    pub fn ais(&self) -> Vec<(String, Doing)> {
        let state = self.state();
        let ais = state.ais.iter().rev();
        ais.map(|a| (a.name.clone(), a.doing())).collect()
    }

    pub fn name(&self, id: &str) -> Option<String> {
        let state = self.state();
        let ai = state.ais.iter().find(|a| a.id == id)?;
        Some(ai.name.clone())
    }

    pub fn summary(&self) -> Summary {
        let state = self.state();
        // A message goes to the one that started waiting last.
        let listening = state.ais.iter().filter(|a| a.waits().is_some());
        let count = listening.clone().count();
        let listener = listening.max_by_key(|a| a.waits());
        let working = state.ais.iter().rev().find(|a| a.doing() == Doing::Working);
        let mut here = state.ais.iter().rev().filter(|a| a.links > 0);
        let near = working.or(here.clone().next());
        let text = match (listener, working) {
            (Some(ai), _) if count == 1 => format!("{} is listening", who(&ai.name)),
            (Some(_), _) => format!("{count} AIs are listening"),
            (None, Some(ai)) => format!("{} is working", who(&ai.name)),
            _ if state.ais.is_empty() => "Connect an AI".into(),
            _ => match (here.next(), here.count()) {
                (None, _) => "No AI connected".into(),
                (Some(ai), 0) => format!("{} is connected", who(&ai.name)),
                (_, others) => format!("{} AIs are connected", others + 1),
            },
        };
        Summary {
            text,
            listener: listener.map(|a| a.name.clone()),
            near: near.map(|a| a.name.clone()),
            working: listener.is_none() && working.is_some(),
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
            .map(|a| a.works.saturating_sub(a.last.elapsed()));
        left.filter(|d| !d.is_zero()).min()
    }

    /// The app of an AI is open from now on, or closed. True if the window has
    /// something new to show for it.
    pub fn here(&self, id: &str, there: bool) -> bool {
        let mut state = self.state();
        let Some(ai) = state.ais.iter_mut().find(|a| a.id == id) else {
            return false;
        };
        let before = ai.kind();
        match there {
            true => ai.links += 1,
            false => ai.links = ai.links.saturating_sub(1),
        }
        if ai.links == 0 && !there {
            // Nothing more comes from it.
            ai.works = WORKING;
            ai.last = Instant::now().checked_sub(WORKING).unwrap_or(ai.last);
        }
        before != ai.kind()
    }

    pub fn is_here(&self, id: &str) -> bool {
        let state = self.state();
        state.ais.iter().any(|a| a.id == id && a.links > 0)
    }

    /// The AI that a message of the person is for: the one that the box for it
    /// names, if its app is known to be open.
    pub fn addressee(&self) -> Option<String> {
        let state = self.state();
        let listening = state.ais.iter().filter(|a| a.waits().is_some());
        let working = || state.ais.iter().rev().find(|a| a.doing() == Doing::Working);
        let here = || state.ais.iter().rev().find(|a| a.links > 0);
        let ai = listening
            .max_by_key(|a| a.waits())
            .or_else(working)
            .or_else(here)?;
        (ai.links > 0).then(|| ai.id.clone())
    }

    /// From now on an AI counts as working for so long after each call.
    pub fn works(&self, id: &str, time: Duration) {
        if let Some(ai) = self.state().ais.iter_mut().find(|a| a.id == id) {
            ai.works = time;
        }
    }

    pub fn say(&self, by: &str, text: &str) {
        let mut state = self.state();
        state.keep(Some(by.into()), text, Kind::Words);
        state.total += 1;
        state.unread = (state.unread + 1).min(MESSAGES);
    }

    /// An AI changed something, which stands between what was said and calls for
    /// nothing. `step` is the change in the history of the board.
    pub fn did(&self, by: &str, what: &str, step: Option<u64>) {
        let kind = Kind::Change(step);
        self.state().keep(Some(by.into()), what, kind);
    }

    /// Who made this change of the board, and what it was.
    pub fn change(&self, step: u64) -> Option<String> {
        let state = self.state();
        let kind = Kind::Change(Some(step));
        let done = state.said.iter().find(|s| s.kind == kind)?;
        Some(sentence(done))
    }

    /// The person said something.
    pub fn hear(&self, text: &str) {
        self.state().keep(None, text, Kind::Words);
    }

    /// Everything said and done, in order.
    pub fn said(&self) -> Vec<Said> {
        self.state().said.clone()
    }

    /// How many messages there have been, to tell a new one.
    pub fn messages(&self) -> usize {
        self.state().total
    }

    /// The latest message that was not put away, and how many came before it.
    pub fn unread(&self) -> Option<(Said, usize)> {
        let state = self.state();
        let before = state.unread.checked_sub(1)?;
        let mut said = state.said.iter().rev().filter(|s| !s.is_change());
        let last = said.find(|s| s.by.is_some())?;
        Some((last.clone(), before))
    }

    pub fn put_away(&self) {
        self.state().unread = 0;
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

    /// What was said and done was about the board before.
    pub fn forget(&self) {
        let mut state = self.state();
        state.said.clear();
        state.unread = 0;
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
            state.ais.iter().find(|a| a.id == self.id).map(Ai::kind)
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
        ai.calls.retain(|c| c.0 != self.number);
        ai.last = Instant::now();
    }
}

/// Also when the call panics.
impl Drop for Visit<'_> {
    fn drop(&mut self) {
        self.end();
    }
}

/// What an AI did, with its name.
pub fn sentence(done: &Said) -> String {
    let by = who(done.by.as_deref().unwrap_or_default());
    format!("{by} {}", done.text)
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
        }
    }

    #[test]
    fn the_summary_names_who_gets_a_message() {
        let c = Company::default();
        assert_eq!(c.summary().text, "Connect an AI");
        let first = c.enter(&agent("One"), true);
        assert_eq!(c.summary().text, "One is listening");
        let second = c.enter(&agent("Two"), true);
        // One calls something else meanwhile, which makes it no later a listener.
        drop(c.enter(&agent("One"), false));
        assert_eq!(c.summary().text, "2 AIs are listening");
        assert_eq!(c.summary().listener.as_deref(), Some("Two"));
        drop(second);
        assert_eq!(c.summary().listener.as_deref(), Some("One"));
        drop(first);
        let summary = c.summary();
        assert!(summary.working && summary.listener.is_none());
        assert!(c.settles().is_some());
        for ai in &mut c.state().ais {
            ai.last = Instant::now().checked_sub(WORKING * 2).unwrap();
        }
        assert_eq!(c.summary().text, "No AI connected");
        assert_eq!(c.settles(), None);
    }

    /// Also when the few words at the bottom of the window stay the same.
    #[test]
    fn a_visit_says_whether_the_window_has_something_new_to_show() {
        let c = Company::default();
        let listening = c.enter(&agent("One"), true);
        assert!(listening.news);
        assert_eq!(c.settles(), None, "it does not go from working to nothing");
        let before = c.summary();
        let second = c.enter(&agent("Two"), false);
        assert!(second.news, "another AI is there");
        assert_eq!(c.summary().text, before.text);
        assert!(!second.leave(), "still working");
        let again = c.enter(&agent("Two"), false);
        assert!(!again.news && !again.leave());
        assert!(listening.leave(), "no longer listening");
    }

    #[test]
    fn an_ai_that_thinks_or_rests_is_still_there() {
        let c = Company::default();
        let past = |time: Duration| {
            for ai in &mut c.state().ais {
                ai.last = Instant::now().checked_sub(time).unwrap();
            }
        };
        drop(c.enter(&agent("Pi"), true));
        assert!(!c.here("Pi", true), "still working");
        c.works("Pi", THINKING);
        past(Duration::from_secs(120));
        assert_eq!(c.summary().text, "Pi is working");
        assert!(c.settles().is_some());
        // It draws, and thinks on.
        drop(c.enter(&agent("Pi"), false));
        past(Duration::from_secs(120));
        assert_eq!(c.summary().text, "Pi is working");
        // It waits for the next message, and is stopped.
        drop(c.enter(&agent("Pi"), true));
        past(Duration::from_secs(60));
        assert_eq!(c.summary().text, "Pi is connected");
        assert_eq!(c.summary().near.as_deref(), Some("Pi"));
        assert_eq!(c.settles(), None);
        // Another tab of it was closed, and then its app.
        assert!(!c.here("Pi", true));
        assert!(!c.here("Pi", false));
        assert!(c.here("Pi", false));
        assert_eq!(c.summary().text, "No AI connected");

        // One that is closed while it thinks is gone at once.
        drop(c.enter(&agent("Pi"), true));
        c.here("Pi", true);
        c.works("Pi", THINKING);
        assert!(c.here("Pi", false));
        assert_eq!(c.summary().text, "No AI connected");
    }

    #[test]
    fn messages_stay_until_they_are_put_away() {
        let c = Company::default();
        assert!(c.unread().is_none());
        c.say("One", "first");
        c.say("Two", "second");
        let (latest, before) = c.unread().unwrap();
        assert_eq!((latest.by.as_deref(), before), (Some("Two"), 1));
        c.put_away();
        assert!(c.unread().is_none());
        assert_eq!(c.said().len(), 2);
        for n in 0..2 * MESSAGES {
            c.say("One", &n.to_string());
        }
        assert_eq!(c.unread().unwrap().1, MESSAGES - 1);
    }

    #[test]
    fn changes_do_not_push_out_what_was_said_nor_call_for_the_person() {
        let c = Company::default();
        c.say("One", "look");
        for n in 0..2 * MESSAGES as u64 {
            c.did("One", "added 1 item", Some(n));
        }
        c.hear("fine");
        let said = c.said();
        assert_eq!(said.len(), MESSAGES + 2);
        assert_eq!(
            (&*said[0].text, &*said[MESSAGES + 1].text),
            ("look", "fine")
        );
        assert!(said[1].kind == Kind::Change(Some(MESSAGES as u64)));
        assert_eq!(c.messages(), 1);
        let (latest, before) = c.unread().unwrap();
        assert_eq!((&*latest.text, before), ("look", 0));
        assert_eq!(c.change(0), None);
        assert_eq!(c.change(150).unwrap(), "One added 1 item");
        c.forget();
        assert!(c.said().is_empty());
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
}
