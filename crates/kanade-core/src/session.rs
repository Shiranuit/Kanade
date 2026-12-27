//! The open song with its history. The window and the MCP server both change it through here.

use std::path::PathBuf;
use std::sync::Arc;

use crate::{Project, Result};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Author {
    User,
    /// An agent, by the name it gave when it connected.
    Agent(Arc<str>),
}

impl std::fmt::Display for Author {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self { Self::User => write!(f, "the user"), Self::Agent(a) => write!(f, "{a}") }
    }
}

#[derive(Debug, Clone)]
pub struct Step {
    pub label: String,
    pub author: Author,
    /// The song after this step. Unchanged parts are shared, so this is cheap.
    pub project: Arc<Project>,
}

pub struct Session {
    steps: Vec<Step>,
    at: usize,
    saved: Arc<Project>,
    pub path: Option<PathBuf>,
    revision: u64,
    /// While set, further edits with the same name join the last step (dragging a knob).
    joining: Option<String>,
}

const LIMIT: usize = 500;

impl Default for Session {
    fn default() -> Self {
        Self::new(Project::default(), None)
    }
}

impl Session {
    pub fn new(project: Project, path: Option<PathBuf>) -> Self {
        let project = Arc::new(project);
        Self { steps: vec![Step { label: "Open".into(), author: Author::User, project: project.clone() }], at: 0, saved: project, path, revision: 1, joining: None }
    }

    /// Replaces the whole song and forgets the history. The revision keeps rising so listeners notice.
    pub fn replace(&mut self, project: Project, path: Option<PathBuf>) {
        let revision = self.revision + 1;
        *self = Self::new(project, path);
        self.revision = revision;
    }

    pub fn project(&self) -> &Arc<Project> {
        &self.steps[self.at].project
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn is_dirty(&self) -> bool {
        !Arc::ptr_eq(self.project(), &self.saved)
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.project().clone();
    }

    /// Changes the song as one undoable step. If `change` fails, nothing happens.
    pub fn edit<T>(&mut self, author: Author, label: &str, change: impl FnOnce(&mut Project) -> Result<T>) -> Result<T> {
        self.joining = None;
        self.apply(author, label, change)
    }

    /// Like [`edit`](Self::edit), but a run of these with the same `gesture` is a single step.
    pub fn drag<T>(&mut self, author: Author, gesture: &str, label: &str, change: impl FnOnce(&mut Project) -> Result<T>) -> Result<T> {
        let same = self.joining.as_deref() == Some(gesture) && self.at > 0 && self.at + 1 == self.steps.len();
        if same {
            let mut project = (**self.project()).clone();
            let out = change(&mut project)?;
            self.steps[self.at].project = Arc::new(project);
            self.revision += 1;
            return Ok(out);
        }
        let out = self.apply(author, label, change)?;
        self.joining = Some(gesture.into());
        Ok(out)
    }

    pub fn end_drag(&mut self) {
        self.joining = None;
    }

    fn apply<T>(&mut self, author: Author, label: &str, change: impl FnOnce(&mut Project) -> Result<T>) -> Result<T> {
        let mut project = (**self.project()).clone();
        let out = change(&mut project)?;
        if project == **self.project() {
            return Ok(out);
        }
        self.steps.truncate(self.at + 1);
        self.steps.push(Step { label: label.into(), author, project: Arc::new(project) });
        if self.steps.len() > LIMIT {
            self.steps.remove(0);
        }
        self.at = self.steps.len() - 1;
        self.revision += 1;
        Ok(out)
    }

    pub fn undo(&mut self) -> Option<String> {
        let label = (self.at > 0).then(|| self.steps[self.at].label.clone())?;
        self.go_to(self.at - 1);
        Some(label)
    }

    pub fn redo(&mut self) -> Option<String> {
        (self.at + 1 < self.steps.len()).then(|| {
            self.go_to(self.at + 1);
            self.steps[self.at].label.clone()
        })
    }

    pub fn go_to(&mut self, step: usize) {
        self.at = step.min(self.steps.len() - 1);
        self.joining = None;
        self.revision += 1;
    }

    /// All steps, and which one is current.
    pub fn history(&self) -> (&[Step], usize) {
        (&self.steps, self.at)
    }
}
