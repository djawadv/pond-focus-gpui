//! Pure pomodoro state machine. No GPUI, no file I/O: "now" is always injected so
//! transitions are deterministic and testable.

use serde::{Deserialize, Serialize};

pub const MINUTE_MS: i64 = 60_000;
pub const GRACE_MS: i64 = 5_000;

pub const FOCUS_RANGE: (u32, u32) = (1, 180);
pub const SHORT_BREAK_RANGE: (u32, u32) = (1, 60);
pub const LONG_BREAK_RANGE: (u32, u32) = (1, 120);
pub const INTERVAL_RANGE: (u32, u32) = (1, 12);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Focus,
    ShortBreak,
    LongBreak,
}

impl Phase {
    pub fn name(self) -> &'static str {
        match self {
            Phase::Focus => "focus",
            Phase::ShortBreak => "shortBreak",
            Phase::LongBreak => "longBreak",
        }
    }

    pub fn from_name(name: &str) -> Phase {
        match name {
            "shortBreak" => Phase::ShortBreak,
            "longBreak" => Phase::LongBreak,
            _ => Phase::Focus,
        }
    }

    /// Human readable name used in notifications.
    pub fn display_name(self) -> &'static str {
        match self {
            Phase::Focus => "Focus",
            Phase::ShortBreak => "Short break",
            Phase::LongBreak => "Long break",
        }
    }

    pub fn is_focus(self) -> bool {
        self == Phase::Focus
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub focus_minutes: u32,
    pub short_break_minutes: u32,
    pub long_break_minutes: u32,
    pub interval: u32,
    pub auto_advance: bool,
    pub sound: bool,
    pub raise_on_complete: bool,
    pub blur: bool,
    pub motion: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            focus_minutes: 25,
            short_break_minutes: 5,
            long_break_minutes: 15,
            interval: 4,
            auto_advance: true,
            sound: true,
            raise_on_complete: true,
            blur: true,
            motion: true,
        }
    }
}

impl Settings {
    pub fn clamped(mut self) -> Self {
        self.focus_minutes = self.focus_minutes.clamp(FOCUS_RANGE.0, FOCUS_RANGE.1);
        self.short_break_minutes = self
            .short_break_minutes
            .clamp(SHORT_BREAK_RANGE.0, SHORT_BREAK_RANGE.1);
        self.long_break_minutes = self
            .long_break_minutes
            .clamp(LONG_BREAK_RANGE.0, LONG_BREAK_RANGE.1);
        self.interval = self.interval.clamp(INTERVAL_RANGE.0, INTERVAL_RANGE.1);
        self
    }

    pub fn duration_ms(&self, phase: Phase) -> i64 {
        let minutes = match phase {
            Phase::Focus => self.focus_minutes,
            Phase::ShortBreak => self.short_break_minutes,
            Phase::LongBreak => self.long_break_minutes,
        };
        i64::from(minutes) * MINUTE_MS
    }
}

/// Snapshot persisted to `state.json`. Only the essentials are kept: the timer
/// always restores paused, exactly like the Qt implementation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PersistedState {
    pub phase: Phase,
    pub cycle: u32,
    pub remaining_ms: i64,
}

#[derive(Clone, Copy, Debug)]
pub struct PhaseCompleted {
    pub finished: Phase,
    pub next: Phase,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct TickOutcome {
    pub changed: bool,
    pub completed: Option<PhaseCompleted>,
}

#[derive(Clone, Debug)]
pub struct Timer {
    phase: Phase,
    running: bool,
    awaiting: bool,
    grace_end_ms: Option<i64>,
    deadline_ms: Option<i64>,
    remaining_ms: i64,
    phase_duration_ms: i64,
    completed_in_cycle: u32,
    settings: Settings,
}

impl Timer {
    pub fn new(settings: Settings) -> Self {
        let settings = settings.clamped();
        let phase = Phase::Focus;
        let phase_duration_ms = settings.duration_ms(phase);
        Timer {
            phase,
            running: false,
            awaiting: false,
            grace_end_ms: None,
            deadline_ms: None,
            remaining_ms: phase_duration_ms,
            phase_duration_ms,
            completed_in_cycle: 0,
            settings,
        }
    }

    pub fn restore(settings: Settings, state: PersistedState) -> Self {
        let mut timer = Timer::new(settings);
        timer.phase = state.phase;
        timer.completed_in_cycle = state.cycle.min(timer.settings.interval);
        timer.phase_duration_ms = timer.settings.duration_ms(timer.phase);
        timer.remaining_ms =
            if state.remaining_ms > 0 && state.remaining_ms <= timer.phase_duration_ms {
                state.remaining_ms
            } else {
                timer.phase_duration_ms
            };
        timer
    }

    #[allow(dead_code)]
    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn settings_mut(&mut self) -> &mut Settings {
        &mut self.settings
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    #[allow(dead_code)]
    pub fn is_awaiting(&self) -> bool {
        self.awaiting
    }

    pub fn is_idle(&self) -> bool {
        !self.running && !self.awaiting
    }

    /// True while the countdown or the auto-advance grace window is live.
    pub fn is_active(&self) -> bool {
        self.running || self.grace_end_ms.is_some()
    }

    #[allow(dead_code)]
    pub fn remaining_ms(&self) -> i64 {
        self.remaining_ms
    }

    #[allow(dead_code)]
    pub fn phase_duration_ms(&self) -> i64 {
        self.phase_duration_ms
    }

    pub fn completed_in_cycle(&self) -> u32 {
        self.completed_in_cycle
    }

    pub fn interval(&self) -> u32 {
        self.settings.interval
    }

    pub fn progress(&self) -> f32 {
        if self.phase_duration_ms <= 0 {
            return 0.0;
        }
        let done = 1.0 - self.remaining_ms as f32 / self.phase_duration_ms as f32;
        done.clamp(0.0, 1.0)
    }

    pub fn grace_seconds(&self, now_ms: i64) -> u32 {
        let Some(end) = self.grace_end_ms else {
            return 0;
        };
        let left = end - now_ms;
        if left <= 0 {
            0
        } else {
            ((left + 999) / 1000) as u32
        }
    }

    pub fn phase_label(&self) -> String {
        match self.phase {
            Phase::Focus => format!(
                "FOCUS · SESSION {} OF {}",
                (self.completed_in_cycle + 1).min(self.settings.interval),
                self.settings.interval
            ),
            Phase::ShortBreak => "SHORT BREAK".to_string(),
            Phase::LongBreak => "LONG BREAK".to_string(),
        }
    }

    pub fn status_text(&self, now_ms: i64) -> String {
        if self.awaiting {
            let seconds = self.grace_seconds(now_ms);
            if seconds > 0 {
                return format!("starts in {seconds}…");
            }
            return "press start".to_string();
        }
        if !self.running {
            return "paused".to_string();
        }
        String::new()
    }

    pub fn format_remaining(&self) -> String {
        format_time(self.remaining_ms)
    }

    pub fn toggle(&mut self, now_ms: i64) {
        if self.running {
            self.pause(now_ms);
        } else {
            self.start(now_ms);
        }
    }

    pub fn start(&mut self, now_ms: i64) {
        if self.running {
            return;
        }
        if self.remaining_ms <= 0 {
            self.remaining_ms = self.phase_duration_ms;
        }
        self.awaiting = false;
        self.grace_end_ms = None;
        self.running = true;
        self.deadline_ms = Some(now_ms + self.remaining_ms);
    }

    pub fn pause(&mut self, now_ms: i64) {
        if !self.running && !self.awaiting {
            return;
        }
        if self.running {
            if let Some(deadline) = self.deadline_ms {
                self.remaining_ms = (deadline - now_ms).max(0);
            }
            self.running = false;
            self.deadline_ms = None;
        }
        // Pausing during the grace window cancels the auto-start and waits for a
        // manual start instead.
        self.grace_end_ms = None;
    }

    pub fn reset(&mut self) {
        self.running = false;
        self.awaiting = false;
        self.grace_end_ms = None;
        self.deadline_ms = None;
        self.phase_duration_ms = self.settings.duration_ms(self.phase);
        self.remaining_ms = self.phase_duration_ms;
    }

    pub fn skip(&mut self) {
        let next = match self.phase {
            Phase::Focus => Phase::ShortBreak,
            Phase::ShortBreak => Phase::Focus,
            Phase::LongBreak => {
                self.completed_in_cycle = 0;
                Phase::Focus
            }
        };
        self.phase = next;
        self.running = false;
        self.awaiting = false;
        self.grace_end_ms = None;
        self.deadline_ms = None;
        self.phase_duration_ms = self.settings.duration_ms(next);
        self.remaining_ms = self.phase_duration_ms;
    }

    pub fn apply_durations(
        &mut self,
        focus: u32,
        short_break: u32,
        long_break: u32,
        interval: u32,
    ) {
        self.settings.focus_minutes = focus.clamp(FOCUS_RANGE.0, FOCUS_RANGE.1);
        self.settings.short_break_minutes =
            short_break.clamp(SHORT_BREAK_RANGE.0, SHORT_BREAK_RANGE.1);
        self.settings.long_break_minutes = long_break.clamp(LONG_BREAK_RANGE.0, LONG_BREAK_RANGE.1);
        self.settings.interval = interval.clamp(INTERVAL_RANGE.0, INTERVAL_RANGE.1);
        self.completed_in_cycle = self.completed_in_cycle.min(self.settings.interval);

        if self.is_idle() {
            self.phase_duration_ms = self.settings.duration_ms(self.phase);
            self.remaining_ms = self.phase_duration_ms;
        }
    }

    pub fn reset_cycle(&mut self) {
        self.completed_in_cycle = 0;
    }

    /// Advance the clock. Returns whether anything visible changed and, if a
    /// phase just finished, which phases transitioned.
    pub fn tick(&mut self, now_ms: i64) -> TickOutcome {
        if let Some(grace_end) = self.grace_end_ms {
            if now_ms >= grace_end {
                self.grace_end_ms = None;
                self.start(now_ms);
                return TickOutcome {
                    changed: true,
                    completed: None,
                };
            }
            // Keep redrawing so the "starts in N…" text updates.
            return TickOutcome {
                changed: true,
                completed: None,
            };
        }

        if !self.running {
            return TickOutcome::default();
        }

        if let Some(deadline) = self.deadline_ms {
            self.remaining_ms = (deadline - now_ms).max(0);
        }
        if self.remaining_ms == 0 {
            return TickOutcome {
                changed: true,
                completed: Some(self.complete_phase(now_ms)),
            };
        }

        TickOutcome {
            changed: true,
            completed: None,
        }
    }

    fn complete_phase(&mut self, now_ms: i64) -> PhaseCompleted {
        let finished = self.phase;
        if finished == Phase::Focus {
            self.completed_in_cycle = (self.completed_in_cycle + 1).min(self.settings.interval);
        }

        let next = match finished {
            Phase::Focus => {
                if self.completed_in_cycle >= self.settings.interval {
                    Phase::LongBreak
                } else {
                    Phase::ShortBreak
                }
            }
            Phase::ShortBreak => Phase::Focus,
            Phase::LongBreak => {
                self.completed_in_cycle = 0;
                Phase::Focus
            }
        };

        self.running = false;
        self.awaiting = true;
        self.phase = next;
        self.phase_duration_ms = self.settings.duration_ms(next);
        self.remaining_ms = self.phase_duration_ms;
        self.deadline_ms = None;
        self.grace_end_ms = if self.settings.auto_advance {
            Some(now_ms + GRACE_MS)
        } else {
            None
        };

        PhaseCompleted { finished, next }
    }

    /// Snapshot for persistence. When running, the remaining time is computed
    /// against the wall clock, matching `saveStatePaused` in the Qt app.
    pub fn snapshot(&self, now_ms: i64) -> PersistedState {
        let remaining_ms = if self.running {
            self.deadline_ms
                .map(|deadline| (deadline - now_ms).max(0))
                .unwrap_or(self.remaining_ms)
        } else {
            self.remaining_ms
        };
        PersistedState {
            phase: self.phase,
            cycle: self.completed_in_cycle,
            remaining_ms,
        }
    }
}

pub fn format_time(remaining_ms: i64) -> String {
    let total_seconds = (remaining_ms.max(0) as f64 / 1000.0).ceil() as i64;
    let minutes = total_seconds / 60;
    let seconds = total_seconds % 60;
    format!("{minutes:02}:{seconds:02}")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;

    fn timer() -> Timer {
        Timer::new(Settings::default())
    }

    fn focus_ms(settings: &Settings) -> i64 {
        settings.duration_ms(Phase::Focus)
    }

    #[test]
    fn starts_paused_at_full_focus_duration() {
        let t = timer();
        assert_eq!(t.phase(), Phase::Focus);
        assert!(!t.is_running());
        assert!(!t.is_awaiting());
        assert_eq!(t.remaining_ms(), 25 * MINUTE_MS);
        assert_eq!(t.status_text(0), "paused");
        assert_eq!(t.phase_label(), "FOCUS · SESSION 1 OF 4");
    }

    #[test]
    fn start_and_pause_track_wall_clock() {
        let mut t = timer();
        t.start(1_000);
        assert!(t.is_running());
        assert!(t.tick(61_000).changed);
        assert_eq!(t.remaining_ms(), 24 * MINUTE_MS);
        t.pause(61_000);
        assert!(!t.is_running());
        assert_eq!(t.remaining_ms(), 24 * MINUTE_MS);
        assert_eq!(t.status_text(61_000), "paused");
    }

    #[test]
    fn focus_completion_moves_to_short_break_with_grace() {
        let mut t = timer();
        t.start(0);
        let end = focus_ms(t.settings());
        let outcome = t.tick(end);
        let done = outcome.completed.expect("phase completion");
        assert_eq!(done.finished, Phase::Focus);
        assert_eq!(done.next, Phase::ShortBreak);
        assert_eq!(t.phase(), Phase::ShortBreak);
        assert!(t.is_awaiting());
        assert_eq!(t.completed_in_cycle(), 1);
        assert_eq!(t.grace_seconds(end), 5);
        assert_eq!(t.status_text(end), "starts in 5…");
    }

    #[test]
    fn grace_window_auto_starts_next_phase() {
        let mut t = timer();
        t.start(0);
        let done_at = focus_ms(t.settings());
        t.tick(done_at);
        let started = t.tick(done_at + GRACE_MS);
        assert!(started.completed.is_none());
        assert!(t.is_running());
        assert!(!t.is_awaiting());
        assert_eq!(t.phase(), Phase::ShortBreak);
        assert_eq!(t.remaining_ms(), t.phase_duration_ms());
    }

    #[test]
    fn pausing_during_grace_cancels_auto_start() {
        let mut t = timer();
        t.start(0);
        t.tick(focus_ms(t.settings()));
        t.pause(1000);
        assert!(t.is_awaiting());
        assert!(!t.is_active());
        assert_eq!(t.grace_seconds(1000), 0);
        assert_eq!(t.status_text(1000), "press start");
        t.start(2000);
        assert!(t.is_running());
        assert!(!t.is_awaiting());
    }

    #[test]
    fn auto_advance_off_waits_for_manual_start() {
        let mut settings = Settings::default();
        settings.auto_advance = false;
        let mut t = Timer::new(settings);
        t.start(0);
        t.tick(t.phase_duration_ms());
        assert!(t.is_awaiting());
        assert!(!t.is_active());
        assert_eq!(t.status_text(1), "press start");
    }

    #[test]
    fn fourth_focus_leads_to_long_break_and_resets_cycle() {
        let mut settings = Settings::default();
        settings.auto_advance = false;
        let mut t = Timer::new(settings);

        for completed in 1..=4 {
            t.start(0);
            t.tick(t.phase_duration_ms());
            assert_eq!(t.completed_in_cycle(), completed);
            if completed < 4 {
                assert_eq!(t.phase(), Phase::ShortBreak);
                t.start(0);
                t.tick(t.phase_duration_ms());
                assert_eq!(t.phase(), Phase::Focus);
            } else {
                assert_eq!(t.phase(), Phase::LongBreak);
            }
        }

        t.start(0);
        t.tick(t.phase_duration_ms());
        assert_eq!(t.phase(), Phase::Focus);
        assert_eq!(t.completed_in_cycle(), 0);
    }

    #[test]
    fn skip_semantics() {
        let mut t = timer();
        t.start(0);
        t.skip();
        assert_eq!(t.phase(), Phase::ShortBreak);
        assert!(!t.is_active());
        assert_eq!(t.remaining_ms(), 5 * MINUTE_MS);
        t.skip();
        assert_eq!(t.phase(), Phase::Focus);

        let mut settings = Settings::default();
        settings.auto_advance = false;
        let mut t = Timer::new(settings);
        for session in 1..=4 {
            t.start(0);
            t.tick(t.phase_duration_ms());
            assert_eq!(t.completed_in_cycle(), session);
            if session < 4 {
                assert_eq!(t.phase(), Phase::ShortBreak);
                t.start(0);
                t.tick(t.phase_duration_ms());
                assert_eq!(t.phase(), Phase::Focus);
            }
        }
        assert_eq!(t.phase(), Phase::LongBreak);
        assert_eq!(t.completed_in_cycle(), 4);
        t.skip();
        assert_eq!(t.phase(), Phase::Focus);
        assert_eq!(t.completed_in_cycle(), 0);
    }

    #[test]
    fn skip_from_long_break_resets_cycle() {
        let mut settings = Settings::default();
        settings.auto_advance = false;
        settings.interval = 1;
        let mut t = Timer::new(settings);
        t.start(0);
        t.tick(t.phase_duration_ms());
        assert_eq!(t.phase(), Phase::LongBreak);
        assert_eq!(t.completed_in_cycle(), 1);
        t.skip();
        assert_eq!(t.phase(), Phase::Focus);
        assert_eq!(t.completed_in_cycle(), 0);
    }

    #[test]
    fn reset_restores_phase_duration() {
        let mut t = timer();
        t.start(0);
        t.tick(60_000);
        t.reset();
        assert_eq!(t.phase(), Phase::Focus);
        assert_eq!(t.remaining_ms(), 25 * MINUTE_MS);
        assert!(!t.is_running());
        assert!(!t.is_awaiting());
    }

    #[test]
    fn apply_durations_clamps_and_resets_only_when_idle() {
        let mut t = timer();
        t.apply_durations(500, 500, 500, 99);
        assert_eq!(t.settings().focus_minutes, 180);
        assert_eq!(t.settings().short_break_minutes, 60);
        assert_eq!(t.settings().long_break_minutes, 120);
        assert_eq!(t.settings().interval, 12);
        assert_eq!(t.remaining_ms(), 180 * MINUTE_MS);

        let mut t = timer();
        t.start(0);
        t.apply_durations(50, 5, 15, 4);
        assert_eq!(t.remaining_ms(), 25 * MINUTE_MS);
        assert_eq!(t.settings().focus_minutes, 50);
    }

    #[test]
    fn restore_keeps_valid_remaining_and_resets_invalid() {
        let settings = Settings::default();
        let restored = Timer::restore(
            settings.clone(),
            PersistedState {
                phase: Phase::ShortBreak,
                cycle: 2,
                remaining_ms: 90_000,
            },
        );
        assert_eq!(restored.phase(), Phase::ShortBreak);
        assert_eq!(restored.remaining_ms(), 90_000);
        assert_eq!(restored.completed_in_cycle(), 2);
        assert!(!restored.is_running());

        let invalid = Timer::restore(
            settings,
            PersistedState {
                phase: Phase::Focus,
                cycle: 99,
                remaining_ms: 0,
            },
        );
        assert_eq!(invalid.remaining_ms(), 25 * MINUTE_MS);
        assert_eq!(invalid.completed_in_cycle(), 4);
    }

    #[test]
    fn snapshot_uses_wall_clock_while_running() {
        let mut t = timer();
        t.start(10_000);
        t.tick(70_000);
        let snap = t.snapshot(70_000);
        assert_eq!(snap.phase, Phase::Focus);
        assert_eq!(snap.remaining_ms, 24 * MINUTE_MS);
    }

    #[test]
    fn format_time_rounds_up() {
        assert_eq!(format_time(0), "00:00");
        assert_eq!(format_time(1), "00:01");
        assert_eq!(format_time(999), "00:01");
        assert_eq!(format_time(60_000), "01:00");
        assert_eq!(format_time(1_500_000), "25:00");
        assert_eq!(format_time(-10), "00:00");
    }

    #[test]
    fn progress_moves_from_zero_to_one() {
        let mut t = timer();
        assert_eq!(t.progress(), 0.0);
        t.start(0);
        t.tick(focus_ms(t.settings()) / 2);
        assert!((t.progress() - 0.5).abs() < 0.001);
        t.tick(focus_ms(t.settings()));
        assert_eq!(t.progress(), 0.0); // next phase, full duration
    }

    #[test]
    fn phase_label_counts_sessions() {
        let mut settings = Settings::default();
        settings.auto_advance = false;
        let mut t = Timer::new(settings);
        assert_eq!(t.phase_label(), "FOCUS · SESSION 1 OF 4");
        t.start(0);
        t.tick(t.phase_duration_ms());
        t.start(0);
        t.tick(t.phase_duration_ms());
        assert_eq!(t.phase_label(), "FOCUS · SESSION 2 OF 4");
    }
}
