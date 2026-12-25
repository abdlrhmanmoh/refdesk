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
/// How much of the name that an AI gives itself is shown, in letters.
const NAME: usize = 28;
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
    /// The name it gives itself.
    name: String,
    /// What the window calls it: see [`State::label`].
    called: String,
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
    fn is_gone(&self) -> bool {
        matches!(self.doing(), Doing::Nothing(_))
    }
}

/// An AI, as the window shows it.
pub struct Seen {
    pub id: String,
    /// The name it gives itself, which another can have too.
    pub name: String,
    pub called: String,
    pub doing: Doing,
    /// Its app is known to be open.
    pub open: bool,
}

/// What an AI said to the person, or they to it, or what an AI did.
#[derive(Clone)]
pub struct Said {
    /// The AI, or `None` for the person.
    pub by: Option<String>,
    /// Which one that is, to answer it.
    pub id: Option<String>,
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
    /// The same AI, if its app is known to be open.
    pub to: Option<String>,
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
    /// The AI that the person writes to, until its app is closed.
    picked: Option<String>,
    /// The one they answer, which comes first until that is over.
    answered: Option<String>,
}

impl State {
    fn find(&self, id: &str) -> Option<&Ai> {
        self.ais.iter().find(|a| a.id == id)
    }

    /// What to call the AI `id`, which gives itself this name: that name, or with
    /// a number where another that is here is called so.
    fn label(&self, id: &str, name: &str) -> String {
        let mut name = plainly(name);
        if name.is_empty() {
            name = "AI".into();
        }
        if name.chars().count() > NAME {
            name = name.chars().take(NAME - 1).collect();
            name.push('…');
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

    /// The AI that the person chose to write to.
    fn chosen(&self) -> Option<&Ai> {
        let chosen = [&self.answered, &self.picked];
        let mut chosen = chosen.into_iter().flatten().filter_map(|id| self.find(id));
        chosen.find(|a| a.links > 0)
    }

    fn keep(&mut self, by: Option<&Agent>, text: &str, kind: Kind) {
        let said = Said {
            by: by.map(|agent| self.called(agent)),
            id: by.map(|agent| agent.id.clone()),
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

    fn called(&self, agent: &Agent) -> String {
        match self.find(&agent.id) {
            Some(ai) if !ai.is_gone() => ai.called.clone(),
            _ => self.label(&agent.id, &agent.name),
        }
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
                    called: String::new(),
                    calls: Vec::new(),
                    last: now,
                    works: WORKING,
                    links: 0,
                }
            }
        };
        // Kept while it is here, whoever else comes and goes.
        if ai.called.is_empty() || ai.name != agent.name || ai.is_gone() {
            ai.called = state.label(&agent.id, &agent.name);
        }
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
    pub fn ais(&self) -> Vec<Seen> {
        let state = self.state();
        let ais = state.ais.iter().rev().map(|a| Seen {
            id: a.id.clone(),
            name: a.name.clone(),
            called: a.called.clone(),
            doing: a.doing(),
            open: a.links > 0,
        });
        ais.collect()
    }

    /// What the window calls the AI with this id.
    pub fn name(&self, id: &str) -> Option<String> {
        self.state().find(id).map(|a| a.called.clone())
    }

    /// The same for one that may only be about to come.
    pub fn called(&self, agent: &Agent) -> String {
        self.state().called(agent)
    }

    /// From now on the person writes to this AI, while its app is open.
    pub fn pick(&self, id: &str) {
        let mut state = self.state();
        state.picked = Some(id.into());
        state.answered = None;
    }

    /// They answer this one, whichever they picked, or are done with that. True if
    /// that is new.
    pub fn answer(&self, id: Option<String>) -> bool {
        let mut state = self.state();
        let new = state.answered != id;
        state.answered = id;
        new
    }

    /// The AI that the person chose to write to, if its app is open.
    pub fn chosen(&self) -> Option<String> {
        self.state().chosen().map(|a| a.id.clone())
    }

    /// Whom a message of the person is for: the AI they chose, else the one that
    /// started waiting last, else one that works, else one that is there.
    pub fn summary(&self) -> Summary {
        let state = self.state();
        let chosen = state.chosen();
        let listening = state.ais.iter().filter(|a| a.waits().is_some());
        let count = listening.clone().count();
        let latest = listening.max_by_key(|a| a.waits());
        let working = state.ais.iter().rev().find(|a| a.doing() == Doing::Working);
        let here = state.ais.iter().rev().filter(|a| a.links > 0);
        let ai = chosen.or(latest).or(working).or(here.clone().next());
        let doing = ai.map(Ai::doing);
        let text = match (ai, doing) {
            (Some(_), Some(Doing::Listening)) if chosen.is_none() && count > 1 => {
                format!("{count} AIs are listening")
            }
            (Some(ai), Some(Doing::Listening)) => format!("{} is listening", who(&ai.called)),
            (Some(ai), Some(Doing::Working)) => format!("{} is working", who(&ai.called)),
            (Some(ai), _) => match here.count() {
                n @ 2.. if chosen.is_none() => format!("{n} AIs are connected"),
                _ => format!("{} is connected", who(&ai.called)),
            },
            _ if state.ais.is_empty() => "Connect an AI".into(),
            _ => "No AI connected".into(),
        };
        let name = ai.map(|a| a.called.clone());
        let listens = doing == Some(Doing::Listening);
        Summary {
            text,
            listener: name.clone().filter(|_| listens),
            near: name.filter(|_| !listens),
            working: doing == Some(Doing::Working),
            to: ai.filter(|a| a.links > 0).map(|a| a.id.clone()),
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
        let Some(n) = state.ais.iter().position(|a| a.id == id) else {
            return false;
        };
        // Another may have come by that name while nothing was heard of this one.
        let gone = there && state.ais[n].is_gone();
        let called = gone.then(|| state.label(id, &state.ais[n].name));
        let ai = &mut state.ais[n];
        if let Some(called) = called {
            ai.called = called;
        }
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
        let (closed, news) = (ai.links == 0, before != ai.kind());
        if closed {
            // If it comes back it is chosen like any other.
            state.picked.take_if(|picked| picked == id);
            state.answered.take_if(|answered| answered == id);
        }
        news
    }

    pub fn is_here(&self, id: &str) -> bool {
        let state = self.state();
        state.ais.iter().any(|a| a.id == id && a.links > 0)
    }

    /// The AI that a message of the person is for: the one that the box for it
    /// names, if its app is known to be open.
    #[cfg(test)]
    pub fn addressee(&self) -> Option<String> {
        self.summary().to
    }

    /// From now on an AI counts as working for so long after each call.
    pub fn works(&self, id: &str, time: Duration) {
        if let Some(ai) = self.state().ais.iter_mut().find(|a| a.id == id) {
            ai.works = time;
        }
    }

    pub fn say(&self, by: &Agent, text: &str) {
        let mut state = self.state();
        state.keep(Some(by), text, Kind::Words);
        state.total += 1;
        state.unread = (state.unread + 1).min(MESSAGES);
    }

    /// An AI changed something, which stands between what was said and calls for
    /// nothing. `step` is the change in the history of the board.
    pub fn did(&self, by: &Agent, what: &str, step: Option<u64>) {
        let kind = Kind::Change(step);
        self.state().keep(Some(by), what, kind);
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
            (state.picked, state.answered) = (None, None);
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
        c.say(&agent("One"), "first");
        c.say(&agent("Two"), "second");
        let (latest, before) = c.unread().unwrap();
        assert_eq!((latest.by.as_deref(), before), (Some("Two"), 1));
        c.put_away();
        assert!(c.unread().is_none());
        assert_eq!(c.said().len(), 2);
        for n in 0..2 * MESSAGES {
            c.say(&agent("One"), &n.to_string());
        }
        assert_eq!(c.unread().unwrap().1, MESSAGES - 1);
    }

    #[test]
    fn changes_do_not_push_out_what_was_said_nor_call_for_the_person() {
        let c = Company::default();
        c.say(&agent("One"), "look");
        for n in 0..2 * MESSAGES as u64 {
            c.did(&agent("One"), "added 1 item", Some(n));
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

    #[test]
    fn those_with_one_name_get_a_number_that_stays() {
        let c = Company::default();
        let comes = |id: &str, name: &str| {
            let agent = Agent {
                id: id.into(),
                name: name.into(),
            };
            assert_eq!(c.called(&agent), {
                drop(c.enter(&agent, false));
                c.name(id).unwrap()
            });
            if !c.is_here(id) {
                c.here(id, true);
            }
            c.name(id).unwrap()
        };
        assert_eq!(comes("a", "Pi"), "Pi");
        assert_eq!(comes("b", "Pi"), "Pi 2");
        assert_eq!(comes("c", "Pi 2"), "Pi 2 2", "it calls itself that");
        assert_eq!(comes("a", "Pi"), "Pi");
        c.here("a", false);
        assert_eq!(comes("b", "Pi"), "Pi 2");
        // The next one takes the place of the one that has gone, also if that
        // comes back.
        assert_eq!(comes("d", "Pi"), "Pi");
        assert_eq!(comes("a", "Pi"), "Pi 3");
        assert_eq!(comes("e", ""), "AI");
        assert_eq!(comes("f", ""), "AI 2");
    }

    #[test]
    fn a_strange_name_is_shown_plainly_and_not_at_any_length() {
        let c = Company::default();
        let long = "An assistant with quite a long name";
        for (id, name, called) in [
            ("a", "Pi\u{202e}xedoC", "Pi\\u{202e}xedoC"),
            ("b", long, "An assistant with quite a l…"),
            ("c", long, "An assistant with quite a l… 2"),
        ] {
            let agent = Agent {
                id: id.into(),
                name: name.into(),
            };
            drop(c.enter(&agent, false));
            assert_eq!(c.name(id).unwrap(), called);
        }
    }

    #[test]
    fn the_person_s_choice_holds_while_that_app_is_open() {
        let c = Company::default();
        for id in ["One", "Two", "Three"] {
            drop(c.enter(&agent(id), false));
            c.here(id, true);
        }
        let to = || c.addressee().unwrap();
        assert_eq!(to(), "Three");
        c.pick("One");
        let waits = c.enter(&agent("Two"), true);
        assert_eq!((to(), &*c.summary().text), ("One".into(), "One is working"));
        c.answer(Some("Two".into()));
        assert_eq!(c.summary().text, "Two is listening");
        c.answer(None);
        assert_eq!(to(), "One");
        c.here("One", false);
        assert_eq!((to(), c.chosen()), ("Two".into(), None));
        c.here("One", true);
        assert_eq!(to(), "Two");
        drop(waits);
    }
}
