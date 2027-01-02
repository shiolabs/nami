//! One of a fixed list (time zones, languages, keyboard layouts), as a Mac's pop-up button: what's
//! chosen, and a press opens a menu of all of them under it, with a search field at its top.
//! Choosing emits `Chosen`. As an action ("Add App…"), the button keeps its words.

use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::prelude::*;
use gpui::{
    AnyWindowHandle, Context, Entity, EventEmitter, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render, ScrollStrategy, SharedString, UniformListScrollHandle, WeakEntity,
    Window, div, rgb, uniform_list,
};

use crate::icons::glyph;
use crate::input::TextInput;
use crate::look::{Press, Stop, px};
use crate::menu;
use crate::ui::color;

pub struct Chosen(pub String);

pub struct Picker {
    /// (value, label)
    options: Rc<Vec<(String, String)>>,
    pub value: String,
    /// The search field's words ("Search for a city").
    hint: String,
    /// An action's button: its words, whatever's chosen.
    action: Option<String>,
    id: SharedString,
}

impl EventEmitter<Chosen> for Picker {}

/// The menu's narrowest, and the rows it shows before it scrolls.
const MIN_WIDTH: f32 = 280.;
const SHOWN_ROWS: usize = 12;
const SEARCH: f32 = 30.;

fn new_id() -> SharedString {
    static N: AtomicU64 = AtomicU64::new(0);
    format!("picker-{}", N.fetch_add(1, Ordering::Relaxed)).into()
}

impl Picker {
    pub fn new(_: &mut Context<Self>, hint: &str, options: Vec<(String, String)>, value: &str) -> Self {
        Picker { options: Rc::new(options), value: value.to_string(), hint: hint.to_string(), action: None, id: new_id() }
    }

    /// A button that does something with what's chosen ("Add App…"), not a value it shows.
    pub fn action(cx: &mut Context<Self>, button: &str, hint: &str, options: Vec<(String, String)>) -> Self {
        Picker { action: Some(button.to_string()), ..Picker::new(cx, hint, options, "") }
    }

    /// Set from outside, e.g. when the file was put back.
    pub fn set(&mut self, value: &str, cx: &mut Context<Self>) {
        if self.value != value {
            self.value = value.to_string();
            cx.notify();
        }
    }

    /// What `value` is called in the list ("Copenhagen, Denmark" for Europe/Copenhagen).
    pub fn name_of(&self, value: &str) -> String {
        shown(&self.options, value)
    }

    fn choose(&mut self, value: String, cx: &mut Context<Self>) {
        if self.action.is_none() {
            self.set(&value, cx);
        }
        cx.emit(Chosen(value));
        cx.notify();
    }

    fn open(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.options.is_empty() {
            return;
        }
        let anchor = crate::ui::popup_at(&self.id, at);
        let width = (f32::from(anchor.size.width) / crate::look::scale()).max(MIN_WIDTH);
        let rows = self.options.len().clamp(1, SHOWN_ROWS);
        let height = menu::PADDING * 2. + SEARCH + 6. + rows as f32 * menu::row();
        let (picker, options, current, hint) = (cx.entity().downgrade(), self.options.clone(), if self.action.is_some() { String::new() } else { self.value.clone() }, self.hint.clone());
        let parent = window.window_handle();
        menu::opening(cx);
        let opened = cx.open_window(menu::popup_options(parent, anchor, menu::Place::Below, width, height), move |window, cx| {
            crate::menu_theme(window, cx);
            let search = cx.new(|cx| {
                let mut field = TextInput::new(cx, &hint, "", false);
                field.small = true;
                field
            });
            window.focus(&gpui::Focusable::focus_handle(search.read(cx), cx), cx);
            cx.new(|cx: &mut Context<Choices>| {
                cx.observe(&search, |this, _, cx| this.look(cx)).detach();
                let names = Rc::new(names(&options));
                let mut choices = Choices { picker, options, names, current, search, found: Vec::new(), lit: None, scroll: UniformListScrollHandle::new(), width, height };
                choices.look(cx);
                choices
            })
        });
        if let Ok(menu) = opened {
            menu::opened(AnyWindowHandle::from(menu), cx);
        }
    }
}

/// What the button says for `value`: its option's name, or the value if it's not one of them.
pub fn shown(options: &[(String, String)], value: &str) -> String {
    options.iter().find(|(v, _)| v == value).map_or_else(|| value.to_string(), |(_, l)| l.clone())
}

/// Each option's name in the menu, and its value too where another has the same name.
pub fn names(options: &[(String, String)]) -> Vec<(String, Option<String>)> {
    let mut count = std::collections::HashMap::<&str, usize>::new();
    for (_, l) in options {
        *count.entry(l.as_str()).or_default() += 1;
    }
    options.iter().map(|(v, l)| (l.clone(), (count[l.as_str()] > 1 && v != l).then(|| v.clone()))).collect()
}

/// The options that match what's typed, by their place in `options`: those whose name or value
/// starts with it first, then those with a word that does, then those that have it anywhere.
/// Nothing typed: all of them, in order.
pub fn found(options: &[(String, String)], typed: &str) -> Vec<usize> {
    let typed = typed.trim().to_lowercase();
    if typed.is_empty() {
        return (0..options.len()).collect();
    }
    let rank = |text: &str| -> Option<u8> {
        let text = text.to_lowercase().replace('_', " ");
        if text.starts_with(&typed) {
            Some(0)
        } else if text.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&typed)) || text.contains(&format!(" {typed}")) {
            Some(1)
        } else if text.contains(&typed) {
            Some(2)
        } else {
            None
        }
    };
    let mut hits: Vec<(u8, usize)> = options.iter().enumerate().filter_map(|(i, (v, l))| [rank(l), rank(v)].into_iter().flatten().min().map(|r| (r, i))).collect();
    hits.sort_by_key(|(r, _)| *r);
    hits.into_iter().map(|(_, i)| i).collect()
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // (For screenshots of it open, in a debug build: NAMI_OPEN_PICKER=language opens the one
        // whose search says so, once.)
        #[cfg(debug_assertions)]
        if let Ok(which) = std::env::var("NAMI_OPEN_PICKER") {
            static ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !which.is_empty() && self.hint.to_lowercase().contains(&which.to_lowercase()) && !ONCE.swap(true, Ordering::Relaxed) {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(4000)).await;
                    let _ = this.update_in(cx, |this, window, cx| this.open(Point::default(), window, cx));
                })
                .detach();
            }
        }
        let _ = window;
        let label = self.action.clone().unwrap_or_else(|| if self.value.is_empty() { "Choose…".to_string() } else { shown(&self.options, &self.value) });
        crate::ui::popup(self.id.clone(), label.clone())
            .role(if self.action.is_some() { gpui::Role::Button } else { gpui::Role::ComboBox })
            .aria_label(self.hint.clone())
            .aria_value(label)
            .stop(cx)
            // (A menu opens as the button goes down, as a Mac's; from the keys, as it's pressed.)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                this.open(e.position, window, cx);
            }))
            .on_click(cx.listener(|this, e: &gpui::ClickEvent, window, cx| {
                if e.is_keyboard() {
                    this.open(e.position(), window, cx);
                }
            }))
    }
}

/// The open menu: the search field, and the options that match it.
struct Choices {
    picker: WeakEntity<Picker>,
    options: Rc<Vec<(String, String)>>,
    names: Rc<Vec<(String, Option<String>)>>,
    current: String,
    search: Entity<TextInput>,
    found: Vec<usize>,
    /// Which of `found` is lit.
    lit: Option<usize>,
    scroll: UniformListScrollHandle,
    width: f32,
    height: f32,
}

impl Drop for Choices {
    fn drop(&mut self) {
        menu::closed();
    }
}

impl Choices {
    /// The list again, for what's typed: the chosen one lit while nothing is, else the first.
    fn look(&mut self, cx: &mut Context<Self>) {
        let typed = self.search.read(cx).content.to_string();
        self.found = found(&self.options, &typed);
        self.lit = if typed.trim().is_empty() { self.found.iter().position(|&i| self.options[i].0 == self.current).or(Some(0)) } else { Some(0) }.filter(|_| !self.found.is_empty());
        if let Some(at) = self.lit {
            self.scroll.scroll_to_item(at, if typed.trim().is_empty() { ScrollStrategy::Center } else { ScrollStrategy::Top });
        }
        cx.notify();
    }

    fn choose(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(value) = self.found.get(at).map(|&i| self.options[i].0.clone()) else { return };
        window.remove_window();
        let picker = self.picker.clone();
        cx.defer(move |cx| {
            let _ = picker.update(cx, |p, cx| p.choose(value, cx));
        });
    }

    fn light(&mut self, at: usize, cx: &mut Context<Self>) {
        if self.lit != Some(at) {
            self.lit = Some(at);
            self.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.found.len();
        let last = n.saturating_sub(1);
        let to = match e.keystroke.key.as_str() {
            "escape" if !e.is_held => {
                window.remove_window();
                cx.stop_propagation();
                return;
            }
            "enter" | "kp_enter" => {
                if let Some(at) = self.lit {
                    self.choose(at, window, cx);
                }
                cx.stop_propagation();
                return;
            }
            "down" => self.lit.map_or(0, |at| (at + 1).min(last)),
            "up" => self.lit.map_or(0, |at| at.saturating_sub(1)),
            "pagedown" => self.lit.map_or(0, |at| (at + SHOWN_ROWS - 1).min(last)),
            "pageup" => self.lit.map_or(0, |at| at.saturating_sub(SHOWN_ROWS - 1)),
            _ => return,
        };
        cx.stop_propagation();
        if n > 0 {
            self.light(to, cx);
        }
    }
}

impl Render for Choices {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let room = menu::SHADOW_ROOM;
        // Only the card takes the pointer, as a menu's.
        window.set_input_region(Some(&crate::look::rounded_region(gpui::Bounds::new(gpui::point(px(room), px(room)), gpui::size(px(self.width), px(self.height))), crate::look::shape::MENU)));
        let (found, names, options, current, lit) = (self.found.clone(), self.names.clone(), self.options.clone(), self.current.clone(), self.lit);
        let list = uniform_list(
            "choices",
            found.len(),
            cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                range
                    .map(|at| {
                        let i = found[at];
                        let (name, code) = &names[i];
                        let is_lit = lit == Some(at);
                        let ticked = !current.is_empty() && options[i].0 == current;
                        let colour = if is_lit { color::on_accent() } else { color::text() };
                        let quiet = if is_lit { color::on_accent() } else { color::muted() };
                        div()
                            .id(("choice", at))
                            .w_full()
                            .h(px(menu::row()))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .pl(px(6.))
                            .pr(px(10.))
                            .rounded(crate::look::round(menu::MENU_ROW_RADIUS))
                            .text_color(rgb(colour))
                            .cursor_pointer()
                            .press()
                            .role(gpui::Role::MenuItem)
                            .aria_label(name.clone())
                            .when(is_lit, |d| d.bg(rgb(color::accent_fill())))
                            .on_mouse_move(cx.listener(move |this: &mut Choices, _, _, cx| {
                                if this.lit != Some(at) {
                                    this.lit = Some(at);
                                    cx.notify();
                                }
                            }))
                            .on_click(cx.listener(move |this: &mut Choices, _, window, cx| this.choose(at, window, cx)))
                            .child(div().w(px(14.)).flex_none().when(ticked, |d| d.child(glyph("check", 14., colour))))
                            .child(div().flex_1().min_w_0().child(crate::tip::cut(name.clone())))
                            .when_some(code.clone(), |d, code| d.child(div().flex_none().max_w(px(140.)).truncate().text_size(px(crate::look::text::META)).text_color(rgb(quiet)).child(code)))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h_0();
        let empty = self.found.is_empty();
        div()
            .size_full()
            .p(px(room))
            .capture_key_down(cx.listener(Self::key))
            .child(
                menu::card()
                    .id("choices-menu")
                    .size_full()
                    .gap(px(6.))
                    .role(gpui::Role::Menu)
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(6.))
                            .h(px(SEARCH))
                            .px(px(8.))
                            .rounded(crate::look::round(menu::MENU_ROW_RADIUS))
                            .bg(color::steadied(color::push()))
                            .child(glyph("search", 14., color::muted()))
                            .child(div().flex_1().min_w_0().child(self.search.clone())),
                    )
                    .when(!empty, |d| d.child(list))
                    .when(empty, |d| d.child(div().flex_1().flex().items_center().justify_center().text_color(rgb(color::muted())).font_weight(FontWeight::NORMAL).child("No Results"))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect()
    }

    #[test]
    fn all_of_them_with_nothing_typed() {
        let o = options(&[("b", "Bravo"), ("a", "Alpha")]);
        assert_eq!(found(&o, ""), [0, 1]);
        assert_eq!(found(&o, "   "), [0, 1]);
    }

    #[test]
    fn what_starts_with_it_first_then_a_word_then_anywhere() {
        let o = options(&[("America/New_York", "New York, United States"), ("Europe/Oslo", "Oslo, Norway"), ("Asia/Yangon", "Yangon, Myanmar"), ("x", "Toyota")]);
        // "yo": Toyota has it inside, New York in a word, Yangon not at all.
        assert_eq!(found(&o, "yo"), [0, 3]);
        assert_eq!(found(&o, "york"), [0]);
        // Oslo starts with it; the rest have it inside, in their order.
        assert_eq!(found(&o, "o"), [1, 0, 2, 3]);
        // By the value too, and its underscores as spaces.
        assert_eq!(found(&o, "europe"), [1]);
        assert_eq!(found(&o, "new y"), [0]);
        assert_eq!(found(&o, "NORWAY"), [1]);
        assert!(found(&o, "zzz").is_empty());
    }

    #[test]
    fn starts_with_beats_a_word_beats_inside() {
        let o = options(&[("1", "Danish (Macintosh)"), ("2", "Macedonian"), ("3", "Kamacho")]);
        assert_eq!(found(&o, "mac"), [1, 0, 2]);
    }

    #[test]
    fn plain_names_and_a_code_only_where_two_share_a_name() {
        let o = options(&[("en_US.UTF-8", "English (United States)"), ("us", "English (US)"), ("us(intl)", "English (US)"), ("UTC", "UTC")]);
        let n = names(&o);
        assert_eq!(n[0], ("English (United States)".to_string(), None));
        assert_eq!(n[1], ("English (US)".to_string(), Some("us".to_string())));
        assert_eq!(n[2], ("English (US)".to_string(), Some("us(intl)".to_string())));
        assert_eq!(n[3], ("UTC".to_string(), None));
    }

    #[test]
    fn the_button_says_the_name_not_the_code() {
        let o = options(&[("en_US.UTF-8", "English (United States)"), ("us", "English (US)")]);
        assert_eq!(shown(&o, "en_US.UTF-8"), "English (United States)");
        assert_eq!(shown(&o, "us"), "English (US)");
        // One that isn't listed: as it is.
        assert_eq!(shown(&o, "tlh"), "tlh");
    }
}
