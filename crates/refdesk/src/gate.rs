//! Which files an AI may have Refdesk read. Every path that comes from an AI passes
//! here.
//!
//! In the window all files of this computer are free: the AI apps have rules of
//! their own for what their AI may read, and one that works alone for hours must not
//! wait for a second yes. An app that keeps its AI from files could be got around this
//! way, so the person can have Refdesk ask. On a share it always asks, as to look
//! there is to sign in to whatever server the AI names.
//!
//! When it asks, free are the files in the board's own folder. For any other the
//! person is asked in the window, once per folder; without a window there are only
//! the folders given with `--allow`. What the person allows lasts as long as the
//! board is open in the window and is never written down. A question that nobody
//! answered in time stays, and can still be answered when its AI has gone on.
//!
//! Whether a file is there is no reason to ask or not: an AI that may not read
//! a folder is not told what is in it.

use crate::host::Wake;
use anyhow::{Context, Result, bail, ensure};
use refdesk_engine::{archive::Storage, assets, platform};
use refdesk_mcp::{Agent, LONGEST_ASK, Stop};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

/// How long a question is up. Common AI apps give up on a call after 60 s.
const PATIENCE: Duration = Duration::from_secs(50);
/// How long a no also answers what the same AI asks of the same folder next:
/// apps send a file per call, and those behind the first come right after it.
const SAME_NO: Duration = Duration::from_secs(5);
/// Longer than any path that works on Linux and macOS, and than any in use on
/// Windows.
const LONGEST_PATH: usize = 4096;
/// The most questions kept that no AI waits for any more.
const LATE: usize = 10;

pub const LEAVING: &str = "Refdesk is closing or opening another board, so nothing was changed. \
                           Read the board again before trying again.";

/// What may be read for one call.
#[derive(Clone, Default)]
pub struct Allowed {
    /// With all that is below them. Resolved, like all paths here.
    folders: Vec<PathBuf>,
    files: Vec<PathBuf>,
    /// All that is on this computer.
    computer: bool,
    /// Whether there is a person who could allow more.
    person: bool,
}

impl Allowed {
    /// Without a window: the board's folder and those given with `--allow`.
    pub fn headless(storage: &Storage, given: &[PathBuf]) -> Self {
        let mut folders = given.to_vec();
        folders.push(own_folder(storage));
        Self {
            folders,
            ..Self::default()
        }
    }

    fn covers(&self, real: &Path) -> bool {
        self.computer && !platform::is_remote(real)
            || self.folders.iter().any(|f| real.starts_with(f))
            || self.files.iter().any(|f| f == real)
    }

    fn may(&self, path: &Path) -> bool {
        self.resolve(path).is_ok_and(|real| self.covers(&real))
    }

    fn resolve(&self, path: &Path) -> Result<PathBuf> {
        ensure!(path.is_absolute(), "provide an absolute file path");
        ensure!(
            path.as_os_str().len() <= LONGEST_PATH,
            "this file path is too long"
        );
        // To look at a share is to sign in to whatever server the AI names, so
        // the person is asked before that.
        if platform::is_remote(path) && !self.covers(&platform::plain(path)) {
            return Ok(platform::plain(path));
        }
        Ok(platform::resolve(path))
    }

    /// The files that the models among `paths` are made of and that may not be
    /// read yet. What a model names is only known once it may be read itself.
    fn beside(&self, paths: &[PathBuf]) -> Vec<PathBuf> {
        let open = |path: &Path| self.open(path);
        let mut out = Vec::new();
        for path in paths {
            // Whatever is wrong with the model is said when it is added.
            for places in assets::side_files(path, &open).unwrap_or_default() {
                // The next place counts only when nothing is at the one before.
                let next = places.into_iter().find_map(|place| {
                    let closed = !self.may(&place);
                    (closed || self.open(&place).is_ok()).then_some((closed, place))
                });
                out.extend(next.and_then(|(closed, place)| closed.then_some(place)));
            }
        }
        out
    }

    /// Open exactly the file that was decided on.
    pub fn open(&self, path: &Path) -> Result<File> {
        let real = self.resolve(path)?;
        let shown = path.display();
        if !self.covers(&real) {
            match self.person {
                true => bail!(
                    "The person has not allowed Refdesk to read {shown}. Try again, so that they \
                     are asked."
                ),
                false => bail!(
                    "Refdesk may not read {shown}, as it is outside the board's folder: ask the \
                     person to add --allow FOLDER to the command that starts this server, or send \
                     the picture itself as data."
                ),
            }
        }
        platform::open_resolved(&real).with_context(|| format!("reading {shown}"))
    }
}

/// The board folder, or the folder a packed board is in.
fn own_folder(storage: &Storage) -> PathBuf {
    platform::resolve(match storage {
        Storage::Folder(dir, ..) => dir,
        Storage::Packed(_) => platform::parent(storage.path()),
    })
}

/// What the person is asked.
#[derive(Debug, PartialEq, Eq)]
pub struct Question {
    pub ticket: u64,
    /// What the window calls the AI.
    pub agent: String,
    pub folder: PathBuf,
    /// The files in it that the call wants, at least one.
    pub files: Vec<PathBuf>,
    /// The same as the AI wrote them, without where links lead.
    pub named: Vec<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Folder,
    Files,
    No,
}

enum Outcome {
    Yes,
    No,
    Leaving,
}

struct Waiting {
    question: Arc<Question>,
    agent: String,
    stop: Stop,
    /// When the call it is part of runs out.
    end: Instant,
    /// Since when it is the one the person sees.
    since: Option<Instant>,
    /// It ran out: no call waits for it, but the person can still answer.
    late: bool,
    outcome: Option<Outcome>,
}

/// The person allowed this after its AI had stopped waiting.
pub struct Late {
    /// The id of that AI.
    pub agent: String,
    pub question: Arc<Question>,
    /// They allowed all of the folder.
    pub folder: bool,
}

impl Waiting {
    /// Whether the same AI wants one of these files. Not by its name, which can be
    /// that of another once an app is closed.
    fn is_like(&self, agent: &str, files: &[PathBuf]) -> bool {
        self.agent == agent && self.question.files.iter().any(|f| files.contains(f))
    }

    /// When it goes away without an answer.
    fn until(&self, patience: Duration) -> Instant {
        // A client that hears that its call still runs does not give up on it.
        match self.since {
            Some(since) if !self.stop.is_told() => self.end.min(since + patience),
            _ => self.end,
        }
    }
}

struct State {
    /// The person wants to be asked about files outside the board's folder.
    asks: bool,
    folders: Vec<PathBuf>,
    files: Vec<PathBuf>,
    /// The latest no to each AI and folder.
    refused: Vec<(String, PathBuf, Instant)>,
    /// Oldest first; the person sees the first that is still open, and those that
    /// ran out only after all others.
    waiting: Vec<Waiting>,
    tickets: u64,
    /// Goes up each time the window leaves its board.
    round: u64,
    patience: Duration,
}

/// The window's gate: what the person allowed, and what they are being asked.
/// Lock the board first if both are needed.
pub struct Gate {
    state: Mutex<State>,
    wake: Arc<Wake>,
}

impl Gate {
    pub fn new(wake: Arc<Wake>) -> Self {
        Self {
            state: Mutex::new(State {
                asks: false,
                folders: Vec::new(),
                files: Vec::new(),
                refused: Vec::new(),
                waiting: Vec::new(),
                tickets: 0,
                round: 0,
                patience: PATIENCE,
            }),
            wake,
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What may be read now for the board in `storage`.
    pub fn allowed(&self, storage: &Storage) -> Allowed {
        let own = own_folder(storage);
        let state = self.state();
        let mut folders = state.folders.clone();
        folders.push(own);
        Allowed {
            folders,
            files: state.files.clone(),
            computer: !state.asks,
            person: true,
        }
    }

    pub fn asks(&self) -> bool {
        self.state().asks
    }

    /// Whether to ask about files outside the board's folder from now on.
    pub fn set_asks(&self, asks: bool) {
        self.state().asks = asks;
    }

    /// Read it with the board locked and give it to [`admit`](Self::admit), so
    /// that no question outlives the board it is about.
    pub fn round(&self) -> u64 {
        self.state().round
    }

    /// Ask the person about those of `paths` that may not be read yet, a folder
    /// at a time, and wait for the answers. Not for a thread that holds the
    /// board, nor for the window's.
    pub fn admit(
        &self,
        agent: &Agent,
        storage: &Storage,
        paths: &[PathBuf],
        round: u64,
        stop: &Stop,
    ) -> Result<()> {
        let end = Instant::now() + Duration::from_secs(LONGEST_ASK);
        loop {
            // Looked at again after each answer, as it can cover several.
            let allowed = self.allowed(storage);
            // In this order a folder comes before those in it.
            let mut wanted: BTreeMap<PathBuf, (Vec<PathBuf>, BTreeSet<PathBuf>)> = BTreeMap::new();
            let mut paths = paths.to_vec();
            // The files of a model come after the model itself.
            if paths.iter().all(|path| allowed.may(path)) {
                paths = allowed.beside(&paths);
            }
            for path in paths {
                let real = allowed.resolve(&path)?;
                if !allowed.covers(&real) {
                    let folder = real.parent().unwrap_or(&real).to_owned();
                    let (named, files) = wanted.entry(folder).or_default();
                    if files.insert(real) {
                        named.push(path);
                    }
                }
            }
            let Some((folder, (named, files))) = wanted.pop_first() else {
                return Ok(());
            };
            let path = named[0].clone();
            let shown = path.display();
            let question = Question {
                ticket: 0,
                agent: agent.name.clone(),
                folder,
                files: files.into_iter().collect(),
                named,
            };
            match self.ask(agent, question, round, end, stop) {
                Some(Outcome::Yes) => {}
                Some(Outcome::No) => bail!(
                    "The person did not allow Refdesk to read {shown}, so nothing was changed. \
                     Do not try it again unless they tell you to."
                ),
                Some(Outcome::Leaving) => bail!(LEAVING),
                None if stop.has_left() => bail!("Stopped"),
                None => bail!(
                    "The person has not answered whether Refdesk may read {shown}, so nothing was \
                     changed. Tell them that the Refdesk window asks for this, then try again."
                ),
            }
        }
    }

    /// Put up one question and wait. `None` when nobody answered.
    fn ask(
        &self,
        agent: &Agent,
        mut question: Question,
        round: u64,
        end: Instant,
        stop: &Stop,
    ) -> Option<Outcome> {
        let ticket = {
            let mut state = self.state();
            if state.round != round {
                return Some(Outcome::Leaving);
            }
            state.refused.retain(|r| r.2.elapsed() < SAME_NO);
            if state
                .refused
                .iter()
                .any(|r| r.0 == agent.id && r.1 == question.folder)
            {
                return Some(Outcome::No);
            }
            state.tickets += 1;
            question.ticket = state.tickets;
            // Asked again, so that is the one to answer.
            let same = |w: &Waiting| w.late && w.is_like(&agent.id, &question.files);
            state.waiting.retain(|w| !same(w));
            state.waiting.push(Waiting {
                question: Arc::new(question),
                agent: agent.id.clone(),
                stop: stop.clone(),
                end,
                since: None,
                late: false,
                outcome: None,
            });
            state.next();
            state.tickets
        };
        self.wake.now();
        let mut left = Duration::ZERO;
        let outcome = loop {
            stop.wait(left);
            let mut state = self.state();
            let of = |w: &Waiting| w.question.ticket == ticket;
            let at = state.waiting.iter().position(of)?;
            let patience = state.patience;
            let one = &mut state.waiting[at];
            let until = one.until(patience);
            left = until.saturating_duration_since(Instant::now());
            let outcome = one.outcome.take();
            if outcome.is_none() && !stop.has_left() && !left.is_zero() {
                continue;
            }
            let mut gone = state.waiting.remove(at);
            let mut open = state.waiting.iter().filter(|w| w.outcome.is_none());
            let again = open.any(|w| w.is_like(&gone.agent, &gone.question.files));
            if outcome.is_none() && !stop.has_left() && !again {
                gone.late = true;
                state.waiting.push(gone);
                let late = |w: &&Waiting| w.late;
                if state.waiting.iter().filter(late).count() > LATE
                    && let Some(oldest) = state.waiting.iter().position(|w| w.late)
                {
                    state.waiting.remove(oldest);
                }
            }
            state.next();
            break outcome;
        };
        self.wake.now();
        outcome
    }

    /// The question to show, and how many wait behind it.
    pub fn question(&self) -> Option<(Arc<Question>, usize)> {
        let state = self.state();
        let open = state.waiting.iter().filter(|w| w.outcome.is_none());
        let first = open.clone().find(|w| !w.late).or(open.clone().next())?;
        Some((first.question.clone(), open.count() - 1))
    }

    /// How long the question on screen still waits. `None` if it ran out.
    pub fn left(&self) -> Option<Duration> {
        let state = self.state();
        let mut open = state.waiting.iter().filter(|w| w.outcome.is_none());
        let until = open.find(|w| !w.late)?.until(state.patience);
        Some(until.saturating_duration_since(Instant::now()))
    }

    /// What the person allowed besides the board's own folder: folders with all
    /// that is in them, then single files.
    pub fn list(&self) -> (Vec<PathBuf>, Vec<PathBuf>) {
        let state = self.state();
        (state.folders.clone(), state.files.clone())
    }

    /// Take back what was allowed for this folder or file. What was read stays
    /// on the board.
    pub fn revoke(&self, path: &Path) {
        let mut state = self.state();
        state.folders.retain(|p| p != path);
        state.files.retain(|p| p != path);
    }

    /// The person's answer. It also settles what else waits for the same. Returns
    /// what it allowed that no call waits for, as somebody has to tell those AIs.
    pub fn answer(&self, ticket: u64, answer: Answer) -> Vec<Late> {
        let mut state = self.state();
        let State {
            folders,
            files,
            refused,
            waiting,
            ..
        } = &mut *state;
        let mut open = waiting.iter().filter(|w| w.outcome.is_none());
        let Some(asked) = open.find(|w| w.question.ticket == ticket) else {
            return Vec::new();
        };
        let (question, agent) = (asked.question.clone(), asked.agent.clone());
        match answer {
            Answer::Folder => {
                // It covers what was allowed inside it.
                folders.retain(|f| !f.starts_with(&question.folder));
                files.retain(|f| !f.starts_with(&question.folder));
                folders.push(question.folder.clone());
            }
            Answer::Files => files.extend(question.files.iter().cloned()),
            Answer::No => refused.push((agent.clone(), question.folder.clone(), Instant::now())),
        }
        let now = Allowed {
            folders: folders.clone(),
            files: files.clone(),
            computer: false,
            person: true,
        };
        for other in waiting.iter_mut().filter(|w| w.outcome.is_none()) {
            if other.question.files.iter().all(|f| now.covers(f)) {
                other.outcome = Some(Outcome::Yes);
            } else if answer == Answer::No
                && other.agent == agent
                && other.question.folder == question.folder
            {
                other.outcome = Some(Outcome::No);
            } else {
                continue;
            }
            other.stop.wake();
        }
        let settled = waiting.extract_if(.., |w| w.late && w.outcome.is_some());
        let allowed = settled.filter(|w| matches!(w.outcome, Some(Outcome::Yes)));
        let allowed = allowed.map(|w| Late {
            folder: answer == Answer::Folder && w.question.folder.starts_with(&question.folder),
            agent: w.agent,
            question: w.question,
        });
        let allowed = allowed.collect();
        state.next();
        allowed
    }

    /// The window is about to leave its board: nobody is asked any more. Call
    /// it with the board locked.
    pub fn end_questions(&self) {
        let mut state = self.state();
        state.round += 1;
        state.waiting.retain(|w| !w.late);
        for one in &mut state.waiting {
            one.outcome.get_or_insert(Outcome::Leaving);
            one.stop.wake();
        }
    }

    /// Another board is on screen: what was allowed was for the one before.
    /// Call it with the board locked.
    pub fn forget(&self) {
        self.end_questions();
        let mut state = self.state();
        state.folders.clear();
        state.files.clear();
        state.refused.clear();
    }

    #[cfg(test)]
    pub fn set_patience(&self, patience: Duration) {
        self.state().patience = patience;
    }
}

impl State {
    /// Start the clock of the question that is now the one to show.
    fn next(&mut self) {
        let mut open = self.waiting.iter_mut().filter(|w| w.outcome.is_none());
        let first = open.find(|w| !w.late);
        if let Some(first) = first
            && first.since.is_none()
        {
            first.since = Some(Instant::now());
            first.stop.wake();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refdesk_engine::{archive, board::Board};
    use std::{fs, thread};

    /// A folder board and pictures beside it, with nobody at the window yet.
    struct Desk {
        gate: Gate,
        storage: Storage,
        /// Resolved, and holds the folders `board` and `pics`.
        root: PathBuf,
        _dir: tempfile::TempDir,
    }

    fn ai(id: &str) -> Agent {
        Agent {
            id: id.into(),
            name: format!("AI {id}"),
            folder: None,
        }
    }

    impl Desk {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let root = fs::canonicalize(dir.path()).unwrap();
            for folder in ["board", "pics/sub", "pics2"] {
                fs::create_dir_all(root.join(folder)).unwrap();
            }
            for file in [
                "board/in.png",
                "pics/a.png",
                "pics/b.png",
                "pics/sub/c.png",
                "pics2/d.png",
            ] {
                fs::write(root.join(file), file).unwrap();
            }
            let board = Board::open(root.join("board")).unwrap();
            Self {
                gate: {
                    let gate = Gate::new(Wake::new(|| ()));
                    gate.set_asks(true);
                    gate
                },
                storage: board.storage.clone(),
                root,
                _dir: dir,
            }
        }
        fn admit(&self, agent: &str, paths: &[&str], stop: &Stop) -> Result<(), String> {
            let paths: Vec<PathBuf> = paths.iter().map(|p| self.root.join(p)).collect();
            let round = self.gate.round();
            let done = self
                .gate
                .admit(&ai(agent), &self.storage, &paths, round, stop);
            done.map_err(|e| format!("{e:#}"))
        }
        /// What needs no question.
        fn free(&self, paths: &[&str]) {
            // Would fail at once if anyone were asked.
            let gone = Stop::default();
            gone.set();
            assert_eq!(self.admit("free", paths, &gone), Ok(()), "{paths:?}");
        }
        /// The question on screen, once one other than `last` is.
        fn after(&self, last: u64) -> Arc<Question> {
            let limit = Instant::now() + Duration::from_secs(10);
            loop {
                if let Some((q, _)) = self.gate.question()
                    && q.ticket > last
                {
                    return q;
                }
                assert!(Instant::now() < limit, "nobody was asked");
                thread::sleep(Duration::from_millis(1));
            }
        }
        fn until_waiting(&self, count: usize) {
            let limit = Instant::now() + Duration::from_secs(10);
            while self.gate.state().waiting.len() != count {
                assert!(Instant::now() < limit, "not {count} waiting");
                thread::sleep(Duration::from_millis(1));
            }
        }
        /// Make a request and give these answers. Returns it and the questions.
        fn asked(
            &self,
            paths: &[&str],
            answers: &[Answer],
        ) -> (Result<(), String>, Vec<Arc<Question>>) {
            thread::scope(|scope| {
                let call = scope.spawn(|| self.admit("a", paths, &Stop::default()));
                let mut last = 0;
                let questions = answers.iter().map(|&answer| {
                    let question = self.after(last);
                    last = question.ticket;
                    self.gate.answer(last, answer);
                    question
                });
                let questions = questions.collect();
                (call.join().unwrap(), questions)
            })
        }
        fn read(&self, path: &str) -> Result<String, String> {
            let allowed = self.gate.allowed(&self.storage);
            let file = allowed.open(&self.root.join(path));
            let file = file.map_err(|e| format!("{e:#}"))?;
            Ok(std::io::read_to_string(file).unwrap())
        }
    }

    /// The AI apps have rules of their own for that.
    #[test]
    fn files_of_this_computer_are_free_unless_the_person_wants_to_be_asked() {
        let d = Desk::new();
        let path = d.root.join("pics/a.png");
        assert!(d.gate.allowed(&d.storage).open(&path).is_err());
        d.gate.set_asks(false);
        let admit = |paths: &[PathBuf]| {
            let round = d.gate.round();
            d.gate
                .admit(&ai("1"), &d.storage, paths, round, &Stop::default())
        };
        admit(std::slice::from_ref(&path)).unwrap();
        assert!(d.gate.question().is_none());
        d.gate.allowed(&d.storage).open(&path).unwrap();
        // What is not a path or not a file is still none.
        assert!(admit(&["a.png".into()]).is_err());
        let folder = d.gate.allowed(&d.storage).open(&d.root.join("pics"));
        assert!(folder.is_err());
        // To look at a share is to sign in to its server.
        #[cfg(windows)]
        assert!(
            !d.gate
                .allowed(&d.storage)
                .may(Path::new(r"\\server\share\a.png"))
        );
        d.gate.set_asks(true);
        assert!(d.gate.allowed(&d.storage).open(&path).is_err());
    }

    #[test]
    fn the_folder_of_the_board_is_free() {
        let d = Desk::new();
        fs::create_dir(d.root.join("board/more")).unwrap();
        d.free(&[
            "board/in.png",
            "board/more/none.png",
            "pics/../board/in.png",
        ]);
        assert_eq!(d.read("board/in.png").unwrap(), "board/in.png");

        // For a packed board it is the folder the file is in.
        let packed = d.root.join("pics/study.refdesk");
        let board = Board::open(d.root.join("board")).unwrap();
        archive::create(&packed, &board).unwrap();
        let board = Board::open(packed).unwrap();
        let allowed = Allowed::headless(&board.storage, &[]);
        assert!(allowed.open(&d.root.join("pics/a.png")).is_ok());
        assert!(allowed.open(&d.root.join("pics/sub/c.png")).is_ok());
        assert!(allowed.open(&d.root.join("board/in.png")).is_err());
    }

    #[test]
    fn many_files_of_a_folder_are_one_question_and_the_folder_covers_those_in_it() {
        let d = Desk::new();
        let paths = ["pics/a.png", "board/in.png", "pics/b.png", "pics/sub/c.png"];
        let (done, asked) = d.asked(&paths, &[Answer::Folder]);
        assert_eq!(done, Ok(()));
        assert_eq!(asked[0].agent, "AI a");
        assert_eq!(asked[0].folder, d.root.join("pics"));
        let files = [d.root.join("pics/a.png"), d.root.join("pics/b.png")];
        assert_eq!(asked[0].files, files);
        d.free(&["pics/other.png", "pics/sub/deeper/x.png"]);
        assert_eq!(d.read("pics/sub/c.png").unwrap(), "pics/sub/c.png");
        // Its name begins like that of the folder, but it is another.
        let (done, _) = d.asked(&["pics2/d.png"], &[Answer::No]);
        assert!(done.is_err());
        assert!(d.read("pics2/d.png").is_err());
    }

    #[test]
    fn only_these_files_leaves_the_rest_of_the_folder_closed() {
        let d = Desk::new();
        let paths = ["pics/a.png", "pics2/d.png"];
        let (done, asked) = d.asked(&paths, &[Answer::Files, Answer::Files]);
        assert_eq!(done, Ok(()));
        assert_eq!(asked[1].files, [d.root.join("pics2/d.png")]);
        d.free(&paths);
        let (done, asked) = d.asked(&["pics/a.png", "pics/b.png"], &[Answer::No]);
        assert_eq!(asked[0].files, [d.root.join("pics/b.png")]);
        let why = done.unwrap_err();
        assert!(
            why.contains("did not allow") && why.contains("b.png"),
            "{why}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn links_and_dots_are_resolved_before_deciding() {
        use std::os::unix::fs::symlink;
        let d = Desk::new();
        symlink(d.root.join("pics/a.png"), d.root.join("board/link.png")).unwrap();
        symlink(d.root.join("pics"), d.root.join("board/folder")).unwrap();
        symlink(d.root.join("pics/none.png"), d.root.join("board/dead.png")).unwrap();
        for (path, real) in [
            ("board/link.png", "pics/a.png"),
            ("board/folder/b.png", "pics/b.png"),
            ("board/../pics/a.png", "pics/a.png"),
            ("board/dead.png", "pics/none.png"),
        ] {
            let why = d.read(path).unwrap_err();
            assert!(!why.contains("pics/") || path.contains("pics/"), "{why}");
            let (done, asked) = d.asked(&[path], &[Answer::No]);
            assert!(done.is_err());
            assert_eq!(asked[0].files, [d.root.join(real)], "{path}");
            d.gate.forget();
        }
        // The other way in, a link into the board's folder is as free as that.
        symlink(d.root.join("board"), d.root.join("pics/board")).unwrap();
        d.free(&["pics/board/in.png"]);
        // What was allowed is the file, not the name.
        let (done, _) = d.asked(&["board/link.png"], &[Answer::Files]);
        assert_eq!(done, Ok(()));
        assert_eq!(d.read("board/link.png").unwrap(), "pics/a.png");
        fs::remove_file(d.root.join("board/link.png")).unwrap();
        symlink(d.root.join("pics2/d.png"), d.root.join("board/link.png")).unwrap();
        assert!(d.read("board/link.png").is_err());
    }

    #[test]
    fn a_model_asks_for_the_files_it_is_made_of_once_it_may_be_read() {
        let d = Desk::new();
        let model = r#"{"buffers": [{"uri": "sub/m%20.bin"}, {"uri": "data:,x"}],
            "images": [{"uri": "a.png"}, {"uri": "gone/b.png"}, {"uri": "../../etc/c.png"}]}"#;
        fs::write(d.root.join("pics/m.gltf"), model).unwrap();
        fs::write(d.root.join("pics/sub/m .bin"), "").unwrap();
        let answers = [Answer::Files; 5];
        let (done, asked) = d.asked(&["pics/m.gltf"], &answers);
        assert_eq!(done, Ok(()));
        let files: Vec<_> = asked.iter().map(|q| q.files.clone()).collect();
        let at = |names: &[&str]| -> Vec<PathBuf> {
            names.iter().map(|n| d.root.join("pics").join(n)).collect()
        };
        // An address outside is looked for beside the model, as when it is
        // added, and so is one that is not where the model says.
        assert_eq!(files[0], at(&["m.gltf"]));
        assert_eq!(files[1], at(&["a.png", "c.png"]));
        assert_eq!(files[2], at(&["gone/b.png"]));
        assert_eq!(files[3], at(&["b.png"]));
        assert_eq!(files[4], at(&["sub/m .bin"]));
    }

    #[test]
    fn a_missing_file_is_asked_for_and_refused_like_any_other() {
        let d = Desk::new();
        let said = |path: &str| {
            let (done, asked) = d.asked(&[path], &[Answer::No]);
            d.gate.forget();
            assert_eq!(asked[0].folder, d.root.join("pics"));
            let name = d.root.join(path).display().to_string();
            [done.unwrap_err(), d.read(path).unwrap_err()].map(|e| e.replace(&name, "FILE"))
        };
        assert_eq!(said("pics/a.png"), said("pics/none.png"));
        // Nor does a folder of the way say so.
        assert_eq!(said("pics/a.png"), said("pics/sub/../a.png"));
        // Where the AI may read it is told what is wrong.
        assert!(
            d.read("board/none.png")
                .unwrap_err()
                .starts_with("reading ")
        );
        for bad in [Path::new("pics/a.png"), Path::new("")] {
            let done = d.gate.allowed(&d.storage).open(bad).unwrap_err();
            assert!(done.to_string().contains("absolute"), "{done}");
        }
    }

    #[test]
    fn a_question_nobody_answers_ends_and_the_next_has_its_own_time() {
        let d = Desk::new();
        let patience = Duration::from_millis(400);
        d.gate.set_patience(patience);
        let timed = |agent, path| {
            let done = d.admit(agent, &[path], &Stop::default());
            (done, Instant::now())
        };
        thread::scope(|scope| {
            let first = scope.spawn(|| timed("a", "pics/a.png"));
            d.until_waiting(1);
            let second = scope.spawn(|| timed("b", "pics2/d.png"));
            d.until_waiting(2);
            let (_, behind) = d.gate.question().unwrap();
            assert_eq!(behind, 1);
            let ((first, at), (second, later)) = (first.join().unwrap(), second.join().unwrap());
            for why in [first.unwrap_err(), second.unwrap_err()] {
                assert!(why.contains("has not answered"), "{why}");
                assert!(
                    why.contains("Tell them") && why.contains("try again"),
                    "{why}"
                );
            }
            assert!(later - at >= patience / 2, "{:?}", later - at);
        });
        // Both can still be answered, and nobody counts the time.
        assert_eq!(d.gate.question().unwrap().1, 1);
        assert_eq!(d.gate.left(), None);
        // It was no answer: the next try asks again, instead of the old question.
        d.gate.set_patience(PATIENCE);
        thread::scope(|scope| {
            let call = scope.spawn(|| d.admit("a", &["pics/a.png"], &Stop::default()));
            let again = d.after(2);
            assert_eq!(d.gate.question().unwrap().1, 1);
            d.gate.answer(again.ticket, Answer::Files);
            assert_eq!(call.join().unwrap(), Ok(()));
        });
        let (left, more) = d.gate.question().unwrap();
        assert_eq!((left.agent.as_str(), more), ("AI b", 0));
    }

    /// Have a question run out, with `named` as its files.
    fn miss(d: &Desk, agent: &str, named: &[&str]) {
        d.gate.set_patience(Duration::from_millis(20));
        let done = d.admit(agent, named, &Stop::default());
        assert!(done.unwrap_err().contains("has not answered"));
        d.gate.set_patience(PATIENCE);
    }

    #[test]
    fn a_question_that_ran_out_can_be_allowed_or_not() {
        let d = Desk::new();
        miss(&d, "a", &["pics/../pics/a.png"]);
        let late = |answer| {
            let allowed = d.gate.answer(d.gate.question().unwrap().0.ticket, answer);
            let told = allowed.into_iter().map(|l| (l.agent, l.folder));
            (told.collect::<Vec<_>>(), d.gate.question().is_none())
        };
        // What it is told of is what it asked for, not where that leads.
        let named = d.gate.question().unwrap().0.named.clone();
        assert_eq!(named, [d.root.join("pics/../pics/a.png")]);
        assert_eq!(late(Answer::Files), (vec![("a".into(), false)], true));
        d.free(&["pics/a.png"]);
        assert!(d.read("pics/b.png").is_err());

        miss(&d, "a", &["pics/b.png"]);
        assert_eq!(late(Answer::No), (Vec::new(), true));
        assert!(d.read("pics/b.png").is_err());

        // The answer to one settles the other, and each AI is told.
        miss(&d, "b", &["pics/b.png"]);
        miss(&d, "c", &["pics/sub/c.png"]);
        let both = vec![("b".into(), true), ("c".into(), true)];
        assert_eq!(late(Answer::Folder), (both, true));

        // It ends with the board.
        miss(&d, "a", &["pics2/d.png"]);
        let ticket = d.gate.question().unwrap().0.ticket;
        d.gate.end_questions();
        assert!(d.gate.question().is_none());
        assert!(d.gate.answer(ticket, Answer::Folder).is_empty());
        assert!(d.read("pics2/d.png").is_err());
    }

    /// Once an AI is closed, another can have its name.
    #[test]
    fn a_question_is_replaced_by_the_ai_that_asked_it_and_not_by_its_name() {
        let d = Desk::new();
        miss(&d, "a", &["pics/a.png"]);
        let late = d.gate.question().unwrap().0.ticket;
        let other = Agent {
            id: "b".into(),
            ..ai("a")
        };
        let paths = [d.root.join("pics/a.png")];
        thread::scope(|scope| {
            let ask = || {
                let round = d.gate.round();
                d.gate
                    .admit(&other, &d.storage, &paths, round, &Stop::default())
            };
            let call = scope.spawn(ask);
            let new = d.after(late);
            assert_eq!(d.gate.question().unwrap().1, 1, "both are asked");
            d.gate.answer(new.ticket, Answer::No);
            assert!(call.join().unwrap().is_err());
        });
        assert_eq!(d.gate.question().unwrap().0.ticket, late);
    }

    #[test]
    fn a_question_somebody_waits_for_comes_before_one_that_ran_out() {
        let d = Desk::new();
        miss(&d, "a", &["pics/a.png"]);
        let late = d.gate.question().unwrap().0.ticket;
        thread::scope(|scope| {
            let call = scope.spawn(|| d.admit("b", &["pics2/d.png"], &Stop::default()));
            let new = d.after(late);
            assert_eq!(new.agent, "AI b");
            assert_eq!(d.gate.question().unwrap().1, 1);
            assert!(d.gate.left().is_some());
            assert!(d.gate.answer(new.ticket, Answer::Files).is_empty());
            assert_eq!(call.join().unwrap(), Ok(()));
        });
        assert_eq!(d.gate.question().unwrap().0.ticket, late);
        // They do not pile up.
        for n in 0..LATE + 5 {
            miss(&d, "a", &[&format!("pics/new{n}.png")]);
        }
        assert_eq!(d.gate.question().unwrap().1, LATE - 1);
        assert_ne!(d.gate.question().unwrap().0.ticket, late);
    }

    /// A call has one end for all its questions, and the window counts down to it.
    #[test]
    fn the_time_left_is_that_of_the_whole_call() {
        let now = Instant::now();
        let waiting = |since: u64, end: u64| Waiting {
            question: Arc::new(Question {
                ticket: 1,
                agent: String::new(),
                folder: PathBuf::new(),
                files: Vec::new(),
                named: Vec::new(),
            }),
            agent: String::new(),
            stop: Stop::default(),
            end: now + Duration::from_secs(end),
            since: Some(now + Duration::from_secs(since)),
            late: false,
            outcome: None,
        };
        let left = |w: Waiting| (w.until(Duration::from_secs(50)) - now).as_secs();
        assert_eq!(left(waiting(0, 300)), 50);
        assert_eq!(left(waiting(280, 300)), 300);
    }

    #[test]
    fn cancelling_takes_the_question_away_and_shows_the_next() {
        let d = Desk::new();
        let stop = Stop::default();
        thread::scope(|scope| {
            let first = scope.spawn(|| d.admit("a", &["pics/a.png"], &stop));
            let shown = d.after(0);
            let second = scope.spawn(|| d.admit("b", &["pics2/d.png"], &Stop::default()));
            d.until_waiting(2);
            stop.set();
            assert!(first.join().unwrap().is_err());
            // Too late for the one that is gone, and nothing to the next.
            d.gate.answer(shown.ticket, Answer::Folder);
            assert_eq!(d.after(shown.ticket).agent, "AI b");
            assert!(d.read("pics/a.png").is_err());
            d.gate.answer(shown.ticket + 1, Answer::Folder);
            assert_eq!(second.join().unwrap(), Ok(()));
        });
    }

    #[test]
    fn an_answer_settles_everything_that_waits_for_the_same() {
        let d = Desk::new();
        for (answer, others) in [(Answer::No, false), (Answer::Folder, true)] {
            thread::scope(|scope| {
                let ask = |agent, path| {
                    let d = &d;
                    scope.spawn(move || d.admit(agent, &[path], &Stop::default()))
                };
                let same = [ask("a", "pics/a.png"), ask("a", "pics/b.png")];
                d.until_waiting(2);
                let other = ask("b", "pics/b.png");
                d.until_waiting(3);
                let first = d.after(0);
                d.gate.answer(first.ticket, answer);
                for call in same {
                    assert_eq!(call.join().unwrap().is_ok(), answer == Answer::Folder);
                }
                if !others {
                    // A no was said to one AI.
                    let question = d.after(first.ticket);
                    assert_eq!(question.agent, "AI b");
                    d.gate.answer(question.ticket, Answer::No);
                }
                assert_eq!(other.join().unwrap().is_ok(), others);
            });
            // Also the one that comes right behind.
            let gone = Stop::default();
            gone.set();
            let done = d.admit("a", &["pics/sub/../new.png"], &gone);
            assert_eq!(done.is_ok(), others);
            if !others {
                assert!(done.unwrap_err().contains("did not allow"));
                d.gate.forget();
            }
        }
    }

    #[test]
    fn leaving_the_board_ends_the_questions_and_another_board_the_leave() {
        let d = Desk::new();
        let (done, _) = d.asked(&["pics/a.png"], &[Answer::Folder]);
        assert_eq!(done, Ok(()));
        let round = d.gate.round();
        let paths = [d.root.join("pics2/d.png")];
        thread::scope(|scope| {
            let call = scope.spawn(|| d.admit("a", &["pics2/d.png"], &Stop::default()));
            d.after(0);
            d.gate.end_questions();
            assert!(d.gate.question().is_none());
            assert_eq!(call.join().unwrap().unwrap_err(), LEAVING);
        });
        // One that had looked at the board before that comes too late.
        let stop = Stop::default();
        let late = d.gate.admit(&ai("a"), &d.storage, &paths, round, &stop);
        assert_eq!(late.unwrap_err().to_string(), LEAVING);
        // The person stayed after all: what they allowed holds.
        d.free(&["pics/a.png"]);
        d.gate.forget();
        assert!(d.read("pics/a.png").is_err());
    }
}
