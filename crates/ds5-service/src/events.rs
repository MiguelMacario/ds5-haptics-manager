//! The event log the UI shows: the last 500 lines, `[HH:MM:SS] message`.
//! Each line gets a sequence number so the UI can fetch only what is new.

use std::collections::VecDeque;

pub const CAPACITY: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    pub seq: u64,
    pub line: String,
}

#[derive(Default)]
pub struct EventLog {
    lines: VecDeque<Event>,
    next: u64,
}

impl EventLog {
    pub fn push(&mut self, message: impl AsRef<str>) {
        self.push_line(format!("[{}] {}", crate::paths::clock(), message.as_ref()));
    }

    fn push_line(&mut self, line: String) {
        if self.lines.len() == CAPACITY {
            self.lines.pop_front();
        }
        self.next += 1;
        self.lines.push_back(Event { seq: self.next, line });
    }

    /// Events after `seq` (0 = everything still kept).
    pub fn since(&self, seq: u64) -> Vec<Event> {
        self.lines.iter().filter(|e| e.seq > seq).cloned().collect()
    }

    pub fn last_seq(&self) -> u64 {
        self.next
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_the_last_500() {
        let mut log = EventLog::default();
        for i in 0..600 {
            log.push_line(format!("{i}"));
        }
        assert_eq!(log.len(), CAPACITY);
        assert_eq!(log.since(0)[0].line, "100");
    }

    #[test]
    fn since_returns_only_new_lines() {
        let mut log = EventLog::default();
        log.push("a");
        let seen = log.last_seq();
        log.push("b");
        let new = log.since(seen);
        assert_eq!(new.len(), 1);
        assert!(new[0].line.ends_with("] b"));
        assert!(new[0].line.starts_with('['));
    }

    #[test]
    fn clear_keeps_the_sequence_going() {
        let mut log = EventLog::default();
        log.push("a");
        log.clear();
        log.push("b");
        assert_eq!(log.since(0).len(), 1);
        assert_eq!(log.last_seq(), 2);
    }
}
