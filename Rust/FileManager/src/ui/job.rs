// ui/job.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Runs one operation in a thread, so that the window stays responsive.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::thread::JoinHandle;
use std::time::Instant;

use eframe::egui;

use crate::engine::{
    Archive, CancelToken, ConflictPolicy, Decisions, Engine, ExtractSummary, Progress, Result, Tree,
};

/// The result of a finished operation.
pub enum Outcome {
    Program(Option<Result<(Engine, String)>>),
    Opened(Result<(Archive, Tree)>),
    Extracted(Result<ExtractSummary>),
    /// The new archive and the warnings.
    Created(Result<(PathBuf, String)>),
    Tested(Result<String>),
}

pub enum Question {
    Conflicts(Vec<PathBuf>),
    KeepDamaged { detail: String, password_in_doubt: bool },
}

pub enum Answer {
    Conflicts(Option<ConflictPolicy>),
    KeepDamaged(bool),
}

enum Message {
    Progress(Progress),
    Question(Question),
    Finished(Outcome),
}

/// What an operation uses to talk to the window.
pub struct Reporter {
    messages: Sender<Message>,
    answers: Receiver<Answer>,
    ctx: egui::Context,
    pub cancel: CancelToken,
}

impl Reporter {
    /// Returns a function that shows the progress.
    pub fn progress(&self) -> impl FnMut(Progress) + use<> {
        let (messages, ctx) = (self.messages.clone(), self.ctx.clone());
        move |progress| {
            let _ = messages.send(Message::Progress(progress));
            ctx.request_repaint();
        }
    }

    /// Waits for the user. Returns `None` if the window is gone.
    fn ask(&self, question: Question) -> Option<Answer> {
        let _ = self.messages.send(Message::Question(question));
        self.ctx.request_repaint();
        self.answers.recv().ok()
    }
}

impl Decisions for &Reporter {
    fn conflicts(&mut self, paths: &[PathBuf]) -> Option<ConflictPolicy> {
        match self.ask(Question::Conflicts(paths.to_vec())) {
            Some(Answer::Conflicts(policy)) => policy,
            _ => None,
        }
    }

    fn keep_damaged(&mut self, detail: &str, password_in_doubt: bool) -> bool {
        let question = Question::KeepDamaged { detail: detail.to_owned(), password_in_doubt };
        matches!(self.ask(question), Some(Answer::KeepDamaged(true)))
    }
}

/// An operation in progress, as the window sees it.
pub struct Job {
    pub title: String,
    pub started: Instant,
    pub progress: Progress,
    pub question: Option<Question>,
    pub cancel: CancelToken,
    messages: Receiver<Message>,
    answers: Option<Sender<Answer>>,
    thread: Option<JoinHandle<()>>,
}

impl Job {
    pub fn start(
        ctx: &egui::Context,
        title: String,
        work: impl FnOnce(&Reporter) -> Outcome + Send + 'static,
    ) -> Self {
        let (message_sender, messages) = channel();
        let (answers, answer_receiver) = channel();
        let cancel = CancelToken::default();
        let reporter = Reporter {
            messages: message_sender,
            answers: answer_receiver,
            ctx: ctx.clone(),
            cancel: cancel.clone(),
        };
        let thread = std::thread::spawn(move || {
            let outcome = work(&reporter);
            let _ = reporter.messages.send(Message::Finished(outcome));
            reporter.ctx.request_repaint();
        });
        Self {
            title,
            started: Instant::now(),
            progress: Progress::default(),
            question: None,
            cancel,
            messages,
            answers: Some(answers),
            thread: Some(thread),
        }
    }

    /// Takes the news from the thread and returns the outcome when it has finished.
    pub fn poll(&mut self) -> Option<Outcome> {
        loop {
            match self.messages.try_recv() {
                Ok(Message::Progress(progress)) => self.progress = progress,
                Ok(Message::Question(question)) => self.question = Some(question),
                Ok(Message::Finished(outcome)) => return Some(outcome),
                Err(TryRecvError::Empty | TryRecvError::Disconnected) => return None,
            }
        }
    }

    /// Whether the open question says that the password can be wrong.
    pub fn doubts_password(&self) -> bool {
        matches!(self.question, Some(Question::KeepDamaged { password_in_doubt: true, .. }))
    }

    pub fn answer(&mut self, answer: Answer) {
        self.question = None;
        if let Some(answers) = &self.answers {
            let _ = answers.send(answer);
        }
    }
}

impl Drop for Job {
    /// Stops the operation and waits for it, so that `7zz` and temporary files are gone when
    /// the program ends.
    fn drop(&mut self) {
        self.cancel.cancel();
        self.answers = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
