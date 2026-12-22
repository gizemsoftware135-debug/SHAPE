use std::collections::VecDeque;

use crate::model::document::FormDocument;

/// Snapshot-based Undo/Redo stack for `FormDocument`.
/// Captures lightweight clones of `(header, elements)` with a configurable depth limit.
#[derive(Debug, Clone)]
pub struct UndoStack {
    undo: VecDeque<(String, FormDocument)>,
    redo: Vec<(String, FormDocument)>,
    max_depth: usize,
    saved_at_undo_len: Option<usize>,
}

impl Default for UndoStack {
    fn default() -> Self {
        Self::new(100)
    }
}

impl UndoStack {
    pub fn new(max_depth: usize) -> Self {
        Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            max_depth: max_depth.max(1),
            saved_at_undo_len: Some(0),
        }
    }

    /// Record that the current document state matches the file on disk.
    pub fn mark_saved(&mut self) {
        self.saved_at_undo_len = Some(self.undo.len());
    }

    /// Push a pre-edit snapshot onto the undo stack and clear redo history.
    pub fn push(&mut self, label: impl Into<String>, snapshot: &FormDocument) {
        if self.undo.len() >= self.max_depth {
            self.undo.pop_front();
            if let Some(d) = self.saved_at_undo_len {
                self.saved_at_undo_len = d.checked_sub(1);
            }
        }
        if let Some(d) = self.saved_at_undo_len {
            if self.undo.len() < d {
                self.saved_at_undo_len = None;
            }
        }
        self.undo.push_back((label.into(), snapshot.clone()));
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo_label(&self) -> Option<&str> {
        self.undo.back().map(|(l, _)| l.as_str())
    }

    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|(l, _)| l.as_str())
    }

    /// Undo the last change, restoring `current` and updating `dirty` relative to the last saved state.
    /// `file_path` is preserved across undo/redo so `Save As -> Undo -> Save` never overwrites the previous file.
    pub fn undo(&mut self, current: &mut FormDocument) -> bool {
        if let Some((label, mut prev)) = self.undo.pop_back() {
            let active_path = current.file_path.clone();
            let cur_clone = current.clone();
            self.redo.push((label, cur_clone));
            prev.file_path = active_path;
            prev.dirty = self.saved_at_undo_len != Some(self.undo.len());
            *current = prev;
            true
        } else {
            false
        }
    }

    /// Redo the last undone change, updating `dirty` relative to the last saved state and preserving `file_path`.
    pub fn redo(&mut self, current: &mut FormDocument) -> bool {
        if let Some((label, mut next)) = self.redo.pop() {
            let active_path = current.file_path.clone();
            let cur_clone = current.clone();
            self.undo.push_back((label, cur_clone));
            next.file_path = active_path;
            next.dirty = self.saved_at_undo_len != Some(self.undo.len());
            *current = next;
            true
        } else {
            false
        }
    }

    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.saved_at_undo_len = Some(0);
    }
}
