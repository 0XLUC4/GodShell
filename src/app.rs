//! The window: a custom title bar holding the tabs, and below it the terminal of the tab shown.

use std::time::Duration;

use gpui_kit::component::{Theme, ThemeMode, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::settings::{MIN_SIZE, Settings};
use crate::terminal::{History, TermFont, Terminal, TerminalEvent};
use crate::theme::{Dark, Palette, PreferredDark};

pub const TITLE_BAR_HEIGHT: f32 = 40.0;
const TAB_HEIGHT: f32 = 30.0;
/// Width of a window button, as Windows draws them.
const CONTROL_WIDTH: f32 = 46.0;
const CLOSE_RED: u32 = 0xc42b1c;
const MAX_FONT: f32 = 32.0;
const MIN_FONT: f32 = 9.0;
/// How often the F7 counter is redrawn; it runs far faster than it can be shown.
const COUNTER_TICK: Duration = Duration::from_millis(100);

/// The looping counter F7 latches, shown as TempleOS shows it.
struct GodCounter {
    _tick: Task<()>,
}

impl GodCounter {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let tick = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(COUNTER_TICK).await;
                let redrawn = this.update_in(cx, |_, window, cx| {
                    if window.is_window_active() {
                        cx.notify();
                    }
                });
                if redrawn.is_err() {
                    break;
                }
            }
        });
        Self { _tick: tick }
    }
}

impl Render for GodCounter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .flex_shrink_0()
            .mr_2()
            .gap_3()
            .font_family(cx.global::<TermFont>().family.clone())
            .text_xs()
            .text_color(Palette::of(cx).text_dim)
            .child(format!("Timer:{:06X}", crate::bible::timer()))
            .child(format!("Latch:{:06X}", crate::bible::latch()))
    }
}

pub struct GodShell {
    tabs: Vec<Entity<Terminal>>,
    active: usize,
    window_title: String,
    counter: Entity<GodCounter>,
    _subscriptions: Vec<Subscription>,
}

impl GodShell {
    pub fn new(settings: Settings, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.set_global(History(settings.history));
        let family = crate::terminal::pick_family(cx);
        cx.set_global(TermFont {
            family,
            size: settings.font_size,
        });
        apply_theme(settings.dark, window, cx);
        cx.set_global(PreferredDark(settings.dark));
        let this = cx.entity().downgrade();
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            let Some(this) = this.upgrade() else {
                return;
            };
            if this.update(cx, |app, cx| app.key(&event.keystroke, window, cx)) {
                cx.stop_propagation();
            }
        });
        let this = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = this.update(cx, |app, cx| app.save(window, cx));
            true
        });
        let mut app = Self {
            tabs: Vec::new(),
            active: 0,
            window_title: String::new(),
            counter: cx.new(|cx| GodCounter::new(window, cx)),
            _subscriptions: vec![keys],
        };
        app.open_tab(window, cx);
        app
    }

    fn open_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A new tab starts where the current one is.
        let cwd = self
            .tabs
            .get(self.active)
            .map(|tab| tab.read(cx).state.cwd.clone());
        let tab = cx.new(|cx| Terminal::new(cwd, cx));
        let events = cx.subscribe_in(&tab, window, |this, tab, event, window, cx| match event {
            TerminalEvent::Changed => cx.notify(),
            TerminalEvent::Exit => {
                if let Some(index) = this.tabs.iter().position(|open| open == tab) {
                    this.close_tab(index, window, cx);
                }
            }
        });
        self._subscriptions.push(events);
        self.tabs.push(tab);
        self.show(self.tabs.len() - 1, window, cx);
    }

    /// Close a tab, and the window with the last one. Dropping a tab stops what it runs.
    fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.tabs.len() {
            return;
        }
        if self.tabs.len() == 1 {
            self.save(window, cx);
            window.remove_window();
            return;
        }
        self.tabs.remove(index);
        let active = if self.active > index || self.active >= self.tabs.len() {
            self.active.saturating_sub(1)
        } else {
            self.active
        };
        self.show(active, window, cx);
    }

    fn show(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.active = index.min(self.tabs.len().saturating_sub(1));
        if let Some(tab) = self.tabs.get(self.active) {
            tab.update(cx, |tab, cx| tab.focus(window, cx));
        }
        cx.notify();
    }

    /// Shortcuts of the window, then the keys of the tab shown.
    fn key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let mods = key.modifiers;
        let ctrl = mods.control && !mods.alt && !mods.platform;
        let full_screen = self.tabs.get(self.active)
            .is_some_and(|tab| tab.read(cx).program_uses_alternate_screen());
        let count = self.tabs.len().max(1);
        match key.key.as_str() {
            "t" if ctrl && (mods.shift || !full_screen) => self.open_tab(window, cx),
            "w" if ctrl && (mods.shift || !full_screen) => self.close_tab(self.active, window, cx),
            "tab" if ctrl && mods.shift => self.show((self.active + count - 1) % count, window, cx),
            "tab" if ctrl => self.show((self.active + 1) % count, window, cx),
            "=" | "+" if ctrl => self.zoom(1.0, cx),
            "-" if ctrl => self.zoom(-1.0, cx),
            "0" if ctrl => self.zoom(0.0, cx),
            digit if ctrl && !mods.shift && matches!(digit, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9") => {
                // Ctrl+1…8 picks a tab, Ctrl+9 the last one.
                let wanted = digit.parse::<usize>().unwrap_or(1);
                let index = if wanted == 9 { count - 1 } else { wanted - 1 };
                if index < self.tabs.len() {
                    self.show(index, window, cx);
                }
            }
            _ => {
                let Some(tab) = self.tabs.get(self.active).cloned() else {
                    return false;
                };
                return tab.update(cx, |tab, cx| tab.key(key, cx));
            }
        }
        true
    }

    /// Bigger or smaller text; `0` goes back to the usual size.
    fn zoom(&mut self, step: f32, cx: &mut Context<Self>) {
        let font = cx.global_mut::<TermFont>();
        font.size = if step == 0.0 {
            Settings::default().font_size
        } else {
            (font.size + step).clamp(MIN_FONT, MAX_FONT)
        };
        for tab in &self.tabs {
            tab.update(cx, |_, cx| cx.notify());
        }
    }

    fn toggle_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dark = !cx.global::<Dark>().0;
        cx.set_global(PreferredDark(dark));
        apply_theme(dark, window, cx);
        for tab in &self.tabs {
            tab.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    fn save(&self, window: &Window, cx: &App) {
        let (size, maximized) = match window.window_bounds() {
            WindowBounds::Windowed(bounds) => (bounds.size, false),
            WindowBounds::Maximized(bounds) => (bounds.size, true),
            WindowBounds::Fullscreen(bounds) => (bounds.size, false),
        };
        let size = (f32::from(size.width), f32::from(size.height));
        let usable = size.0 >= MIN_SIZE.0 && size.1 >= MIN_SIZE.1;
        Settings {
            dark: cx
                .try_global::<PreferredDark>()
                .map_or_else(|| cx.global::<Dark>().0, |preferred| preferred.0),
            font_size: cx.global::<TermFont>().size,
            history: cx.global::<History>().0.clone(),
            size: usable.then_some(size),
            maximized,
        }
        .save();
    }

    fn render_tab(&self, index: usize, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let tab = self.tabs[index].read(cx);
        let active = index == self.active;
        let group: SharedString = format!("tab-{index}").into();
        let status = if tab.is_running() {
            icon("godshell/loader-circle.svg", 14.0, p.accent)
                .with_animation(
                    ("spin", index),
                    Animation::new(Duration::from_secs(1)).repeat(),
                    |svg, delta| svg.with_transformation(Transformation::rotate(percentage(delta))),
                )
                .into_any_element()
        } else {
            icon(
                "godshell/terminal.svg",
                14.0,
                if active { p.text } else { p.text_dim },
            )
            .into_any_element()
        };
        h_flex()
            .id(("tab", index))
            .group(group.clone())
            .flex_shrink(1.0)
            .min_w(px(96.0))
            .max_w(px(220.0))
            .h(px(TAB_HEIGHT))
            .pl_3()
            .pr_1()
            .gap_2()
            .rounded_lg()
            .border_1()
            .text_sm()
            .map(|this| {
                if active {
                    this.bg(p.selected)
                        .border_color(p.border)
                        .text_color(p.text)
                        .shadow_xs()
                } else {
                    this.border_color(transparent_black())
                        .text_color(p.text_dim)
                        .hover(|style| style.bg(p.hover).text_color(p.text))
                }
            })
            .on_click(cx.listener(move |this, _, window, cx| this.show(index, window, cx)))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.close_tab(index, window, cx)),
            )
            .child(status)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(tab.title()),
            )
            .child(
                div()
                    .id(("close-tab", index))
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .size(px(20.0))
                    .rounded_md()
                    .when(!active, |this| {
                        this.opacity(0.0)
                            .group_hover(group, |style| style.opacity(1.0))
                    })
                    .hover(|style| style.bg(p.hover))
                    .tooltip(tooltip("Close tab  Ctrl+Shift+W"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.close_tab(index, window, cx);
                    }))
                    .child(icon("godshell/x.svg", 12.0, p.text_dim)),
            )
            .into_any_element()
    }

    fn render_title_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let dark = cx.global::<Dark>().0;
        let tabs: Vec<_> = (0..self.tabs.len())
            .map(|index| self.render_tab(index, &p, cx))
            .collect();
        h_flex()
            .id("title-bar")
            .flex_shrink_0()
            .h(px(TITLE_BAR_HEIGHT))
            .w_full()
            .bg(p.bar)
            .border_b_1()
            .border_color(p.border)
            .when(cfg!(target_os = "macos"), |this| this.pl(px(78.0)))
            .child(
                div()
                    .flex_shrink_0()
                    .pl(px(12.0))
                    .pr(px(10.0))
                    .child(img("godshell/logo.png").size(px(20.0)).rounded(px(5.0))),
            )
            .child(h_flex().min_w_0().gap_1().children(tabs))
            .child(
                bar_button("new-tab", "godshell/plus.svg", &p)
                    .ml_1()
                    .tooltip(tooltip("New tab  Ctrl+Shift+T"))
                    .on_click(cx.listener(|this, _, window, cx| this.open_tab(window, cx))),
            )
            .child(drag_area())
            .child(self.counter.clone())
            .child(
                bar_button(
                    "theme",
                    if dark {
                        "godshell/sun.svg"
                    } else {
                        "godshell/moon.svg"
                    },
                    &p,
                )
                .mr_1()
                .tooltip(tooltip(if dark { "Light mode" } else { "Dark mode" }))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_theme(window, cx))),
            )
            .child(window_controls(window, &p))
    }
}

impl Render for GodShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        if let Some(tab) = self.tabs.get(self.active) {
            let title = format!("{} - {}", tab.read(cx).title(), crate::APP_NAME);
            if title != self.window_title {
                window.set_window_title(&title);
                self.window_title = title;
            }
        }
        v_flex()
            .size_full()
            .bg(p.bg)
            .text_color(p.text)
            .child(self.render_title_bar(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .children(self.tabs.get(self.active).cloned()),
            )
    }
}

pub(crate) fn apply_theme(dark: bool, window: &mut Window, cx: &mut App) {
    cx.set_global(Dark(dark));
    let mode = if dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    Theme::change(mode, Some(window), cx);
}

pub fn icon(path: &'static str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(path)
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}

fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx)
}

fn bar_button(id: &'static str, glyph: &'static str, p: &Palette) -> Stateful<Div> {
    let hover = p.hover;
    div()
        .id(id)
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(px(28.0))
        .rounded_md()
        .hover(move |style| style.bg(hover))
        .child(icon(glyph, 16.0, p.text_dim))
}

/// The empty part of the title bar: it moves the window, a double click maximizes it.
fn drag_area() -> impl IntoElement {
    div()
        .id("drag")
        .flex_1()
        .h_full()
        .min_w(px(24.0))
        .window_control_area(WindowControlArea::Drag)
        // Windows moves the window itself, from the area above.
        .when(!cfg!(windows), |this| {
            this.on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                .on_click(|event, window, _| {
                    if event.click_count() == 2 {
                        window.zoom_window();
                    }
                })
        })
}

/// Minimize, maximize and close, drawn as Windows draws them. macOS keeps its own.
fn window_controls(window: &Window, p: &Palette) -> impl IntoElement {
    if cfg!(target_os = "macos") {
        return h_flex();
    }
    let maximize = if window.is_maximized() {
        "godshell/copy.svg"
    } else {
        "godshell/square.svg"
    };
    let control = |id: &'static str, glyph: &'static str, size: f32, area: WindowControlArea| {
        let (hover, hover_text) = if area == WindowControlArea::Close {
            (Hsla::from(rgb(CLOSE_RED)), gpui_kit::white())
        } else {
            (p.hover, p.text)
        };
        div()
            .id(id)
            .group(id)
            .flex()
            .items_center()
            .justify_center()
            .w(px(CONTROL_WIDTH))
            .h_full()
            .hover(move |style| style.bg(hover))
            .window_control_area(area)
            .child(
                icon(glyph, size, p.text_dim)
                    .group_hover(id, move |style| style.text_color(hover_text)),
            )
            .when(!cfg!(windows), |this| {
                this.on_click(move |_, window, _| match area {
                    WindowControlArea::Min => window.minimize_window(),
                    WindowControlArea::Max => window.zoom_window(),
                    _ => window.remove_window(),
                })
            })
    };
    h_flex()
        .h_full()
        .child(control("minimize", "godshell/minus.svg", 14.0, WindowControlArea::Min))
        .child(control("maximize", maximize, 11.0, WindowControlArea::Max))
        .child(control("close", "godshell/x.svg", 15.0, WindowControlArea::Close))
}
