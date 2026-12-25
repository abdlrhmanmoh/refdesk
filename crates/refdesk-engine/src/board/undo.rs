//! Whose change was whose. The person has one history and each AI its own:
//! nobody's undo takes back another's work, except that the person can take
//! back an AI's, the latest with `undo_ai` or any other with `undo_step`.
use super::{
    Board, HISTORY, Left,
    patch::{Marks, Name, Stamps, Step},
};
use anyhow::{Context, Result, bail, ensure};
use refdesk_core::{
    Item,
    document::{Document, Navigation},
};
use std::collections::HashSet;

/// The most AIs whose histories are kept. A client that reconnects is a new one.
const AIS: usize = 8;

#[derive(Default)]
struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
}

impl History {
    fn stack(&mut self, redo: bool) -> &mut Vec<Step> {
        if redo { &mut self.redo } else { &mut self.undo }
    }
    /// Add a step in its place by age, dropping the oldest over the limit.
    fn done(&mut self, step: Step) {
        let at = self.undo.partition_point(|s| s.seq < step.seq);
        self.undo.insert(at, step);
        if self.undo.len() > HISTORY {
            self.undo.remove(0);
        }
    }
    fn latest(&self) -> u64 {
        let steps = self.undo.iter().chain(&self.redo);
        steps.map(|s| s.seq).max().unwrap_or(0)
    }
}

#[derive(Default)]
pub(super) struct Histories {
    person: History,
    ais: Vec<(String, History)>,
    /// The AI whose changes are being made now, or the person.
    author: Option<String>,
    stamps: Stamps,
    seq: u64,
    /// The changes that were taken back and not brought back since.
    back: HashSet<u64>,
    /// What the person has not yet been told was left alone.
    notice: Option<String>,
}

impl Histories {
    fn of(&mut self, ai: Option<&str>) -> &mut History {
        let Some(ai) = ai else {
            return &mut self.person;
        };
        let n = match self.ais.iter().position(|a| a.0 == ai) {
            Some(n) => n,
            None => {
                if self.ais.len() >= AIS {
                    let idle = (0..self.ais.len()).min_by_key(|&n| self.ais[n].1.latest());
                    self.ais.remove(idle.unwrap_or(0));
                }
                self.ais.push((ai.to_owned(), History::default()));
                self.ais.len() - 1
            }
        };
        &mut self.ais[n].1
    }
    fn get(&self, ai: Option<&str>) -> Option<&History> {
        match ai {
            None => Some(&self.person),
            Some(ai) => self.ais.iter().find(|a| a.0 == ai).map(|a| &a.1),
        }
    }
    /// The AI whose change is the latest.
    fn last_ai(&self) -> Option<&str> {
        let last = |h: &History| h.undo.last().map(|s| s.seq);
        let ais = self.ais.iter().filter(|a| !a.1.undo.is_empty());
        ais.max_by_key(|a| last(&a.1)).map(|a| a.0.as_str())
    }

    pub fn between(&self, before: &[Item], doc: &mut Document) -> (Step, Marks) {
        Step::between(self.seq + 1, before, doc, &self.stamps)
    }
    pub fn named(&self, before: &Navigation, name: Name) -> (Step, Marks) {
        Step::named(self.seq + 1, before, name, &self.stamps)
    }
    /// A new change by the current author, which ends what they could redo.
    pub fn record(&mut self, step: Step, marks: Marks) {
        self.seq = step.seq;
        marks.keep(&mut self.stamps);
        let author = self.author.clone();
        let history = self.of(author.as_deref());
        history.done(step);
        history.redo.clear();
    }

    /// The change `id` of an AI, whose it is and where in its history, while it
    /// can be taken back.
    fn find(&self, id: u64) -> Option<(&str, usize)> {
        self.ais.iter().find_map(|(ai, history)| {
            let at = history.undo.iter().position(|s| s.id == id)?;
            Some((ai.as_str(), at))
        })
    }

    /// Items some history can still bring back.
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        std::iter::once(&self.person)
            .chain(self.ais.iter().map(|a| &a.1))
            .flat_map(|h| h.undo.iter().chain(&h.redo))
            .flat_map(Step::items)
    }
}

/// Which step to take back.
#[derive(Clone, Copy)]
enum Take<'a> {
    /// An author's own, to undo or redo it.
    Own(Option<&'a str>, bool),
    /// An AI's latest, by the person.
    Theirs(&'a str),
    /// The one at this place in an AI's history, by the person.
    Chosen(&'a str, usize),
}

impl Board {
    /// Run `change` as the AI `id`: what it changes is that AI's to undo, not
    /// the person's. Everything outside is the person's.
    pub fn as_ai<T>(&mut self, id: &str, change: impl FnOnce(&mut Self) -> T) -> T {
        struct Back<'a>(&'a mut Board, Option<String>);
        impl Drop for Back<'_> {
            fn drop(&mut self) {
                self.0.histories.author = self.1.take();
            }
        }
        let before = self.histories.author.replace(id.to_owned());
        let back = Back(self, before);
        change(back.0)
    }

    /// The person's own undo or redo.
    pub fn can_undo(&self) -> bool {
        self.can_history(None, false)
    }
    pub fn can_redo(&self) -> bool {
        self.can_history(None, true)
    }
    /// The same for an AI, or for the person with None.
    pub fn can_history(&self, ai: Option<&str>, redo: bool) -> bool {
        self.histories
            .get(ai)
            .is_some_and(|h| !if redo { &h.redo } else { &h.undo }.is_empty())
    }
    pub fn can_undo_ai(&self) -> bool {
        self.last_ai().is_some()
    }
    /// The AI whose change `undo_ai` would take back.
    pub fn last_ai(&self) -> Option<&str> {
        self.histories.last_ai()
    }

    /// Undo, or redo, the person's own last change. What others changed since
    /// is left alone, and `take_notice` then says what. Comments and the board
    /// color are not part of history.
    pub fn history(&mut self, redo: bool) -> Result<()> {
        let left = self.history_of(None, redo)?;
        self.tell(left);
        Ok(())
    }

    /// `history` for an AI, or for the person with None. Returns what was left.
    pub fn history_of(&mut self, ai: Option<&str>, redo: bool) -> Result<Left> {
        self.take(Take::Own(ai, redo))
    }

    /// The person takes back the latest change by any AI. It is the person's
    /// own change then, so their undo brings it back.
    pub fn undo_ai(&mut self) -> Result<()> {
        let ai = self
            .histories
            .last_ai()
            .context("No AI change to undo")?
            .to_owned();
        let left = self.take(Take::Theirs(&ai))?;
        self.tell(left);
        Ok(())
    }

    /// The person takes back this change by an AI, whatever it did since. That is
    /// their own change, as with `undo_ai`. One of which nothing can be taken
    /// back now stays, as that may be different later.
    pub fn undo_step(&mut self, id: u64) -> Result<()> {
        let (ai, at) = self
            .histories
            .find(id)
            .context("That change can no longer be taken back")?;
        let ai = ai.to_owned();
        let left = self.take(Take::Chosen(&ai, at))?;
        self.tell(left);
        Ok(())
    }

    /// The latest change of an AI that can be taken back. The number stays the
    /// same when it is taken back and done again.
    pub fn last_step(&self, ai: &str) -> Option<u64> {
        self.histories.get(Some(ai))?.undo.last().map(|s| s.id)
    }
    pub fn can_undo_step(&self, id: u64) -> bool {
        self.histories.find(id).is_some()
    }
    pub fn is_taken_back(&self, id: u64) -> bool {
        self.histories.back.contains(&id)
    }
    /// What this change of an AI made or altered, as far as it is on the board.
    pub fn items_of_step(&self, id: u64) -> Vec<&Item> {
        let Some((ai, at)) = self.histories.find(id) else {
            return Vec::new();
        };
        let step = self.histories.get(Some(ai)).map(|h| &h.undo[at]);
        let ids: HashSet<u64> = step
            .iter()
            .flat_map(|s| s.touched())
            .map(|i| i.id)
            .collect();
        let items = self.doc.items.iter();
        items.filter(|i| ids.contains(&i.id)).collect()
    }

    fn tell(&mut self, left: Left) {
        self.histories.notice = (!left.is_empty()).then(|| format!("Left as it is: {left}"));
    }

    /// What the person's last undo, redo or "Undo AI" left alone, once.
    pub fn take_notice(&mut self) -> Option<String> {
        self.histories.notice.take()
    }

    /// Take one step back. A step is used up even if nothing of it can be
    /// taken back, so that the next undo moves on; one that there is nothing
    /// left to do for is passed over. One that was chosen stays instead.
    fn take(&mut self, take: Take) -> Result<Left> {
        self.idle_only()?;
        let (from, redo) = match take {
            Take::Own(ai, redo) => (ai, redo),
            Take::Theirs(ai) | Take::Chosen(ai, _) => (Some(ai), false),
        };
        // The person's own say covers locks; an AI must respect them.
        let respect_locks = matches!(take, Take::Own(Some(_), _));
        loop {
            let stack = self.histories.of(from).stack(redo);
            let at = match take {
                Take::Chosen(_, at) => Some(at),
                _ => stack.len().checked_sub(1),
            };
            let at = at.context("Nothing to restore")?;
            let step = stack.remove(at);
            let older = self
                .version_due(&self.doc.items)
                .then(|| self.doc.items.clone());
            let items = self.doc.items.clone();
            let navigation = self.doc.navigation.clone();
            let seq = self.histories.seq + 1;
            let (mut done, marks, left) =
                step.take_back(seq, &mut self.doc, &self.histories.stamps, respect_locks);
            if done.is_empty() {
                self.doc.items = items;
                self.doc.navigation = navigation;
                if let Take::Chosen(..) = take {
                    self.histories.of(from).stack(redo).insert(at, step);
                    ensure!(!left.is_empty(), "Nothing is left of that change");
                    bail!("Nothing could be taken back. Left as it is: {left}");
                }
                if left.is_empty() {
                    continue;
                }
                bail!(
                    "Nothing could be taken back, so that step is dropped. Left as it is: {left}"
                );
            }
            let format = self.advance();
            if let Err(e) = self.save() {
                self.doc.revision -= 1;
                self.doc.format = format;
                self.doc.items = items;
                self.doc.navigation = navigation;
                self.histories.of(from).stack(redo).insert(at, step);
                return Err(e);
            }
            self.histories.seq = seq;
            marks.keep(&mut self.histories.stamps);
            match take {
                Take::Own(ai, false) => {
                    // Undoing "Undo AI" gives the AI its step back.
                    if let Some((theirs, original)) = &step.theirs {
                        let history = self.histories.of(Some(theirs));
                        history.done((**original).clone());
                        self.histories.back.remove(&original.id);
                    }
                    self.histories.back.insert(step.id);
                    (done.id, done.theirs) = (step.id, step.theirs);
                    self.histories.of(ai).redo.push(done);
                }
                Take::Own(ai, true) => {
                    if let Some((theirs, original)) = &step.theirs {
                        let history = self.histories.of(Some(theirs));
                        history.undo.retain(|s| s.id != original.id);
                        self.histories.back.insert(original.id);
                    }
                    self.histories.back.remove(&step.id);
                    (done.id, done.theirs) = (step.id, step.theirs);
                    self.histories.of(ai).done(done);
                }
                Take::Theirs(ai) | Take::Chosen(ai, _) => {
                    self.histories.back.insert(step.id);
                    done.theirs = Some((ai.to_owned(), Box::new(step)));
                    self.histories.person.done(done);
                    self.histories.person.redo.clear();
                }
            }
            self.prune_selection();
            if let Some(items) = older {
                self.keep_version(items);
            }
            return Ok(left);
        }
    }
}
