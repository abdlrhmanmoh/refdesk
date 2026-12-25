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
use std::collections::{BTreeSet, HashSet};

/// The most changes of all AIs together that are kept, as each holds copies of
/// items. A client that reconnects is a new AI, so their number says nothing.
const STEPS: usize = 8 * HISTORY;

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
    /// The list with the oldest step, which is its first, and how old that is.
    fn oldest(&self) -> Option<(u64, bool)> {
        let first = |steps: &[Step], redo| steps.first().map(|s| (s.seq, redo));
        let firsts = [first(&self.undo, false), first(&self.redo, true)];
        firsts.into_iter().flatten().min()
    }
    fn len(&self) -> usize {
        self.undo.len() + self.redo.len()
    }
}

struct Ai {
    id: String,
    history: History,
    /// It will not come back for its changes, so they go first.
    closed: bool,
}

#[derive(Default)]
pub(super) struct Histories {
    person: History,
    ais: Vec<Ai>,
    /// The AI whose changes are being made now, or the person.
    author: Option<String>,
    stamps: Stamps,
    seq: u64,
    /// The latest changes of AIs that were taken back and not brought back since.
    back: BTreeSet<u64>,
    /// What the person has not yet been told was left alone.
    notice: Option<String>,
}

impl Histories {
    fn of(&mut self, ai: Option<&str>) -> &mut History {
        let Some(ai) = ai else {
            return &mut self.person;
        };
        let n = match self.ais.iter().position(|a| a.id == ai) {
            Some(n) => n,
            None => {
                self.ais.push(Ai {
                    id: ai.to_owned(),
                    history: History::default(),
                    closed: false,
                });
                self.ais.len() - 1
            }
        };
        &mut self.ais[n].history
    }
    /// Forget the oldest changes over the limit, those of AIs that are closed first.
    fn trim(&mut self) {
        let count: usize = self.ais.iter().map(|a| a.history.len()).sum();
        for _ in STEPS..count {
            let steps = self.ais.iter_mut().filter_map(|a| {
                let (seq, redo) = a.history.oldest()?;
                Some(((!a.closed, seq), a.history.stack(redo)))
            });
            if let Some((_, steps)) = steps.min_by_key(|s| s.0) {
                steps.remove(0);
            }
        }
        self.ais.retain(|a| a.history.len() > 0);
    }
    /// Remember that this change of an AI was taken back.
    fn take_back(&mut self, id: u64) {
        self.back.insert(id);
        if self.back.len() > STEPS {
            self.back.pop_first();
        }
    }
    fn get(&self, ai: Option<&str>) -> Option<&History> {
        match ai {
            None => Some(&self.person),
            Some(ai) => self.ais.iter().find(|a| a.id == ai).map(|a| &a.history),
        }
    }
    /// The AI whose change is the latest.
    fn last_ai(&self) -> Option<&str> {
        let last = |h: &History| h.undo.last().map(|s| s.seq);
        let ais = self.ais.iter().filter(|a| !a.history.undo.is_empty());
        let latest = ais.max_by_key(|a| last(&a.history));
        latest.map(|a| a.id.as_str())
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
        self.trim();
    }

    /// The change `id` of an AI, whose it is and where in its history, while it
    /// can be taken back.
    fn find(&self, id: u64) -> Option<(&str, usize)> {
        self.ais.iter().find_map(|ai| {
            let at = ai.history.undo.iter().position(|s| s.id == id)?;
            Some((ai.id.as_str(), at))
        })
    }

    /// Items some history can still bring back.
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        std::iter::once(&self.person)
            .chain(self.ais.iter().map(|a| &a.history))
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

    /// The app of the AI `id` was closed. What it did can still be taken back, as
    /// long as there is room for that beside what the others do.
    pub fn ai_closed(&mut self, id: &str) {
        let ai = self.histories.ais.iter_mut().find(|a| a.id == id);
        if let Some(ai) = ai {
            ai.closed = true;
        }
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
                    if ai.is_some() {
                        self.histories.take_back(step.id);
                    }
                    (done.id, done.theirs) = (step.id, step.theirs);
                    self.histories.of(ai).redo.push(done);
                }
                Take::Own(ai, true) => {
                    if let Some((theirs, original)) = &step.theirs {
                        let history = self.histories.of(Some(theirs));
                        history.undo.retain(|s| s.id != original.id);
                        self.histories.take_back(original.id);
                    }
                    self.histories.back.remove(&step.id);
                    (done.id, done.theirs) = (step.id, step.theirs);
                    self.histories.of(ai).done(done);
                }
                Take::Theirs(ai) | Take::Chosen(ai, _) => {
                    self.histories.take_back(step.id);
                    done.theirs = Some((ai.to_owned(), Box::new(step)));
                    self.histories.person.done(done);
                    self.histories.person.redo.clear();
                }
            }
            self.histories.trim();
            self.prune_selection();
            if let Some(items) = older {
                self.keep_version(items);
            }
            return Ok(left);
        }
    }
}
