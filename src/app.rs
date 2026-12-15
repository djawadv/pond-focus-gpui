//! The root GPUI entity. Renders the timer face and the settings sheet, owns
//! the ticker, keyboard shortcuts, persistence and alerts.

use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, ClickEvent, Context, CursorStyle, Div, ElementId,
    FocusHandle, Hsla, KeyDownEvent, MouseButton, ResizeEdge, SharedString, SpringAnimation,
    SpringConfig, Stateful, Task, Window, div, prelude::*, px, rgb, transparent_black,
};

use crate::alerts;
use crate::storage::{self, Stats, Storage};
use crate::theme::{Color, Palette, ThemeWatcher};
use crate::timer::{Settings, Timer};

const UI_FONT: &str = "Geist";
const CLOCK_FONT: &str = "Source Serif 4";
const MONO_FONT: &str = "Geist";

const RADIUS: f32 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DurationField {
    Focus,
    ShortBreak,
    LongBreak,
    Interval,
}

impl DurationField {
    fn range(self) -> (u32, u32) {
        match self {
            DurationField::Focus => (1, 180),
            DurationField::ShortBreak => (1, 60),
            DurationField::LongBreak => (1, 120),
            DurationField::Interval => (1, 12),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BehaviorField {
    AutoAdvance,
    Sound,
    RaiseOnComplete,
    Blur,
    Motion,
}

#[derive(Clone, Debug)]
struct EditState {
    field: DurationField,
    buffer: String,
    /// Qt's value field selects all its text when editing starts, so the
    /// first keystroke replaces the value rather than appending to it.
    replace_on_type: bool,
}

#[derive(Clone, Copy, Debug)]
enum ResetState {
    Idle,
    Confirm(i64),
    Cleared(i64),
}

pub struct PondFocus {
    timer: Timer,
    stats: Stats,
    storage: Storage,
    theme: ThemeWatcher,
    settings_open: bool,
    window_active: bool,
    editing: Option<EditState>,
    reset: ResetState,
    /// Bumped whenever the timer face changes phase; keys the face animation.
    face_generation: u64,
    focus_handle: FocusHandle,
    _ticker: Task<()>,
}

#[derive(Clone, Copy)]
struct Skin {
    text: Hsla,
    text_55: Hsla,
    text_45: Hsla,
    surface: Hsla,
    card_border: Hsla,
    control_fill: Hsla,
    hover: Hsla,
    hover_border: Hsla,
    pressed: Hsla,
    outline: Hsla,
    today_fill: Hsla,
}

impl Skin {
    fn new(palette: &Palette, active: bool, translucent: bool) -> Self {
        let panel = hsla(palette.panel_gradient_top);
        let text = hsla(palette.text);
        Skin {
            text,
            text_55: with_alpha(text, 0.55),
            text_45: with_alpha(text, 0.45),
            surface: Hsla {
                a: if translucent {
                    if active { 0.70 } else { 0.60 }
                } else {
                    1.0
                },
                ..panel
            },
            card_border: if active {
                hsla(palette.panel_border)
            } else {
                with_alpha(hsla(palette.panel_border), 0.45)
            },
            control_fill: hsla(palette.control_fill),
            hover: hsla(palette.drawer_row_hover),
            hover_border: with_alpha(hsla(palette.today_fill), 0.45),
            pressed: with_alpha(text, 0.16),
            outline: hsla(palette.outline),
            today_fill: hsla(palette.today_fill),
        }
    }
}

impl PondFocus {
    pub fn new(
        storage: Storage,
        settings: Settings,
        state: Option<crate::timer::PersistedState>,
        stats: Stats,
        theme: ThemeWatcher,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let timer = match state {
            Some(state) => Timer::restore(settings, state),
            None => Timer::new(settings),
        };
        let focus_handle = cx.focus_handle();
        let window_active = window.is_window_active();

        cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            if this.window_active != active {
                this.window_active = active;
                cx.notify();
            }
        })
        .detach();

        cx.on_app_quit(|this, _cx| {
            let state = this.timer.snapshot(now_ms());
            let _ = this.storage.save_state(state);
            async {}
        })
        .detach();

        let ticker = cx.spawn(async move |this, cx| {
            loop {
                let delay = this
                    .read_with(cx, |this, _| {
                        if this.timer.is_active() || !matches!(this.reset, ResetState::Idle) {
                            200
                        } else {
                            1_000
                        }
                    })
                    .unwrap_or(1_000);
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                if this
                    .update_in(cx, |this, window, cx| this.on_tick(window, cx))
                    .is_err()
                {
                    break;
                }
            }
        });

        PondFocus {
            timer,
            stats,
            storage,
            theme,
            settings_open: false,
            window_active,
            editing: None,
            reset: ResetState::Idle,
            face_generation: 0,
            focus_handle,
            _ticker: ticker,
        }
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus_handle
    }

    fn on_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let now = now_ms();
        let was_active = self.timer.is_active();
        let outcome = self.timer.tick(now);
        let mut changed = outcome.changed || self.timer.is_active() != was_active;

        if let Some(completed) = outcome.completed {
            changed = true;
            self.face_generation = self.face_generation.wrapping_add(1);
            if completed.finished.is_focus() {
                let today = storage::today_key();
                self.stats.increment(&today);
                let _ = self.storage.save_stats(&self.stats);
            }
            self.persist_state();
            alerts::announce(completed, self.timer.settings(), &self.storage, cx);
            if self.timer.settings().raise_on_complete {
                window.activate_window();
            }
        }

        if self.theme.refresh() {
            changed = true;
        }

        if self.settle_reset(now) {
            changed = true;
        }

        if changed {
            cx.notify();
        }
    }

    fn settle_reset(&mut self, now: i64) -> bool {
        match self.reset {
            ResetState::Confirm(deadline) if now >= deadline => {
                self.reset = ResetState::Idle;
                true
            }
            ResetState::Cleared(deadline) if now >= deadline => {
                self.reset = ResetState::Idle;
                true
            }
            _ => false,
        }
    }

    fn persist_state(&self) {
        let _ = self.storage.save_state(self.timer.snapshot(now_ms()));
    }

    fn persist_settings(&self, cx: &mut Context<Self>) {
        let _ = self.storage.save_settings(self.timer.settings());
        cx.notify();
    }

    fn toggle_timer(&mut self, cx: &mut Context<Self>) {
        self.timer.toggle(now_ms());
        self.persist_state();
        cx.notify();
    }

    fn reset_timer(&mut self, cx: &mut Context<Self>) {
        self.timer.reset();
        self.face_generation = self.face_generation.wrapping_add(1);
        self.persist_state();
        cx.notify();
    }

    fn skip_phase(&mut self, cx: &mut Context<Self>) {
        self.timer.skip();
        self.face_generation = self.face_generation.wrapping_add(1);
        self.persist_state();
        cx.notify();
    }

    fn field_value(&self, field: DurationField) -> u32 {
        let settings = self.timer.settings();
        match field {
            DurationField::Focus => settings.focus_minutes,
            DurationField::ShortBreak => settings.short_break_minutes,
            DurationField::LongBreak => settings.long_break_minutes,
            DurationField::Interval => settings.interval,
        }
    }

    fn set_field(&mut self, field: DurationField, value: u32, cx: &mut Context<Self>) {
        let settings = self.timer.settings().clone();
        let (focus, short_break, long_break, interval) = match field {
            DurationField::Focus => (
                value,
                settings.short_break_minutes,
                settings.long_break_minutes,
                settings.interval,
            ),
            DurationField::ShortBreak => (
                settings.focus_minutes,
                value,
                settings.long_break_minutes,
                settings.interval,
            ),
            DurationField::LongBreak => (
                settings.focus_minutes,
                settings.short_break_minutes,
                value,
                settings.interval,
            ),
            DurationField::Interval => (
                settings.focus_minutes,
                settings.short_break_minutes,
                settings.long_break_minutes,
                value,
            ),
        };
        self.timer
            .apply_durations(focus, short_break, long_break, interval);
        self.persist_settings(cx);
        self.persist_state();
    }

    fn step_field(&mut self, field: DurationField, delta: i32, cx: &mut Context<Self>) {
        let (from, to) = field.range();
        let current = self.field_value(field) as i32;
        let next = (current + delta).clamp(from as i32, to as i32) as u32;
        if next != current as u32 {
            self.set_field(field, next, cx);
        }
    }

    fn begin_edit(&mut self, field: DurationField, window: &mut Window, cx: &mut Context<Self>) {
        let switching = self
            .editing
            .as_ref()
            .is_some_and(|edit| edit.field != field);
        if switching {
            self.commit_edit(cx);
        }
        self.editing = Some(EditState {
            field,
            buffer: self.field_value(field).to_string(),
            replace_on_type: true,
        });
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    fn commit_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = self.editing.take() else {
            return;
        };
        if let Ok(parsed) = edit.buffer.trim().parse::<u32>() {
            let (from, to) = edit.field.range();
            let value = parsed.clamp(from, to);
            self.set_field(edit.field, value, cx);
        } else {
            cx.notify();
        }
    }

    fn cancel_edit(&mut self, cx: &mut Context<Self>) {
        if self.editing.take().is_some() {
            cx.notify();
        }
    }

    fn nudge_edit(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(edit) = &self.editing else {
            return;
        };
        let field = edit.field;
        let current = edit
            .buffer
            .parse::<u32>()
            .unwrap_or_else(|_| self.field_value(field));
        let (from, to) = field.range();
        let next = (current as i32 + delta).clamp(from as i32, to as i32) as u32;
        if let Some(edit) = &mut self.editing {
            edit.buffer = next.to_string();
            edit.replace_on_type = false;
        }
        cx.notify();
    }

    fn type_digit(&mut self, digit: char, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.editing else {
            return;
        };
        if edit.replace_on_type {
            edit.buffer.clear();
            edit.replace_on_type = false;
        }
        if edit.buffer.len() < 4 {
            if edit.buffer == "0" {
                edit.buffer.clear();
            }
            edit.buffer.push(digit);
            cx.notify();
        }
    }

    fn backspace_edit(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &mut self.editing else {
            return;
        };
        if edit.replace_on_type {
            edit.buffer.clear();
            edit.replace_on_type = false;
        } else {
            edit.buffer.pop();
        }
        cx.notify();
    }

    fn toggle_behavior(&mut self, field: BehaviorField, cx: &mut Context<Self>) {
        {
            let settings = self.timer.settings_mut();
            match field {
                BehaviorField::AutoAdvance => settings.auto_advance = !settings.auto_advance,
                BehaviorField::Sound => settings.sound = !settings.sound,
                BehaviorField::RaiseOnComplete => {
                    settings.raise_on_complete = !settings.raise_on_complete
                }
                BehaviorField::Blur => settings.blur = !settings.blur,
                BehaviorField::Motion => settings.motion = !settings.motion,
            }
        }
        self.persist_settings(cx);
    }

    fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        if self.settings_open {
            self.commit_edit(cx);
            self.settings_open = false;
        } else {
            self.editing = None;
            self.settings_open = true;
        }
        cx.notify();
    }

    fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.commit_edit(cx);
        self.settings_open = false;
        cx.notify();
    }

    fn activate_reset(&mut self, cx: &mut Context<Self>) {
        let now = now_ms();
        match self.reset {
            ResetState::Confirm(deadline) if now < deadline => {
                self.stats.clear();
                let _ = self.storage.save_stats(&self.stats);
                self.timer.reset_cycle();
                self.persist_state();
                self.reset = ResetState::Cleared(now + 1_500);
            }
            ResetState::Idle => {
                self.reset = ResetState::Confirm(now + 3_000);
            }
            _ => {
                self.reset = ResetState::Confirm(now + 3_000);
            }
        }
        cx.notify();
    }

    fn quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.persist_state();
        window.remove_window();
        cx.notify();
    }

    fn handle_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let modified = event.keystroke.modifiers.modified();

        if self.editing.is_some() {
            match key {
                "escape" => self.cancel_edit(cx),
                "enter" => self.commit_edit(cx),
                "backspace" => self.backspace_edit(cx),
                "up" => self.nudge_edit(1, cx),
                "down" => self.nudge_edit(-1, cx),
                _ => {
                    if !modified {
                        let typed = event.keystroke.key_char.as_deref().unwrap_or(key);
                        let mut chars = typed.chars();
                        match (chars.next(), chars.next()) {
                            (Some(digit), None) if digit.is_ascii_digit() => {
                                self.type_digit(digit, cx)
                            }
                            _ => {}
                        }
                    }
                }
            }
            return;
        }

        if modified {
            return;
        }

        match key {
            "escape" => {
                if self.settings_open {
                    self.close_settings(cx);
                } else {
                    self.quit(window, cx);
                }
            }
            "space" => self.toggle_timer(cx),
            "r" => self.reset_timer(cx),
            "s" => self.skip_phase(cx),
            _ => {}
        }
    }

    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let skin = Skin::new(
            &self.theme.palette,
            self.window_active,
            self.timer.settings().blur,
        );
        let active = self.window_active;

        let body = if self.settings_open {
            self.render_settings(skin, cx)
                .with_animation(
                    ElementId::Name(SharedString::from("settings-panel")),
                    Animation::new(Duration::from_millis(180)).with_easing(gpui::ease_in_out),
                    |element, t| element.opacity(t),
                )
                .into_any_element()
        } else {
            self.render_timer_view(skin, window, cx).into_any_element()
        };

        let content = div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.render_header(skin, cx))
            .child(body)
            .with_animation(
                ElementId::Name(SharedString::from(format!("content-{active}"))),
                Animation::new(Duration::from_millis(180)).with_easing(gpui::ease_in_out),
                move |element, t| {
                    let from = if active { 0.82 } else { 1.0 };
                    let to = if active { 1.0 } else { 0.82 };
                    element.opacity(from + (to - from) * t)
                },
            );

        let card = div()
            .id("pond-focus-card")
            .relative()
            .size_full()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(skin.card_border)
            .bg(skin.surface)
            .overflow_hidden()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.handle_key(event, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _event, _window, cx| {
                    if this.editing.is_some() {
                        this.commit_edit(cx);
                    }
                }),
            )
            .child(content)
            .child(self.render_resize_grip());

        // The root fills the transparent window; the card paints the glass.
        let _ = window;
        div()
            .size_full()
            .bg(transparent_black())
            .child(card)
            .into_any_element()
    }

    fn render_header(&self, skin: Skin, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("header")
            .h(px(44.))
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .on_mouse_down(MouseButton::Left, |_event, window, _cx| {
                window.start_window_move()
            })
            .child(
                div()
                    .ml(px(16.))
                    .font_family(UI_FONT)
                    .text_size(px(13.))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .text_color(skin.text)
                    .child("Pond Focus"),
            )
            .child(div().flex_1())
            .child(
                div()
                    .mr(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(self.header_button(
                        "header-settings",
                        "icons/settings.svg",
                        14.0,
                        skin,
                        cx.listener(|this, _event, _window, cx| this.toggle_settings(cx)),
                    ))
                    .child(self.header_button(
                        "header-close",
                        "icons/close.svg",
                        14.0,
                        skin,
                        cx.listener(|this, _event, window, cx| this.quit(window, cx)),
                    )),
            )
    }

    fn header_button(
        &self,
        id: &'static str,
        icon_path: &'static str,
        icon_size: f32,
        skin: Skin,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .size(px(26.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(transparent_black())
            .cursor_pointer()
            .hover(move |style| style.bg(skin.hover))
            .active(move |style| style.bg(skin.pressed))
            .on_mouse_down(MouseButton::Left, |_event, _window, cx| {
                cx.stop_propagation()
            })
            .child(icon(icon_path, icon_size, skin.text, 0.72))
            .on_click(on_click)
    }

    fn render_resize_grip(&self) -> Stateful<Div> {
        div()
            .id("resize-grip")
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(18.))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .on_mouse_down(MouseButton::Left, |_event, window, _cx| {
                window.start_window_resize(ResizeEdge::BottomRight)
            })
    }

    fn render_timer_view(&self, skin: Skin, window: &Window, cx: &mut Context<Self>) -> Div {
        let count = self.stats.count(&storage::today_key());
        let today = if count == 1 {
            format!("Today · {count} pomodoro")
        } else {
            format!("Today · {count} pomodoros")
        };
        let cluster = div()
            .flex()
            .flex_col()
            .items_center()
            .child(self.render_face(skin))
            .child(div().mt(px(28.)).child(self.render_controls(skin, cx)));

        let cluster = if self.timer.settings().motion {
            // While running, the timer springs down to the vertical middle of
            // the window. Face height is the sum of its fixed rows: label 14 +
            // clock 98 + progress 4 + dots 6 + status 14 + 4*10 gaps = 176.
            const HEADER_HEIGHT: f32 = 44.0;
            const TIMER_TOP_PADDING: f32 = 24.0;
            const FACE_HEIGHT: f32 = 176.0;
            let running = self.timer.is_running();
            let viewport_height = f32::from(window.viewport_size().height);
            // Center the timer face on the window; the controls ride along.
            let centered_offset =
                (viewport_height / 2.0 - HEADER_HEIGHT - TIMER_TOP_PADDING - FACE_HEIGHT / 2.0)
                    .max(0.0);
            cluster
                .relative()
                .with_spring(
                    "timer-motion",
                    SpringAnimation::new(SpringConfig::new(170.0, 26.0, 1.0))
                        .to(px(if running { centered_offset } else { 0.0 }))
                        .from(px(0.))
                        .with_epsilon(0.01),
                    |el, offset| el.top(offset),
                )
                .into_any_element()
        } else {
            cluster.into_any_element()
        };

        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(24.))
            .child(cluster)
            .child(div().flex_1())
            .child(
                div()
                    .mb(px(18.))
                    .font_family(MONO_FONT)
                    .text_size(px(11.))
                    .text_color(skin.text_55)
                    .child(today),
            )
    }

    fn render_face(&self, skin: Skin) -> AnyElement {
        let now = now_ms();
        let running = self.timer.is_running();
        let motion = self.timer.settings().motion;
        let clock_opacity = if running { 1.0 } else { 0.7 };
        let progress_width = 260.0 * self.timer.progress();
        let face_animation =
            Animation::new(Duration::from_millis(220)).with_easing(gpui::ease_out_quint());
        let motion_key = format!("motion-{running}-{}", self.face_generation);
        let motion_animation =
            Animation::new(Duration::from_millis(if running { 480 } else { 320 }))
                .with_easing(gpui::ease_in_out);
        let dots: Vec<_> = (0..self.timer.interval())
            .map(|index| {
                let color = if index < self.timer.completed_in_cycle() {
                    skin.today_fill
                } else {
                    skin.control_fill
                };
                div()
                    .size(px(6.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(color)
                    .into_any_element()
            })
            .collect();

        let face = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_size(px(11.))
                    .line_height(px(14.))
                    .text_color(skin.text_55)
                    .child(self.timer.phase_label())
                    .with_animation(
                        ElementId::Name(SharedString::from(format!(
                            "phase-{}",
                            self.face_generation
                        ))),
                        face_animation.clone(),
                        |el, t| el.opacity(0.35 + 0.65 * t),
                    ),
            )
            .child(
                div()
                    .font_family(CLOCK_FONT)
                    .text_size(px(84.))
                    .font_weight(gpui::FontWeight::LIGHT)
                    .line_height(px(98.))
                    .text_color(skin.text)
                    .child(self.timer.format_remaining())
                    .with_animation(
                        ElementId::Name(SharedString::from(if motion {
                            format!("clock-motion-{motion_key}")
                        } else {
                            format!("clock-{}", self.face_generation)
                        })),
                        if motion {
                            motion_animation.clone()
                        } else {
                            face_animation.clone()
                        },
                        move |el, t| {
                            if !motion {
                                el.opacity(clock_opacity * t)
                            } else {
                                let (fade, scale) = if running {
                                    (
                                        piecewise(t, &[(0.0, 0.0), (0.35, 1.0)]),
                                        piecewise(
                                            t,
                                            &[(0.0, 1.0), (0.4, 1.0), (0.7, 0.88), (1.0, 1.0)],
                                        ),
                                    )
                                } else {
                                    (1.0, 0.94 + 0.06 * t)
                                };
                                el.opacity(clock_opacity * fade).text_size(px(84.0 * scale))
                            }
                        },
                    ),
            )
            .child(
                div()
                    .relative()
                    .w(px(260.))
                    .h(px(4.))
                    .rounded(px(2.))
                    .bg(skin.control_fill)
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .h(px(4.))
                            .w(px(progress_width))
                            .rounded(px(2.))
                            .bg(gpui::linear_gradient(
                                90.0,
                                gpui::linear_color_stop(rgb(0xD1C9FF), 0.0),
                                gpui::linear_color_stop(rgb(0xD8B9FD), 1.0),
                            )),
                    )
                    .with_animation(
                        ElementId::Name(SharedString::from(format!(
                            "progress-{}",
                            self.face_generation
                        ))),
                        face_animation,
                        |el, t| el.opacity(t),
                    ),
            )
            .child(div().flex().gap(px(6.)).children(dots))
            .child(
                div()
                    .h(px(14.))
                    .font_family(MONO_FONT)
                    .text_size(px(11.))
                    .line_height(px(14.))
                    .text_color(skin.text_45)
                    .child({
                        let status = self.timer.status_text(now);
                        if status.is_empty() {
                            " ".to_string()
                        } else {
                            status
                        }
                    }),
            );

        face.into_any_element()
    }

    fn render_controls(&self, skin: Skin, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(24.))
            .child(self.circle_button(
                "control-reset",
                40.0,
                "icons/reset.svg",
                18.0,
                skin,
                cx.listener(|this, _event, _window, cx| this.reset_timer(cx)),
            ))
            .child(self.circle_button(
                "control-toggle",
                56.0,
                if self.timer.is_running() {
                    "icons/pause.svg"
                } else {
                    "icons/play.svg"
                },
                24.0,
                skin,
                cx.listener(|this, _event, _window, cx| this.toggle_timer(cx)),
            ))
            .child(self.circle_button(
                "control-skip",
                40.0,
                "icons/skip.svg",
                18.0,
                skin,
                cx.listener(|this, _event, _window, cx| this.skip_phase(cx)),
            ))
    }

    fn circle_button(
        &self,
        id: &'static str,
        size: f32,
        icon_path: &'static str,
        icon_size: f32,
        skin: Skin,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .size(px(size))
            .rounded(px(size / 2.0))
            .flex()
            .items_center()
            .justify_center()
            .bg(skin.control_fill)
            .border_1()
            .border_color(transparent_black())
            .cursor_pointer()
            .hover(move |style| style.bg(skin.hover).border_color(skin.hover_border))
            .active(move |style| style.bg(skin.pressed))
            .child(icon(icon_path, icon_size, skin.text, 0.62))
            .on_click(on_click)
    }

    fn render_settings(&self, skin: Skin, cx: &mut Context<Self>) -> Div {
        let mut column = div()
            .flex_1()
            .flex()
            .flex_col()
            .px(px(20.))
            .pt(px(20.))
            .gap(px(6.));

        column = column.child(
            div()
                .id("settings-back")
                .h(px(36.))
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.))
                .cursor_pointer()
                .on_click(cx.listener(|this, _event, _window, cx| this.close_settings(cx)))
                .child(icon("icons/back.svg", 14.0, skin.text, 1.0))
                .child(
                    div()
                        .font_family(UI_FONT)
                        .text_size(px(14.))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(skin.text)
                        .child("Settings"),
                ),
        );

        let rows = [
            ("Focus duration", DurationField::Focus),
            ("Short break", DurationField::ShortBreak),
            ("Long break", DurationField::LongBreak),
            ("Long break every", DurationField::Interval),
        ];
        for (label, field) in rows {
            column = column.child(self.setting_row(
                label,
                self.render_stepper(skin, field, cx).into_any_element(),
                skin,
            ));
        }

        column = column.child(div().h(px(1.)).w_full().bg(skin.outline));

        let toggles = [
            ("Auto-advance", BehaviorField::AutoAdvance),
            ("Sound", BehaviorField::Sound),
            ("Return to timer when done", BehaviorField::RaiseOnComplete),
            ("Blur & transparency", BehaviorField::Blur),
            ("Motion", BehaviorField::Motion),
        ];
        for (label, field) in toggles {
            column = column.child(self.setting_row(
                label,
                self.render_toggle(skin, field, cx).into_any_element(),
                skin,
            ));
        }

        column = column.child(div().h(px(1.)).w_full().bg(skin.outline));
        column = column.child(self.setting_row(
            "Reset counters",
            self.render_reset_button(skin, cx).into_any_element(),
            skin,
        ));
        column
    }

    fn setting_row(&self, label: &'static str, control: AnyElement, skin: Skin) -> Div {
        div()
            .h(px(42.))
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .font_family(UI_FONT)
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(skin.text)
                    .child(label),
            )
            .child(control)
    }

    fn render_stepper(&self, skin: Skin, field: DurationField, cx: &mut Context<Self>) -> Div {
        let value = self.field_value(field);
        let (from, to) = field.range();
        let editing = self
            .editing
            .as_ref()
            .filter(|edit| edit.field == field)
            .map(|edit| edit.buffer.clone());

        let minus = self.step_button(
            match field {
                DurationField::Focus => "step-focus-minus",
                DurationField::ShortBreak => "step-short-minus",
                DurationField::LongBreak => "step-long-minus",
                DurationField::Interval => "step-interval-minus",
            },
            "icons/minus.svg",
            value > from,
            skin,
            cx.listener(move |this, _event, _window, cx| this.step_field(field, -1, cx)),
        );
        let plus = self.step_button(
            match field {
                DurationField::Focus => "step-focus-plus",
                DurationField::ShortBreak => "step-short-plus",
                DurationField::LongBreak => "step-long-plus",
                DurationField::Interval => "step-interval-plus",
            },
            "icons/plus.svg",
            value < to,
            skin,
            cx.listener(move |this, _event, _window, cx| this.step_field(field, 1, cx)),
        );

        let field_id = match field {
            DurationField::Focus => "value-focus",
            DurationField::ShortBreak => "value-short",
            DurationField::LongBreak => "value-long",
            DurationField::Interval => "value-interval",
        };

        let mut value_field = div()
            .id(field_id)
            .size(px(40.))
            .h(px(24.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_text()
            .on_mouse_down(MouseButton::Left, |_event, _window, cx| {
                cx.stop_propagation()
            })
            .on_click(
                cx.listener(move |this, _event, window, cx| this.begin_edit(field, window, cx)),
            );

        value_field = if let Some(buffer) = editing {
            value_field
                .bg(skin.control_fill)
                .border_1()
                .border_color(skin.hover_border)
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(14.))
                        .text_color(skin.text)
                        .child(buffer),
                )
        } else {
            value_field
                .bg(transparent_black())
                .hover(move |style| style.bg(skin.hover))
                .child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(14.))
                        .text_color(skin.text)
                        .child(value.to_string()),
                )
        };

        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .child(minus)
            .child(value_field)
            .child(plus)
    }

    fn step_button(
        &self,
        id: &'static str,
        icon_path: &'static str,
        enabled: bool,
        skin: Skin,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let button = div()
            .id(id)
            .size(px(24.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(skin.control_fill)
            .border_1()
            .border_color(transparent_black())
            .child(icon(icon_path, 12.0, skin.text, 0.62));

        if enabled {
            button
                .cursor_pointer()
                .hover(move |style| style.bg(skin.hover).border_color(skin.hover_border))
                .active(move |style| style.bg(skin.pressed))
                .on_click(on_click)
        } else {
            button.opacity(0.35)
        }
    }

    fn render_toggle(
        &self,
        skin: Skin,
        field: BehaviorField,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let checked = match field {
            BehaviorField::AutoAdvance => self.timer.settings().auto_advance,
            BehaviorField::Sound => self.timer.settings().sound,
            BehaviorField::RaiseOnComplete => self.timer.settings().raise_on_complete,
            BehaviorField::Blur => self.timer.settings().blur,
            BehaviorField::Motion => self.timer.settings().motion,
        };
        let knob_color = if checked {
            Hsla::from(rgb(0x2A2140))
        } else {
            skin.text
        };
        let id = match field {
            BehaviorField::AutoAdvance => "toggle-auto-advance",
            BehaviorField::Sound => "toggle-sound",
            BehaviorField::RaiseOnComplete => "toggle-raise",
            BehaviorField::Blur => "toggle-blur",
            BehaviorField::Motion => "toggle-motion",
        };

        div()
            .id(id)
            .relative()
            .size(px(36.))
            .h(px(20.))
            .rounded_full()
            .bg(if checked {
                skin.today_fill
            } else {
                skin.control_fill
            })
            .border_1()
            .border_color(if checked {
                transparent_black()
            } else {
                skin.outline
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _event, _window, cx| this.toggle_behavior(field, cx)))
            .child(
                div()
                    .absolute()
                    .top(px(3.))
                    .left(px(if checked { 19.0 } else { 3.0 }))
                    .size(px(14.))
                    .rounded_full()
                    .bg(knob_color),
            )
    }

    fn render_reset_button(&self, skin: Skin, cx: &mut Context<Self>) -> Stateful<Div> {
        let (label, color) = match self.reset {
            ResetState::Confirm(_) => ("Confirm?", Hsla::from(rgb(0xFF5F57))),
            ResetState::Cleared(_) => ("Cleared", skin.text),
            ResetState::Idle => ("Reset", skin.text),
        };

        div()
            .id("reset-counters")
            .h(px(26.))
            .px(px(12.))
            .rounded_full()
            .flex()
            .items_center()
            .gap(px(5.))
            .bg(skin.control_fill)
            .border_1()
            .border_color(transparent_black())
            .cursor_pointer()
            .hover(move |style| style.bg(skin.hover).border_color(skin.hover_border))
            .active(move |style| style.bg(skin.pressed))
            .on_click(cx.listener(|this, _event, _window, cx| this.activate_reset(cx)))
            .child(icon("icons/reset.svg", 11.0, color, 1.0))
            .child(
                div()
                    .font_family(UI_FONT)
                    .text_size(px(12.))
                    .text_color(color)
                    .child(label),
            )
    }
}

impl Render for PondFocus {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render(window, cx)
    }
}

fn icon(path: &'static str, size: f32, color: Hsla, opacity: f32) -> impl IntoElement {
    gpui::svg()
        .path(path)
        .size(px(size))
        .text_color(color)
        .opacity(opacity)
}

fn hsla(color: Color) -> Hsla {
    let (r, g, b) = color.rgb();
    let alpha = (color.a.clamp(0.0, 1.0) * 255.0).round() as u32;
    Hsla::from(gpui::rgba(
        ((r as u32) << 24) | ((g as u32) << 16) | ((b as u32) << 8) | alpha,
    ))
}

fn with_alpha(color: Hsla, alpha: f32) -> Hsla {
    Hsla { a: alpha, ..color }
}

/// Interpolates `t` across `(position, value)` stops, clamping to the ends.
fn piecewise(t: f32, stops: &[(f32, f32)]) -> f32 {
    let mut value = stops.first().map_or(0.0, |stop| stop.1);
    for window in stops.windows(2) {
        let (start, start_value) = window[0];
        let (end, end_value) = window[1];
        if t >= end {
            value = end_value;
        } else if t > start {
            let local = (t - start) / (end - start);
            return start_value + (end_value - start_value) * local;
        } else {
            break;
        }
    }
    value
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
