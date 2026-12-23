//! Pinned conversations. They are saved with the board but, like messages, are
//! not part of undo.
use super::{Board, By};
use anyhow::{Context, Result, ensure};
use refdesk_core::{
    Extra, Pt,
    document::{Comment, Message},
};
use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

const THREADS: usize = 2000;
const MESSAGES: usize = 500;

fn say(by: By, text: &str) -> Result<Message> {
    let text = text.trim();
    ensure!(
        !text.is_empty() && text.chars().count() <= 4000 && !text.contains('\0'),
        "a comment needs 1 to 4,000 characters"
    );
    Ok(Message {
        by: by.name.chars().take(60).collect(),
        text: text.into(),
        time: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0., |d| d.as_millis() as f64),
        extra: Extra::default(),
    })
}

impl Board {
    /// Save a change to the comments alone, or go back to `previous`.
    pub(super) fn save_talk(&mut self, previous: Arc<Vec<Comment>>) -> Result<()> {
        let format = self.advance();
        if let Err(e) = self.save() {
            self.doc.revision -= 1;
            self.doc.format = format;
            self.doc.comments = previous;
            return Err(e);
        }
        Ok(())
    }

    fn talk<T>(&mut self, change: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let previous = self.doc.comments.clone();
        let value = change(self)?;
        self.save_talk(previous)?;
        Ok(value)
    }

    fn thread(&mut self, id: u64, change: impl FnOnce(&mut Comment)) -> Result<u64> {
        let n = self
            .doc
            .comments
            .iter()
            .position(|c| c.id == id)
            .with_context(|| format!("unknown comment id {id}"))?;
        change(&mut Arc::make_mut(&mut self.doc.comments)[n]);
        Ok(id)
    }

    /// A new comment without saving it.
    pub(super) fn pin(
        &mut self,
        on: Option<u64>,
        x: Option<f64>,
        y: Option<f64>,
        text: &str,
        by: By,
    ) -> Result<u64> {
        let message = say(by, text)?;
        ensure!(
            self.doc.comments.len() < THREADS,
            "this board has too many comments"
        );
        ensure!(
            [x, y].into_iter().flatten().all(|v| v.abs() <= 2e7),
            "invalid comment position"
        );
        let (at, uv) = match on {
            Some(id) => {
                let [l, t, w, h] = self.doc.items[self.index(id)?].outline();
                let part = |v: Option<f64>, start: f64, length: f64| match v {
                    Some(v) if length > 0. => ((v - start) / length).clamp(0., 1.),
                    _ => 0.5,
                };
                let uv: Pt = [part(x, l, w), part(y, t, h)];
                ([l + w * uv[0], t + h * uv[1]], Some(uv))
            }
            None => {
                let (Some(x), Some(y)) = (x, y) else {
                    anyhow::bail!("a comment needs x and y, or the id of an item")
                };
                ([x, y], None)
            }
        };
        let id = self.alloc();
        Arc::make_mut(&mut self.doc.comments).push(Comment {
            id,
            at,
            on,
            uv,
            done: false,
            thread: vec![message],
            extra: Extra::default(),
        });
        Ok(id)
    }

    /// A reply without saving it. It opens a finished comment again.
    pub(super) fn answer(&mut self, id: u64, text: &str, by: By) -> Result<u64> {
        let message = say(by, text)?;
        let full = self
            .doc
            .comments
            .iter()
            .any(|c| c.id == id && c.thread.len() >= MESSAGES);
        ensure!(!full, "this comment has too many replies");
        self.thread(id, |c| {
            c.done = false;
            c.thread.push(message);
        })
    }

    pub(super) fn finish_comment(&mut self, id: u64, done: bool) -> Result<u64> {
        self.thread(id, |c| c.done = done)
    }

    /// Pin a comment to item `on` at `at`, or to the board there.
    pub fn add_comment(&mut self, on: Option<u64>, at: Pt, text: &str, by: By) -> Result<u64> {
        self.talk(|b| b.pin(on, Some(at[0]), Some(at[1]), text, by))
    }
    pub fn reply(&mut self, comment: u64, text: &str, by: By) -> Result<()> {
        self.talk(|b| b.answer(comment, text, by)).map(drop)
    }
    /// Mark a comment as dealt with, or open it again.
    pub fn set_done(&mut self, comment: u64, done: bool) -> Result<()> {
        self.talk(|b| b.finish_comment(comment, done)).map(drop)
    }
    /// Returns the comment, so that the window can offer to bring it back.
    pub fn delete_comment(&mut self, id: u64) -> Result<Comment> {
        self.talk(|b| {
            let n = b
                .doc
                .comments
                .iter()
                .position(|c| c.id == id)
                .with_context(|| format!("unknown comment id {id}"))?;
            Ok(Arc::make_mut(&mut b.doc.comments).remove(n))
        })
    }
    pub fn restore_comment(&mut self, comment: Comment) -> Result<()> {
        ensure!(
            self.doc.comments.iter().all(|c| c.id != comment.id),
            "that comment is still there"
        );
        self.talk(|b| {
            Arc::make_mut(&mut b.doc.comments).push(comment);
            Ok(())
        })
    }
}
