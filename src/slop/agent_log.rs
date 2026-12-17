use std::collections::VecDeque;

use crate::agent::{Event, State};

pub const KEEP_EVENTS: usize = 400;
pub const SESSIONS_KEEP: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Waiting,
    Error,
    Done,
    Working,
    Idle,
    Exited,
}

impl Kind {
    pub fn of(state: State) -> Kind {
        match state {
            State::Working => Kind::Working,
            State::Waiting => Kind::Waiting,
            State::Done => Kind::Done,
            State::Error => Kind::Error,
            State::Exited => Kind::Exited,
        }
    }

    pub fn needs_you(self) -> bool {
        matches!(self, Kind::Waiting | Kind::Error | Kind::Done)
    }

    pub fn busy(self) -> bool {
        matches!(self, Kind::Waiting | Kind::Working)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub id: String,
    pub named: bool,
    pub agent: String,
    pub state: Option<State>,
    pub msg: Option<String>,
    pub start: u64,
    pub last: u64,
    pub tools: u32,
    pub subs: u32,
}

#[derive(Clone, Debug, Default)]
pub struct StateLine {
    pub state: Option<State>,
    pub t: u64,
    pub msg: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct AgentLog {
    pub offset: u64,
    pub loaded: bool,
    pub inflight: bool,
    pub again: bool,
    pub events: VecDeque<Event>,
    pub sessions: Vec<Session>,
    pub last: StateLine,
    pub agent: Option<String>,
    pub by: Option<String>,
    pub pane: Option<String>,
    pub last_t: u64,
}

impl AgentLog {
    pub fn apply(&mut self, events: Vec<Event>) {
        for ev in events {
            self.note(&ev);
            self.events.push_back(ev);
            if self.events.len() > KEEP_EVENTS {
                self.events.pop_front();
            }
        }
    }

    fn note(&mut self, ev: &Event) {
        self.agent = Some(ev.agent.clone());
        self.by = Some(ev.by.clone());
        self.last_t = self.last_t.max(ev.t);
        if ev.pane.is_some() {
            self.pane = ev.pane.clone();
        }
        if ev.state.is_some() {
            self.last = StateLine { state: ev.state, t: ev.t, msg: ev.msg.clone() };
        }
        self.note_session(ev);
    }

    fn note_session(&mut self, ev: &Event) {
        let named = ev.session.is_some();
        let id = ev.session.clone().unwrap_or_else(|| ev.agent.clone());
        let at = self.sessions.iter().position(|s| s.id == id).unwrap_or_else(|| {
            let fresh = Session {
                id,
                named,
                agent: ev.agent.clone(),
                state: None,
                msg: None,
                start: ev.t,
                last: ev.t,
                tools: 0,
                subs: 0,
            };
            self.sessions.push(fresh);
            self.trim_sessions();
            self.sessions.len() - 1
        });
        let s = &mut self.sessions[at];
        s.last = s.last.max(ev.t);
        s.tools += u32::from(ev.tool.is_some());
        s.subs += u32::from(ev.sub);
        if ev.state.is_some() {
            s.state = ev.state;
        }
        if ev.msg.is_some() && !ev.sub {
            s.msg = ev.msg.clone();
        }
    }

    fn trim_sessions(&mut self) {
        while self.sessions.len() > SESSIONS_KEEP {
            let oldest = (0..self.sessions.len() - 1).min_by_key(|i| self.sessions[*i].last);
            self.sessions.remove(oldest.unwrap_or(0));
        }
    }

    pub fn state(&self) -> Option<State> {
        self.last.state
    }
}

pub fn glyph_of(ev: &Event) -> char {
    match ev.state {
        Some(State::Waiting) => '●',
        Some(State::Done) => '✓',
        Some(State::Error | State::Exited) => '✕',
        Some(State::Working) if ev.tool.is_some() => '✎',
        Some(State::Working) => '»',
        None if ev.sub => '◐',
        None if ev.tool.is_some() => '✎',
        None => '·',
    }
}

pub fn text_of(ev: &Event) -> String {
    let msg = ev.msg.as_deref().unwrap_or("");
    match (&ev.tool, msg.is_empty()) {
        (Some(tool), true) => tool.clone(),
        (Some(tool), false) if msg.starts_with(tool.as_str()) => msg.to_string(),
        (Some(tool), false) => format!("{tool} {msg}"),
        (None, false) => msg.to_string(),
        (None, true) => ev.state.map(|s| s.as_str().to_string()).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(t: u64, state: Option<State>, msg: &str) -> Event {
        let mut e = Event::new(t, "claude", "hook");
        e.state = state;
        e.msg = Some(msg.to_string()).filter(|m| !m.is_empty());
        e.session = Some("s1".to_string());
        e
    }

    #[test]
    fn the_last_line_with_a_state_wins() {
        let mut log = AgentLog::default();
        log.apply(vec![ev(1, Some(State::Working), "go"), ev(2, None, "subagent done")]);
        assert_eq!(log.state(), Some(State::Working));
        log.apply(vec![ev(3, Some(State::Waiting), "approve"), ev(4, None, "x")]);
        assert_eq!(log.state(), Some(State::Waiting));
        assert_eq!(log.last.msg.as_deref(), Some("approve"));
        assert_eq!(log.last.t, 3);
        assert_eq!(log.last_t, 4);
    }

    #[test]
    fn sessions_count_tools_and_subagents() {
        let mut log = AgentLog::default();
        let mut tool = ev(2, Some(State::Working), "src/a.rs");
        tool.tool = Some("Edit".to_string());
        let mut sub = ev(3, None, "subagent done");
        sub.sub = true;
        log.apply(vec![ev(1, Some(State::Working), "go"), tool, sub]);
        let mut other = ev(5, Some(State::Done), "ok");
        other.session = Some("s2".to_string());
        log.apply(vec![other]);
        assert_eq!(log.sessions.len(), 2);
        let first = &log.sessions[0];
        assert_eq!((first.tools, first.subs, first.start, first.last), (1, 1, 1, 3));
        assert_eq!(first.msg.as_deref(), Some("src/a.rs"));
        assert_eq!(log.sessions[1].state, Some(State::Done));
    }

    #[test]
    fn a_pane_is_kept_once_seen() {
        let mut log = AgentLog::default();
        let mut e = ev(1, Some(State::Working), "go");
        e.pane = Some("%4".to_string());
        log.apply(vec![e, ev(2, Some(State::Working), "more")]);
        assert_eq!(log.pane.as_deref(), Some("%4"));
        assert_eq!(log.by.as_deref(), Some("hook"));
    }

    #[test]
    fn old_events_fall_off() {
        let mut log = AgentLog::default();
        log.apply((0..KEEP_EVENTS as u64 + 50).map(|t| ev(t, None, "x")).collect());
        assert_eq!(log.events.len(), KEEP_EVENTS);
        assert_eq!(log.events.front().map(|e| e.t), Some(50));
    }

    #[test]
    fn glyph_and_text_of_an_event() {
        let mut e = ev(1, Some(State::Working), "src/a.rs");
        e.tool = Some("Edit".to_string());
        assert_eq!((glyph_of(&e), text_of(&e).as_str()), ('✎', "Edit src/a.rs"));
        let w = ev(1, Some(State::Waiting), "permission: Bash cargo test");
        assert_eq!((glyph_of(&w), text_of(&w).as_str()), ('●', "permission: Bash cargo test"));
        assert_eq!(glyph_of(&ev(1, Some(State::Working), "add a login")), '»');
        assert_eq!(glyph_of(&ev(1, Some(State::Done), "ok")), '✓');
        assert_eq!(text_of(&ev(1, Some(State::Exited), "")), "exited");
    }

    #[test]
    fn kinds_sort_by_need() {
        let mut kinds =
            [Kind::Exited, Kind::Working, Kind::Idle, Kind::Done, Kind::Error, Kind::Waiting];
        kinds.sort();
        let want =
            [Kind::Waiting, Kind::Error, Kind::Done, Kind::Working, Kind::Idle, Kind::Exited];
        assert_eq!(kinds, want);
        assert!(Kind::Done.needs_you() && !Kind::Working.needs_you());
        assert!(Kind::Working.busy() && Kind::Waiting.busy() && !Kind::Done.busy());
    }
}
