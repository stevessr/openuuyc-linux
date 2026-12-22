//! Full-featured in-process terminal emulator for Linux local terminal sessions.
//!
//! Backed by `alacritty_terminal` + `vte::ansi::Processor` and rendered on a
//! strict GPUI cell grid (`canvas`), attached directly to
//! `crate::features::host::terminal::shared()` as a `Consumer::Local`.
//!
//! Capabilities:
//! - Full ANSI/VT/xterm/256-color/TrueColor + DA1/DA2/DSR/OSC 10-12/XTWINOPS
//!   replies written back to the PTY (eliminates fish 10s DA1 timeout & enables
//!   automatic dark-theme detection for fish/starship/nvim).
//! - Auto-detected Nerd Font Mono + CJK monospace fallback with per-cell grid
//!   placement so Starship / Powerline / wide CJK glyphs align cleanly.
//! - Automatic container-fit `cols × rows` resize (`SIGWINCH` synced to PTY)
//!   plus `Ctrl+=` / `Ctrl+-` / `Ctrl+0` font zoom.
//! - Native IME (`EntityInputHandler`) with cursor-anchored candidate bounds.
//! - Mouse drag/double-click/triple-click selection, middle-click & bracketed
//!   paste, OSC 52 copy, OSC 8 Ctrl+Click hyperlinks, SGR 1006 TUI mouse
//!   reporting (Shift bypasses for local selection), and alternate-screen wheel
//!   scrolling.
use super::*;
use crate::features::host::terminal;
use alacritty_terminal::Term;
use alacritty_terminal::event::{Event as TermEvent, EventListener, WindowSize};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point as GridPoint, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::Flags as CellFlags;
use alacritty_terminal::term::{
    Config as TermConfig, Osc52, TermMode, point_to_viewport, viewport_to_point,
};
use alacritty_terminal::vte::ansi::{
    Color as AnsiColor, CursorShape, NamedColor, Processor as AnsiProcessor, Rgb as AnsiRgb,
};
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const DEFAULT_COLS: usize = 96;
const DEFAULT_ROWS: usize = 24;
const SCROLLBACK_LIMIT: usize = 5000;
const PUMP_BUDGET: usize = 64 * 1024;
const DEFAULT_FONT_SIZE: f32 = 13.5;
const MIN_FONT_SIZE: f32 = 10.0;
const MAX_FONT_SIZE: f32 = 24.0;
const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 10.0;

// Dark Material-friendly terminal color scheme
const TERM_BG_RGB: (u8, u8, u8) = (0x11, 0x13, 0x18);
const TERM_FG_RGB: (u8, u8, u8) = (0xe6, 0xe8, 0xee);
const TERM_CURSOR_RGB: (u8, u8, u8) = (0x8a, 0xb4, 0xf8);

const ANSI16: [(u8, u8, u8); 16] = [
    (0x1e, 0x22, 0x2a), // 0 black
    (0xf2, 0x8b, 0x82), // 1 red
    (0x81, 0xc9, 0x95), // 2 green
    (0xfd, 0xd6, 0x63), // 3 yellow
    (0x8a, 0xb4, 0xf8), // 4 blue
    (0xd7, 0xae, 0xfb), // 5 magenta
    (0x78, 0xd9, 0xec), // 6 cyan
    (0xdc, 0xe1, 0xe9), // 7 white
    (0x5f, 0x66, 0x73), // 8 bright black
    (0xf6, 0xae, 0xa9), // 9 bright red
    (0xa8, 0xda, 0xb5), // 10 bright green
    (0xfe, 0xe3, 0x91), // 11 bright yellow
    (0xae, 0xcb, 0xfa), // 12 bright blue
    (0xe9, 0xd2, 0xfd), // 13 bright magenta
    (0xa1, 0xe4, 0xf2), // 14 bright cyan
    (0xf8, 0xfa, 0xfd), // 15 bright white
];

#[derive(Clone)]
struct TermEventQueue(Arc<Mutex<Vec<TermEvent>>>);

impl TermEventQueue {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Vec::new())))
    }

    fn drain(&self) -> Vec<TermEvent> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *guard)
    }
}

impl EventListener for TermEventQueue {
    fn send_event(&self, event: TermEvent) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).push(event);
    }
}

#[derive(Clone, Copy)]
struct SimpleSize {
    cols: usize,
    rows: usize,
}

impl Dimensions for SimpleSize {
    fn total_lines(&self) -> usize {
        self.rows
    }

    fn screen_lines(&self) -> usize {
        self.rows
    }

    fn columns(&self) -> usize {
        self.cols
    }
}

#[derive(Clone)]
struct FontMetrics {
    family: SharedString,
    fallbacks: Option<FontFallbacks>,
    font_size: f32,
    cell_width: f32,
    cell_height: f32,
}

#[derive(Clone, Copy, Default)]
struct LayoutSnapshot {
    bounds: Bounds<Pixels>,
    cell_width: f32,
    cell_height: f32,
}

pub(super) struct EmbeddedTerminal {
    handle: u32,
    name: String,
    osc_title: Option<String>,
    consumer: u64,
    cols: usize,
    rows: usize,
    tall_mode: bool,
    font_size: f32,
    metrics: Option<FontMetrics>,
    layout: Rc<RefCell<LayoutSnapshot>>,
    term: Term<TermEventQueue>,
    processor: AnsiProcessor,
    events: TermEventQueue,
    exited: bool,
    error: Option<String>,
    marked_text: Option<String>,
    selecting: bool,
    last_mouse_cell: Option<(usize, usize)>,
    focus_handle: FocusHandle,
    _focus_sub: Subscription,
    _blur_sub: Subscription,
    _pump_task: Task<()>,
}

impl EmbeddedTerminal {
    pub(super) fn attach(handle: u32, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let consumer = terminal::next_local_consumer();
        let events = TermEventQueue::new();
        let config = TermConfig {
            scrolling_history: SCROLLBACK_LIMIT,
            kitty_keyboard: false,
            osc52: Osc52::OnlyCopy,
            ..TermConfig::default()
        };
        let size = SimpleSize {
            cols: DEFAULT_COLS,
            rows: DEFAULT_ROWS,
        };
        let mut term = Term::new(config, &size, events.clone());
        let mut processor = AnsiProcessor::new();
        let focus_handle = cx.focus_handle();

        let (name, exited, error) = {
            let shared = terminal::shared();
            let mut table = shared.lock().unwrap_or_else(|e| e.into_inner());
            match table.attach_local(handle, consumer, DEFAULT_COLS as u16, DEFAULT_ROWS as u16) {
                Ok((name, replay)) => {
                    if !replay.is_empty() {
                        processor.advance(&mut term, &replay);
                    }
                    (name, false, None)
                }
                Err(err) => (
                    format!("shell-{handle}"),
                    true,
                    Some(format!("接入失败：{err:?}")),
                ),
            }
        };

        // Drain any replies generated during replay
        let init_events = events.drain();
        for ev in init_events {
            if let TermEvent::PtyWrite(text) = ev {
                let shared = terminal::shared();
                let mut table = shared.lock().unwrap_or_else(|e| e.into_inner());
                let _ = table.write_local(handle, text.as_bytes());
            }
        }

        window.focus(&focus_handle, cx);

        let focus_sub = cx.on_focus(&focus_handle, window, |this, _, cx| {
            if this.term.mode().contains(TermMode::FOCUS_IN_OUT) {
                this.send_bytes(b"\x1b[I", cx);
            }
            cx.notify();
        });
        let blur_sub = cx.on_blur(&focus_handle, window, |this, _, cx| {
            this.marked_text = None;
            if this.term.mode().contains(TermMode::FOCUS_IN_OUT) {
                this.send_bytes(b"\x1b[O", cx);
            }
            cx.notify();
        });

        let pump_task = cx.spawn(async move |weak, cx| {
            let mut poll_ms = 12u64;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(poll_ms))
                    .await;
                let output = {
                    let shared = terminal::shared();
                    let mut table = shared.lock().unwrap_or_else(|e| e.into_inner());
                    table.pump_local(consumer, PUMP_BUDGET)
                };
                if let Some(ref out) = output
                    && out.data.is_empty()
                    && !out.exited
                {
                    poll_ms = (poll_ms + 8).min(60);
                    continue;
                }
                poll_ms = 12;
                let keep_going = cx.update(|cx| {
                    weak.update(cx, |this, cx| match output {
                        Some(out) => {
                            let mut changed = false;
                            if !out.data.is_empty() {
                                this.processor.advance(&mut this.term, &out.data);
                                this.process_term_events(cx);
                                changed = true;
                            }
                            if out.exited && !this.exited {
                                this.exited = true;
                                changed = true;
                            }
                            if changed {
                                cx.notify();
                            }
                            !this.exited
                        }
                        None => {
                            if !this.exited {
                                this.exited = true;
                                cx.notify();
                            }
                            false
                        }
                    })
                    .unwrap_or(false)
                });
                if !keep_going {
                    break;
                }
            }
        });

        Self {
            handle,
            name,
            osc_title: None,
            consumer,
            cols: DEFAULT_COLS,
            rows: DEFAULT_ROWS,
            tall_mode: false,
            font_size: DEFAULT_FONT_SIZE,
            metrics: None,
            layout: Rc::new(RefCell::new(LayoutSnapshot::default())),
            term,
            processor,
            events,
            exited,
            error,
            marked_text: None,
            selecting: false,
            last_mouse_cell: None,
            focus_handle,
            _focus_sub: focus_sub,
            _blur_sub: blur_sub,
            _pump_task: pump_task,
        }
    }

    pub(super) fn handle(&self) -> u32 {
        self.handle
    }

    pub(super) fn exited(&self) -> bool {
        self.exited
    }

    pub(super) fn focus_handle(&self) -> FocusHandle {
        self.focus_handle.clone()
    }

    fn ensure_metrics(&mut self, window: &Window) -> FontMetrics {
        if let Some(m) = &self.metrics
            && (m.font_size - self.font_size).abs() < 0.05
        {
            return m.clone();
        }
        let metrics = resolve_font_metrics(window, self.font_size);
        self.metrics = Some(metrics.clone());
        metrics
    }

    fn process_term_events(&mut self, cx: &mut Context<Self>) {
        let mut pty_replies: Vec<Vec<u8>> = Vec::new();
        for ev in self.events.drain() {
            match ev {
                TermEvent::PtyWrite(text) => {
                    pty_replies.push(text.into_bytes());
                }
                TermEvent::ColorRequest(index, formatter) => {
                    let (r, g, b) = palette_rgb(index);
                    let reply = formatter(AnsiRgb { r, g, b });
                    pty_replies.push(reply.into_bytes());
                }
                TermEvent::TextAreaSizeRequest(formatter) => {
                    let snap = *self.layout.borrow();
                    let cw = snap.cell_width.max(7.0).round() as u16;
                    let ch = snap.cell_height.max(14.0).round() as u16;
                    let reply = formatter(WindowSize {
                        num_lines: self.rows as u16,
                        num_cols: self.cols as u16,
                        cell_width: cw,
                        cell_height: ch,
                    });
                    pty_replies.push(reply.into_bytes());
                }
                TermEvent::Title(title) => {
                    let trimmed = title.trim();
                    self.osc_title = (!trimmed.is_empty()).then(|| trimmed.to_owned());
                }
                TermEvent::ResetTitle => {
                    self.osc_title = None;
                }
                TermEvent::ClipboardStore(_, text) => {
                    if !text.is_empty() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                }
                TermEvent::Bell
                | TermEvent::Wakeup
                | TermEvent::MouseCursorDirty
                | TermEvent::CursorBlinkingChange
                | TermEvent::ClipboardLoad(_, _)
                | TermEvent::Exit
                | TermEvent::ChildExit(_) => {}
            }
        }
        if !pty_replies.is_empty() && !self.exited {
            let shared = terminal::shared();
            let mut table = shared.lock().unwrap_or_else(|e| e.into_inner());
            for reply in pty_replies {
                let _ = table.write_local(self.handle, &reply);
            }
        }
    }

    fn resize_grid(&mut self, cols: usize, rows: usize, cx: &mut Context<Self>) {
        let cols = cols.clamp(32, 240);
        let rows = rows.clamp(10, 80);
        if self.cols == cols && self.rows == rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.term.resize(SimpleSize { cols, rows });
        let shared = terminal::shared();
        let mut table = shared.lock().unwrap_or_else(|e| e.into_inner());
        let _ = table.resize_local(self.handle, cols as u16, rows as u16);
        cx.notify();
    }

    fn adjust_font_size(&mut self, delta: f32, cx: &mut Context<Self>) {
        let next = (self.font_size + delta).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        if (next - self.font_size).abs() > 0.05 {
            self.font_size = next;
            self.metrics = None;
            cx.notify();
        }
    }

    fn reset_font_size(&mut self, cx: &mut Context<Self>) {
        if (self.font_size - DEFAULT_FONT_SIZE).abs() > 0.05 {
            self.font_size = DEFAULT_FONT_SIZE;
            self.metrics = None;
            cx.notify();
        }
    }

    fn send_bytes(&mut self, data: &[u8], cx: &mut Context<Self>) {
        if self.exited || data.is_empty() {
            return;
        }
        if self.term.grid().display_offset() != 0 {
            self.term.scroll_display(Scroll::Bottom);
            cx.notify();
        }
        if self.term.selection.is_some() {
            self.term.selection = None;
            cx.notify();
        }
        let shared = terminal::shared();
        let mut table = shared.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(err) = table.write_local(self.handle, data) {
            self.error = Some(format!("写入失败：{err:?}"));
            cx.notify();
        }
    }

    fn paste_text(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() || self.exited {
            return;
        }
        let normalized = text.replace("\r\n", "\r").replace('\n', "\r");
        if self.term.mode().contains(TermMode::BRACKETED_PASTE) {
            let mut payload = Vec::with_capacity(normalized.len() + 12);
            payload.extend_from_slice(b"\x1b[200~");
            payload.extend_from_slice(normalized.as_bytes());
            payload.extend_from_slice(b"\x1b[201~");
            self.send_bytes(&payload, cx);
        } else {
            self.send_bytes(normalized.as_bytes(), cx);
        }
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let Some(text) = item.text() else {
            return;
        };
        self.paste_text(&text, cx);
    }

    fn copy_selection_or_screen(&self, cx: &mut Context<Self>) {
        if let Some(selected) = self.term.selection_to_string()
            && !selected.is_empty()
        {
            cx.write_to_clipboard(ClipboardItem::new_string(selected));
            return;
        }
        let start = GridPoint::new(Line(0), Column(0));
        let end = GridPoint::new(
            Line(self.rows.saturating_sub(1) as i32),
            Column(self.cols.saturating_sub(1)),
        );
        let text = self.term.bounds_to_string(start, end);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn pixel_to_cell(&self, pos: Point<Pixels>) -> Option<(usize, usize, Side)> {
        let snap = *self.layout.borrow();
        if snap.cell_width <= 0.5 || snap.cell_height <= 0.5 {
            return None;
        }
        let rel_x = (f32::from(pos.x - snap.bounds.origin.x) - PAD_X).max(0.0);
        let rel_y = (f32::from(pos.y - snap.bounds.origin.y) - PAD_Y).max(0.0);
        let col_f = rel_x / snap.cell_width;
        let col = (col_f.floor() as usize).min(self.cols.saturating_sub(1));
        let row = ((rel_y / snap.cell_height).floor() as usize).min(self.rows.saturating_sub(1));
        let side = if col_f.fract() < 0.5 {
            Side::Left
        } else {
            Side::Right
        };
        Some((row, col, side))
    }

    fn send_mouse_report(
        &mut self,
        button_code: u8,
        row: usize,
        col: usize,
        pressed: bool,
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let mut cb = button_code;
        if modifiers.shift {
            cb |= 4;
        }
        if modifiers.alt {
            cb |= 8;
        }
        if modifiers.control {
            cb |= 16;
        }
        let mode = *self.term.mode();
        if mode.contains(TermMode::SGR_MOUSE) {
            let suffix = if pressed { 'M' } else { 'm' };
            let seq = format!("\x1b[<{cb};{};{}{suffix}", col + 1, row + 1);
            self.send_bytes(seq.as_bytes(), cx);
        } else if pressed || button_code == 3 {
            let x = (col + 1).min(223) as u8 + 32;
            let y = (row + 1).min(223) as u8 + 32;
            let code = if pressed { cb } else { 3 } + 32;
            self.send_bytes(&[0x1b, b'[', b'M', code, x, y], cx);
        }
    }

    fn handle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let Some((row, col, side)) = self.pixel_to_cell(event.position) else {
            cx.notify();
            return;
        };

        // Ctrl+Click opens OSC 8 hyperlink if present on the clicked cell
        if event.button == MouseButton::Left && event.modifiers.control {
            let gp = viewport_to_point(
                self.term.grid().display_offset(),
                GridPoint::new(row, Column(col)),
            );
            if let Some(link) = self.term.grid()[gp].hyperlink() {
                let uri = link.uri().to_owned();
                if uri.starts_with("http://") || uri.starts_with("https://") {
                    cx.open_url(&uri);
                    cx.stop_propagation();
                    return;
                }
            }
        }

        // Mouse reporting for TUI apps (nvim/htop/tmux); hold Shift to bypass & select
        let mode = *self.term.mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !event.modifiers.shift {
            let btn = match event.button {
                MouseButton::Left => Some(0),
                MouseButton::Middle => Some(1),
                MouseButton::Right => Some(2),
                _ => None,
            };
            if let Some(code) = btn {
                self.last_mouse_cell = Some((row, col));
                self.send_mouse_report(code, row, col, true, event.modifiers, cx);
                cx.stop_propagation();
                return;
            }
        }

        match event.button {
            MouseButton::Left => {
                let gp = viewport_to_point(
                    self.term.grid().display_offset(),
                    GridPoint::new(row, Column(col)),
                );
                let sel_ty = match event.click_count % 4 {
                    2 => SelectionType::Semantic,
                    3 => SelectionType::Lines,
                    _ if event.modifiers.alt => SelectionType::Block,
                    _ => SelectionType::Simple,
                };
                self.term.selection = Some(Selection::new(sel_ty, gp, side));
                self.selecting = true;
                cx.notify();
            }
            MouseButton::Middle => {
                self.paste_clipboard(cx);
                cx.stop_propagation();
            }
            MouseButton::Right => {
                if self.term.selection.is_some() {
                    self.copy_selection_or_screen(cx);
                    self.term.selection = None;
                    cx.notify();
                } else {
                    self.paste_clipboard(cx);
                }
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn handle_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((row, col, side)) = self.pixel_to_cell(event.position) else {
            return;
        };

        let mode = *self.term.mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !event.modifiers.shift {
            let report_drag = mode.contains(TermMode::MOUSE_DRAG) && event.pressed_button.is_some();
            let report_all = mode.contains(TermMode::MOUSE_MOTION);
            if (report_drag || report_all) && self.last_mouse_cell != Some((row, col)) {
                self.last_mouse_cell = Some((row, col));
                let base = match event.pressed_button {
                    Some(MouseButton::Left) => 32,
                    Some(MouseButton::Middle) => 33,
                    Some(MouseButton::Right) => 34,
                    _ => 35,
                };
                self.send_mouse_report(base, row, col, true, event.modifiers, cx);
            }
            return;
        }

        if self.selecting && event.pressed_button == Some(MouseButton::Left) {
            let gp = viewport_to_point(
                self.term.grid().display_offset(),
                GridPoint::new(row, Column(col)),
            );
            if let Some(sel) = self.term.selection.as_mut() {
                sel.update(gp, side);
                cx.notify();
            }
        }
    }

    fn handle_mouse_up(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        let mode = *self.term.mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !event.modifiers.shift {
            if let Some((row, col, _)) = self.pixel_to_cell(event.position) {
                let btn = match event.button {
                    MouseButton::Left => Some(0),
                    MouseButton::Middle => Some(1),
                    MouseButton::Right => Some(2),
                    _ => None,
                };
                if let Some(code) = btn {
                    self.send_mouse_report(code, row, col, false, event.modifiers, cx);
                }
            }
            self.last_mouse_cell = None;
            return;
        }

        if self.selecting && event.button == MouseButton::Left {
            self.selecting = false;
            if self
                .term
                .selection
                .as_ref()
                .is_some_and(|sel| sel.is_empty())
            {
                self.term.selection = None;
            }
            cx.notify();
        }
    }

    fn handle_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        if self.exited {
            return;
        }
        let ks = &event.keystroke;
        let mods = ks.modifiers;

        // Local shortcuts: Copy / Paste / Font zoom / Scrollback paging
        if mods.control && mods.shift {
            match ks.key.as_str() {
                "c" | "C" => {
                    self.copy_selection_or_screen(cx);
                    cx.stop_propagation();
                    return;
                }
                "v" | "V" => {
                    self.paste_clipboard(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        if mods.control && !mods.alt && !mods.platform {
            match ks.key.as_str() {
                "=" | "+" => {
                    self.adjust_font_size(1.0, cx);
                    cx.stop_propagation();
                    return;
                }
                "-" | "_" => {
                    self.adjust_font_size(-1.0, cx);
                    cx.stop_propagation();
                    return;
                }
                "0" => {
                    self.reset_font_size(cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        if mods.shift && !mods.control && !mods.alt {
            match ks.key.as_str() {
                "insert" => {
                    self.paste_clipboard(cx);
                    cx.stop_propagation();
                    return;
                }
                "pageup" => {
                    self.term.scroll_display(Scroll::PageUp);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "pagedown" => {
                    self.term.scroll_display(Scroll::PageDown);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }

        // Encode special keys, Ctrl combos, and Alt combos directly; let plain
        // printable characters flow through `EntityInputHandler::replace_text_in_range`
        // so both ASCII and Wayland/X11 IME input work without duplication.
        let mode = *self.term.mode();
        if let Some(bytes) = encode_special_or_modified_key(ks, mode) {
            self.marked_text = None;
            self.send_bytes(&bytes, cx);
            cx.stop_propagation();
        }
    }

    fn handle_scroll(&mut self, event: &ScrollEvent, cx: &mut Context<Self>) {
        let lines = match event.delta {
            ScrollDelta::Lines(pt) => pt.y.round() as i32,
            ScrollDelta::Pixels(pt) => (f32::from(pt.y) / 18.0).round() as i32,
        };
        if lines == 0 {
            return;
        }
        let mode = *self.term.mode();
        if mode.intersects(TermMode::MOUSE_MODE) && !event.modifiers.shift {
            if let Some((row, col, _)) = self.pixel_to_cell(event.position) {
                let code = if lines > 0 { 64 } else { 65 };
                for _ in 0..lines.unsigned_abs().min(5) {
                    self.send_mouse_report(code, row, col, true, event.modifiers, cx);
                }
            }
            cx.stop_propagation();
            return;
        }
        if mode.contains(TermMode::ALT_SCREEN) && mode.contains(TermMode::ALTERNATE_SCROLL) {
            let app = mode.contains(TermMode::APP_CURSOR);
            let seq: &[u8] = if lines > 0 {
                if app { b"\x1bOA" } else { b"\x1b[A" }
            } else if app {
                b"\x1bOB"
            } else {
                b"\x1b[B"
            };
            let repeat = (lines.unsigned_abs() as usize * 3).min(15);
            let mut buf = Vec::with_capacity(seq.len() * repeat);
            for _ in 0..repeat {
                buf.extend_from_slice(seq);
            }
            self.send_bytes(&buf, cx);
            cx.stop_propagation();
            return;
        }

        self.term.scroll_display(Scroll::Delta(lines * 3));
        cx.stop_propagation();
        cx.notify();
    }

    fn cursor_bounds(&self, element_bounds: Bounds<Pixels>) -> Bounds<Pixels> {
        let snap = *self.layout.borrow();
        let cw = snap.cell_width.max(8.0);
        let ch = snap.cell_height.max(18.0);
        let content = self.term.renderable_content();
        let (row, col) = point_to_viewport(content.display_offset, content.cursor.point)
            .map(|p| (p.line, p.column.0))
            .unwrap_or((0, 0));
        Bounds {
            origin: point(
                element_bounds.origin.x + px(PAD_X + col as f32 * cw),
                element_bounds.origin.y + px(PAD_Y + row as f32 * ch),
            ),
            size: size(px(cw), px(ch)),
        }
    }
}

impl EntityInputHandler for EmbeddedTerminal {
    fn text_for_range(
        &mut self,
        _range: Range<usize>,
        _adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.marked_text.clone()
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let len = self
            .marked_text
            .as_ref()
            .map_or(0, |s| s.encode_utf16().count());
        Some(UTF16Selection {
            range: len..len,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_text
            .as_ref()
            .filter(|s| !s.is_empty())
            .map(|s| 0..s.encode_utf16().count())
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_text.take().is_some() {
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked_text = None;
        if !text.is_empty() {
            self.send_bytes(text.as_bytes(), cx);
        }
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked_text = (!new_text.is_empty()).then(|| new_text.to_owned());
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(self.cursor_bounds(element_bounds))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }

    fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        !self.exited
    }
}

impl Drop for EmbeddedTerminal {
    fn drop(&mut self) {
        let shared = terminal::shared();
        let mut table = shared.lock().unwrap_or_else(|e| e.into_inner());
        table.detach_local(self.consumer);
    }
}

impl Render for EmbeddedTerminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        let handle = self.handle;
        let is_tall = self.tall_mode;
        let metrics = self.ensure_metrics(window);
        let display_offset = self.term.grid().display_offset();
        let has_selection = self.term.selection.is_some();
        let viewport_height = if is_tall { 620.0 } else { 440.0 };

        let entity = cx.entity();
        let focus_handle = self.focus_handle.clone();
        let layout_cell = self.layout.clone();
        let cur_cols = self.cols;
        let cur_rows = self.rows;
        let metrics_paint = metrics.clone();
        let marked_paint = self.marked_text.clone();
        let exited = self.exited;
        let primary_hsla: Hsla = color(ColorRole::PRIMARY).into();
        let on_primary_hsla: Hsla = color(ColorRole::ON_PRIMARY).into();
        let outline_hsla: Hsla = color(ColorRole::OUTLINE).into();
        let sel_bg_hsla: Hsla = color(ColorRole::PRIMARY).opacity(0.32).into();

        // Snapshot visible cells + cursor + selection for the canvas paint pass
        let paint_data = snapshot_for_paint(&self.term, self.cols, self.rows);

        let header_title = match &self.osc_title {
            Some(t) => format!("{} · {} (#{})", self.name, t, handle),
            None => format!("{} · #{}", self.name, handle),
        };

        m3_card(
            "embedded-terminal-card",
            CardVariant::Outlined,
            RADIUS_LARGE,
            div()
                .flex()
                .flex_col()
                .w_full()
                .bg(rgb(0x111318))
                .border_1()
                .border_color(if focused {
                    color(ColorRole::PRIMARY)
                } else {
                    color(ColorRole::OUTLINE_VARIANT)
                })
                .rounded(RADIUS_LARGE)
                .overflow_hidden()
                // Header toolbar
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(10.0))
                        .px(px(14.0))
                        .py(px(8.0))
                        .bg(color(ColorRole::SURFACE_CONTAINER_HIGH))
                        .border_b_1()
                        .border_color(color(ColorRole::OUTLINE_VARIANT))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .min_w_0()
                                .flex_1()
                                .child(
                                    sym("terminal")
                                        .size(px(16.0))
                                        .color(color(ColorRole::PRIMARY)),
                                )
                                .child(
                                    div()
                                        .text_size(TEXT_BODY)
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(color(ColorRole::ON_SURFACE))
                                        .truncate()
                                        .child(header_title),
                                )
                                .child(
                                    status_chip(if exited {
                                        StatusKind::Danger
                                    } else if focused {
                                        StatusKind::Success
                                    } else {
                                        StatusKind::Tonal
                                    })
                                    .child(if exited {
                                        "已退出"
                                    } else if focused {
                                        "已聚焦 · 直接键入"
                                    } else {
                                        "点击终端区输入"
                                    }),
                                )
                                .when(display_offset > 0, |el| {
                                    el.child(
                                        status_chip(StatusKind::Warning)
                                            .child(format!("回看 +{display_offset} 行")),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.0))
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .text_size(TEXT_AUX)
                                        .text_color(color(ColorRole::ON_SURFACE_VARIANT))
                                        .mr(px(4.0))
                                        .child(format!(
                                            "{}×{} · {:.0}pt",
                                            self.cols, self.rows, self.font_size
                                        )),
                                )
                                .child(tip(
                                    "tip-emb-term-zoom-out",
                                    "缩小字体 (Ctrl+-)",
                                    IconButton::new(
                                        "emb-term-zoom-out",
                                        sym("remove"),
                                        "缩小字体 (Ctrl+-)",
                                    )
                                    .button_size(ButtonSize::ExtraSmall)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.adjust_font_size(-1.0, cx);
                                    })),
                                ))
                                .child(tip(
                                    "tip-emb-term-zoom-in",
                                    "放大字体 (Ctrl+=)",
                                    IconButton::new(
                                        "emb-term-zoom-in",
                                        sym("add"),
                                        "放大字体 (Ctrl+=)",
                                    )
                                    .button_size(ButtonSize::ExtraSmall)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.adjust_font_size(1.0, cx);
                                    })),
                                ))
                                .child({
                                    let resize_label =
                                        if is_tall { "紧凑高度" } else { "展开高度" };
                                    tip(
                                        "tip-emb-term-resize",
                                        resize_label,
                                        IconButton::new(
                                            "emb-term-resize",
                                            sym(if is_tall {
                                                "unfold_less"
                                            } else {
                                                "unfold_more"
                                            }),
                                            resize_label,
                                        )
                                        .button_size(ButtonSize::ExtraSmall)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.tall_mode = !this.tall_mode;
                                            cx.notify();
                                        })),
                                    )
                                })
                                .child(tip(
                                    "tip-emb-term-paste",
                                    "粘贴剪贴板 (Ctrl+Shift+V)",
                                    IconButton::new(
                                        "emb-term-paste",
                                        sym("content_paste"),
                                        "粘贴剪贴板 (Ctrl+Shift+V)",
                                    )
                                    .button_size(ButtonSize::ExtraSmall)
                                    .disabled(exited)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.paste_clipboard(cx);
                                    })),
                                ))
                                .child({
                                    let copy_label = if has_selection {
                                        "复制选中文本 (Ctrl+Shift+C)"
                                    } else {
                                        "复制当前屏幕文本 (Ctrl+Shift+C)"
                                    };
                                    tip(
                                        "tip-emb-term-copy",
                                        copy_label,
                                        IconButton::new(
                                            "emb-term-copy",
                                            sym("content_copy"),
                                            copy_label,
                                        )
                                        .button_size(ButtonSize::ExtraSmall)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.copy_selection_or_screen(cx);
                                        })),
                                    )
                                })
                                .child(tip(
                                    "tip-emb-term-popout",
                                    "在外部系统终端打开",
                                    IconButton::new(
                                        "emb-term-popout",
                                        sym("open_in_new"),
                                        "在外部系统终端打开",
                                    )
                                    .button_size(ButtonSize::ExtraSmall)
                                    .disabled(exited)
                                    .on_click(cx.listener(move |_, _, _, _| {
                                        gpui_bridge::dispatch(Action::LocalTerminalOpen(handle));
                                    })),
                                )),
                        ),
                )
                .when_some(self.error.clone(), |el, err| {
                    el.child(
                        div()
                            .px(px(14.0))
                            .py(px(6.0))
                            .bg(color(ColorRole::ERROR_CONTAINER))
                            .text_size(TEXT_AUX)
                            .text_color(color(ColorRole::ON_ERROR_CONTAINER))
                            .child(err),
                    )
                })
                // Cell-grid canvas viewport
                .child(
                    div()
                        .id("embedded-terminal-viewport")
                        .track_focus(&self.focus_handle)
                        .cursor_text()
                        .w_full()
                        .h(px(viewport_height))
                        .bg(rgb(0x111318))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                this.handle_mouse_down(ev, window, cx);
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Middle,
                            cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                this.handle_mouse_down(ev, window, cx);
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                this.handle_mouse_down(ev, window, cx);
                            }),
                        )
                        .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                            this.handle_mouse_move(ev, cx);
                        }))
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                                this.handle_mouse_up(ev, cx);
                            }),
                        )
                        .on_mouse_up(
                            MouseButton::Middle,
                            cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                                this.handle_mouse_up(ev, cx);
                            }),
                        )
                        .on_mouse_up(
                            MouseButton::Right,
                            cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                                this.handle_mouse_up(ev, cx);
                            }),
                        )
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                            this.handle_key_down(event, cx);
                        }))
                        .on_scroll(cx.listener(|this, event: &ScrollEvent, _, cx| {
                            this.handle_scroll(event, cx);
                        }))
                        .child(
                            canvas(
                                |_, _, _| {},
                                move |bounds, _, window, cx| {
                                    window.handle_input(
                                        &focus_handle,
                                        ElementInputHandler::new(bounds, entity.clone()),
                                        cx,
                                    );

                                    let cw = metrics_paint.cell_width.max(6.0);
                                    let ch = metrics_paint.cell_height.max(12.0);
                                    *layout_cell.borrow_mut() = LayoutSnapshot {
                                        bounds,
                                        cell_width: cw,
                                        cell_height: ch,
                                    };

                                    // Dynamic container-fit resize
                                    let inner_w = (f32::from(bounds.size.width) - PAD_X * 2.0).max(cw);
                                    let inner_h = (f32::from(bounds.size.height) - PAD_Y * 2.0).max(ch);
                                    let fit_cols = ((inner_w / cw).floor() as usize).clamp(32, 240);
                                    let fit_rows = ((inner_h / ch).floor() as usize).clamp(10, 80);
                                    if fit_cols != cur_cols || fit_rows != cur_rows {
                                        let entity_resize = entity.clone();
                                        window.defer(cx, move |_, cx| {
                                            entity_resize.update(cx, |this, cx| {
                                                this.resize_grid(fit_cols, fit_rows, cx);
                                            });
                                        });
                                    }

                                    paint_terminal_grid(
                                        bounds,
                                        &paint_data,
                                        &metrics_paint,
                                        focused,
                                        exited,
                                        marked_paint.as_deref(),
                                        primary_hsla,
                                        on_primary_hsla,
                                        outline_hsla,
                                        sel_bg_hsla,
                                        window,
                                        cx,
                                    );
                                },
                            )
                            .size_full(),
                        ),
                ),
        )
    }
}

struct PaintCell {
    row: usize,
    col: usize,
    width_cells: usize,
    ch: char,
    zerowidth: Option<Box<str>>,
    fg: Hsla,
    bg: Option<Hsla>,
    bold: bool,
    italic: bool,
    underline: bool,
    undercurl: bool,
    strikeout: bool,
    selected: bool,
    is_ascii: bool,
}

struct PaintSnapshot {
    cells: Vec<PaintCell>,
    cursor: Option<(usize, usize, CursorShape)>,
    rows: usize,
    cols: usize,
}

fn snapshot_for_paint(term: &Term<TermEventQueue>, cols: usize, rows: usize) -> PaintSnapshot {
    let content = term.renderable_content();
    let display_offset = content.display_offset;
    let selection = content.selection;
    let cursor_shape = content.cursor.shape;
    let cursor_vp = point_to_viewport(display_offset, content.cursor.point)
        .filter(|p| p.line < rows && p.column.0 < cols)
        .map(|p| (p.line, p.column.0, cursor_shape));

    let default_fg = rgba_u8(TERM_FG_RGB.0, TERM_FG_RGB.1, TERM_FG_RGB.2);
    let default_bg = rgba_u8(TERM_BG_RGB.0, TERM_BG_RGB.1, TERM_BG_RGB.2);

    let mut cells = Vec::with_capacity(cols * rows / 2);
    for indexed in content.display_iter {
        let Some(vp) = point_to_viewport(display_offset, indexed.point) else {
            continue;
        };
        if vp.line >= rows || vp.column.0 >= cols {
            continue;
        }
        let cell = indexed.cell;
        let flags = cell.flags;
        if flags.intersects(CellFlags::WIDE_CHAR_SPACER | CellFlags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }

        let selected = selection.is_some_and(|sel| {
            sel.contains_cell(&indexed, content.cursor.point, cursor_shape)
        });

        let mut fg = resolve_ansi_color(cell.fg, content.colors, flags.contains(CellFlags::DIM));
        let mut bg = match cell.bg {
            AnsiColor::Named(NamedColor::Background) => None,
            other => Some(resolve_ansi_color(other, content.colors, false)),
        };

        if flags.contains(CellFlags::BOLD)
            && let AnsiColor::Named(named) = cell.fg
            && let Some(bright) = bright_variant(named)
        {
            fg = resolve_ansi_color(AnsiColor::Named(bright), content.colors, false);
        }

        if flags.contains(CellFlags::INVERSE) {
            let old_fg = fg;
            fg = bg.unwrap_or(default_bg);
            bg = Some(old_fg);
        }

        if flags.contains(CellFlags::HIDDEN) {
            fg = bg.unwrap_or(default_bg);
        }

        let has_zerowidth = cell.zerowidth().is_some_and(|zw| !zw.is_empty());
        let is_blank = cell.c == ' ' && !has_zerowidth;
        let has_deco = flags.intersects(CellFlags::ALL_UNDERLINES | CellFlags::STRIKEOUT);
        if is_blank && bg.is_none() && !selected && !has_deco {
            continue;
        }

        let (ch, zerowidth) = if is_blank {
            ('\0', None)
        } else {
            let zw = cell.zerowidth().filter(|z| !z.is_empty()).map(|z| {
                let mut s = String::with_capacity(z.len() * 2);
                for &c in z {
                    s.push(c);
                }
                s.into_boxed_str()
            });
            (cell.c, zw)
        };
        let width_cells = if flags.contains(CellFlags::WIDE_CHAR) {
            2
        } else {
            1
        };
        let is_ascii = !has_zerowidth && cell.c.is_ascii() && width_cells == 1;

        cells.push(PaintCell {
            row: vp.line,
            col: vp.column.0,
            width_cells,
            ch,
            zerowidth,
            fg: if fg == default_fg && flags.contains(CellFlags::DIM) {
                fg.opacity(0.65)
            } else {
                fg
            },
            bg,
            bold: flags.contains(CellFlags::BOLD),
            italic: flags.contains(CellFlags::ITALIC),
            underline: flags.intersects(CellFlags::ALL_UNDERLINES),
            undercurl: flags.contains(CellFlags::UNDERCURL),
            strikeout: flags.contains(CellFlags::STRIKEOUT),
            selected,
            is_ascii,
        });
    }

    PaintSnapshot {
        cells,
        cursor: cursor_vp,
        rows,
        cols,
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_terminal_grid(
    bounds: Bounds<Pixels>,
    snap: &PaintSnapshot,
    metrics: &FontMetrics,
    focused: bool,
    exited: bool,
    marked_text: Option<&str>,
    primary: Hsla,
    on_primary: Hsla,
    outline: Hsla,
    sel_bg: Hsla,
    window: &mut Window,
    cx: &mut App,
) {
    let cw = metrics.cell_width;
    let ch = metrics.cell_height;
    let font_size = px(metrics.font_size);
    let ox = f32::from(bounds.origin.x) + PAD_X;
    let oy = f32::from(bounds.origin.y) + PAD_Y;

    let base_font = Font {
        family: metrics.family.clone(),
        features: FontFeatures::default(),
        fallbacks: metrics.fallbacks.clone(),
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    };
    let mut font_bold = base_font.clone();
    font_bold.weight = FontWeight::BOLD;
    let mut font_italic = base_font.clone();
    font_italic.style = FontStyle::Italic;
    let mut font_bold_italic = font_bold.clone();
    font_bold_italic.style = FontStyle::Italic;
    let select_font = |bold: bool, italic: bool| match (bold, italic) {
        (false, false) => base_font.clone(),
        (true, false) => font_bold.clone(),
        (false, true) => font_italic.clone(),
        (true, true) => font_bold_italic.clone(),
    };

    // Pass 1: cell background rectangles & selection highlights
    for cell in &snap.cells {
        let x = ox + cell.col as f32 * cw;
        let y = oy + cell.row as f32 * ch;
        let w = cell.width_cells as f32 * cw;
        if let Some(bg) = cell.bg {
            window.paint_quad(fill(
                Bounds::new(point(px(x), px(y)), size(px(w + 0.5), px(ch + 0.5))),
                bg,
            ));
        }
        if cell.selected {
            window.paint_quad(fill(
                Bounds::new(point(px(x), px(y)), size(px(w + 0.5), px(ch + 0.5))),
                sel_bg,
            ));
        }
    }

    // Pass 2: cursor background (for Block cursor)
    let cursor_color = if focused { primary } else { outline };
    let block_cursor_pos = if !exited
        && let Some((cr, cc, shape)) = snap.cursor
        && shape != CursorShape::Hidden
    {
        let cx_pos = ox + cc as f32 * cw;
        let cy_pos = oy + cr as f32 * ch;
        match shape {
            CursorShape::Block if focused => {
                window.paint_quad(fill(
                    Bounds::new(point(px(cx_pos), px(cy_pos)), size(px(cw), px(ch))),
                    cursor_color,
                ));
                Some((cr, cc))
            }
            CursorShape::Block | CursorShape::HollowBlock => {
                // Hollow outline when unfocused or HollowBlock
                let mut quad = fill(
                    Bounds::new(point(px(cx_pos), px(cy_pos)), size(px(cw), px(ch))),
                    transparent_black(),
                );
                quad.border_widths = Edges::all(px(1.5));
                quad.border_color = cursor_color;
                window.paint_quad(quad);
                None
            }
            CursorShape::Beam => {
                window.paint_quad(fill(
                    Bounds::new(point(px(cx_pos), px(cy_pos + 1.0)), size(px(2.0), px(ch - 2.0))),
                    cursor_color,
                ));
                None
            }
            CursorShape::Underline => {
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(cx_pos), px(cy_pos + ch - 2.0)),
                        size(px(cw), px(2.0)),
                    ),
                    cursor_color,
                ));
                None
            }
            CursorShape::Hidden => None,
        }
    } else {
        None
    };

    // Pass 3: glyphs (batched contiguous ASCII runs for speed + exact per-cell
    // placement for Nerd Font / Powerline / CJK / wide glyphs for crisp alignment)
    let mut i = 0;
    let mut run_text = String::with_capacity(snap.cols);
    while i < snap.cells.len() {
        let cell = &snap.cells[i];
        if cell.ch == '\0' {
            // Still draw underline/strikeout on blank styled cells if requested
            paint_cell_decorations(ox, oy, cw, ch, cell, window);
            i += 1;
            continue;
        }

        let on_block_cursor = block_cursor_pos == Some((cell.row, cell.col));
        let fg = if on_block_cursor { on_primary } else { cell.fg };

        if cell.is_ascii && !on_block_cursor {
            let start_row = cell.row;
            let start_col = cell.col;
            run_text.clear();
            run_text.push(cell.ch);
            let mut end_idx = i + 1;
            let mut expected_col = start_col + 1;
            while end_idx < snap.cells.len() {
                let next = &snap.cells[end_idx];
                if !next.is_ascii
                    || next.ch == '\0'
                    || next.row != start_row
                    || next.col != expected_col
                    || next.fg != cell.fg
                    || next.bold != cell.bold
                    || next.italic != cell.italic
                    || next.underline != cell.underline
                    || next.undercurl != cell.undercurl
                    || next.strikeout != cell.strikeout
                    || block_cursor_pos == Some((next.row, next.col))
                {
                    break;
                }
                run_text.push(next.ch);
                expected_col += 1;
                end_idx += 1;
            }

            let text_run = TextRun {
                len: run_text.len(),
                font: select_font(cell.bold, cell.italic),
                color: fg,
                background_color: None,
                underline: cell.underline.then(|| UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(fg),
                    wavy: cell.undercurl,
                }),
                strikethrough: cell.strikeout.then(|| StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(fg),
                }),
            };
            let shaped = window.text_system().shape_line(
                SharedString::from(run_text.clone()),
                font_size,
                &[text_run],
                Some(px(cw)),
            );
            let origin = point(
                px(ox + start_col as f32 * cw),
                px(oy + start_row as f32 * ch),
            );
            let _ = shaped.paint(origin, px(ch), TextAlign::Left, None, window, cx);
            i = end_idx;
        } else {
            run_text.clear();
            run_text.push(cell.ch);
            if let Some(zw) = cell.zerowidth.as_deref() {
                run_text.push_str(zw);
            }
            let text_run = TextRun {
                len: run_text.len(),
                font: select_font(cell.bold, cell.italic),
                color: fg,
                background_color: None,
                underline: cell.underline.then(|| UnderlineStyle {
                    thickness: px(1.0),
                    color: Some(fg),
                    wavy: cell.undercurl,
                }),
                strikethrough: cell.strikeout.then(|| StrikethroughStyle {
                    thickness: px(1.0),
                    color: Some(fg),
                }),
            };
            let shaped = window.text_system().shape_line(
                SharedString::from(run_text.clone()),
                font_size,
                &[text_run],
                None,
            );
            let origin = point(
                px(ox + cell.col as f32 * cw),
                px(oy + cell.row as f32 * ch),
            );
            let _ = shaped.paint(origin, px(ch), TextAlign::Left, None, window, cx);
            i += 1;
        }
    }

    // Pass 4: IME composing preedit overlay at cursor
    if let Some(preedit) = marked_text
        && !preedit.is_empty()
        && let Some((cr, cc, _)) = snap.cursor
    {
        let origin = point(
            px(ox + cc.min(snap.cols.saturating_sub(1)) as f32 * cw),
            px(oy + cr.min(snap.rows.saturating_sub(1)) as f32 * ch),
        );
        let run = TextRun {
            len: preedit.len(),
            font: base_font,
            color: on_primary,
            background_color: None,
            underline: Some(UnderlineStyle {
                thickness: px(1.5),
                color: Some(on_primary),
                wavy: false,
            }),
            strikethrough: None,
        };
        let shaped = window.text_system().shape_line(
            SharedString::from(preedit.to_owned()),
            font_size,
            &[run],
            None,
        );
        window.paint_quad(fill(
            Bounds::new(origin, size(shaped.width.max(px(cw)), px(ch))),
            primary,
        ));
        let _ = shaped.paint(origin, px(ch), TextAlign::Left, None, window, cx);
    }
}

fn paint_cell_decorations(
    ox: f32,
    oy: f32,
    cw: f32,
    ch: f32,
    cell: &PaintCell,
    window: &mut Window,
) {
    let x = ox + cell.col as f32 * cw;
    let y = oy + cell.row as f32 * ch;
    let w = cell.width_cells as f32 * cw;
    if cell.underline {
        window.paint_quad(fill(
            Bounds::new(point(px(x), px(y + ch - 2.0)), size(px(w), px(1.0))),
            cell.fg,
        ));
    }
    if cell.strikeout {
        window.paint_quad(fill(
            Bounds::new(point(px(x), px(y + ch * 0.5)), size(px(w), px(1.0))),
            cell.fg,
        ));
    }
}

fn resolve_font_metrics(window: &Window, font_size: f32) -> FontMetrics {
    let available = window.text_system().all_font_names();
    let preferred = [
        "JetBrainsMono Nerd Font Mono",
        "JetBrainsMono Nerd Font",
        "JetBrainsMonoNL Nerd Font Mono",
        "CaskaydiaCove Nerd Font Mono",
        "FiraCode Nerd Font Mono",
        "Hack Nerd Font Mono",
        "MesloLGS Nerd Font Mono",
        "Iosevka Nerd Font Mono",
        "FantasqueSansM Nerd Font Mono",
        "FantasqueSansM Nerd Font",
        "Maple Mono NF CN",
        "Sarasa Term SC",
        "DejaVu Sans Mono",
        "Adwaita Mono",
    ];
    let family = preferred
        .iter()
        .find(|name| available.iter().any(|a| a.eq_ignore_ascii_case(name)))
        .copied()
        .unwrap_or("monospace");

    let fallback_candidates = [
        "JetBrainsMono Nerd Font",
        "Symbols Nerd Font Mono",
        "Symbols Nerd Font",
        "FantasqueSansM Nerd Font",
        "WenQuanYi Micro Hei Mono",
        "WenQuanYi Zen Hei Mono",
        "Noto Sans Mono CJK SC",
        "Noto Sans CJK SC",
        "Sarasa Term SC",
        "Noto Color Emoji",
        "DejaVu Sans Mono",
    ];
    let fallbacks: Vec<String> = fallback_candidates
        .iter()
        .filter(|name| {
            !name.eq_ignore_ascii_case(family)
                && available.iter().any(|a| a.eq_ignore_ascii_case(name))
        })
        .map(|s| (*s).to_owned())
        .collect();
    let fallbacks = (!fallbacks.is_empty()).then(|| FontFallbacks::from_fonts(fallbacks));

    let probe_font = Font {
        family: family.into(),
        features: FontFeatures::default(),
        fallbacks: fallbacks.clone(),
        weight: FontWeight::NORMAL,
        style: FontStyle::Normal,
    };
    let font_id = window.text_system().resolve_font(&probe_font);
    let cell_width = window
        .text_system()
        .advance(font_id, px(font_size), '0')
        .map(|sz| f32::from(sz.width))
        .ok()
        .filter(|w| w.is_finite() && *w >= 4.0)
        .unwrap_or(font_size * 0.6)
        .ceil();
    let cell_height = (font_size * 1.42).ceil();

    FontMetrics {
        family: family.into(),
        fallbacks,
        font_size,
        cell_width,
        cell_height,
    }
}

fn encode_special_or_modified_key(ks: &Keystroke, mode: TermMode) -> Option<Vec<u8>> {
    let mods = ks.modifiers;
    let key = ks.key.as_str();
    let app_cursor = mode.contains(TermMode::APP_CURSOR);

    // xterm modifier parameter: 1 + shift(1) + alt(2) + ctrl(4)
    let xterm_mod = 1u8
        + if mods.shift { 1 } else { 0 }
        + if mods.alt { 2 } else { 0 }
        + if mods.control { 4 } else { 0 };
    let has_mod = xterm_mod > 1;

    // Navigation & arrow keys (with full xterm modifier encoding)
    if let Some((letter, ss3)) = match key {
        "up" => Some(('A', true)),
        "down" => Some(('B', true)),
        "right" => Some(('C', true)),
        "left" => Some(('D', true)),
        "home" => Some(('H', true)),
        "end" => Some(('F', true)),
        _ => None,
    } {
        if has_mod {
            return Some(format!("\x1b[1;{xterm_mod}{letter}").into_bytes());
        }
        let prefix = if ss3 && app_cursor { "\x1bO" } else { "\x1b[" };
        return Some(format!("{prefix}{letter}").into_bytes());
    }

    // Tilde-terminated keys (Insert, Delete, PageUp, PageDown, F5-F12)
    if let Some(num) = match key {
        "insert" => Some(2),
        "delete" => Some(3),
        "pageup" => Some(5),
        "pagedown" => Some(6),
        "f5" => Some(15),
        "f6" => Some(17),
        "f7" => Some(18),
        "f8" => Some(19),
        "f9" => Some(20),
        "f10" => Some(21),
        "f11" => Some(23),
        "f12" => Some(24),
        _ => None,
    } {
        if has_mod {
            return Some(format!("\x1b[{num};{xterm_mod}~").into_bytes());
        }
        return Some(format!("\x1b[{num}~").into_bytes());
    }

    // F1-F4
    if let Some(letter) = match key {
        "f1" => Some('P'),
        "f2" => Some('Q'),
        "f3" => Some('R'),
        "f4" => Some('S'),
        _ => None,
    } {
        if has_mod {
            return Some(format!("\x1b[1;{xterm_mod}{letter}").into_bytes());
        }
        return Some(format!("\x1bO{letter}").into_bytes());
    }

    // Core control keys
    match key {
        "enter" => {
            if mods.alt {
                return Some(b"\x1b\r".to_vec());
            }
            return Some(b"\r".to_vec());
        }
        "backspace" => {
            if mods.control {
                return Some(vec![0x08]);
            }
            if mods.alt {
                return Some(vec![0x1b, 0x7f]);
            }
            return Some(vec![0x7f]);
        }
        "tab" => {
            if mods.shift {
                return Some(b"\x1b[Z".to_vec());
            }
            return Some(b"\t".to_vec());
        }
        "escape" => return Some(vec![0x1b]),
        _ => {}
    }

    // Ctrl + key combinations
    if mods.control && !mods.platform {
        if key == "space" {
            return Some(if mods.alt {
                vec![0x1b, 0x00]
            } else {
                vec![0x00]
            });
        }
        if key.len() == 1 {
            let b = key.as_bytes()[0].to_ascii_lowercase();
            let ctrl_byte = if b.is_ascii_lowercase() {
                Some(b - b'a' + 1)
            } else {
                match b {
                    b'@' | b' ' | b'2' => Some(0x00),
                    b'[' | b'3' => Some(0x1b),
                    b'\\' | b'4' => Some(0x1c),
                    b']' | b'5' => Some(0x1d),
                    b'^' | b'6' => Some(0x1e),
                    b'_' | b'-' | b'/' | b'7' => Some(0x1f),
                    b'8' => Some(0x7f),
                    _ => None,
                }
            };
            if let Some(cb) = ctrl_byte {
                return Some(if mods.alt { vec![0x1b, cb] } else { vec![cb] });
            }
        }
    }

    // Alt + character (meta prefix ESC)
    if mods.alt && !mods.control && !mods.platform {
        if let Some(ch) = &ks.key_char
            && !ch.is_empty()
        {
            let mut out = Vec::with_capacity(ch.len() + 1);
            out.push(0x1b);
            out.extend_from_slice(ch.as_bytes());
            return Some(out);
        }
        if key.len() == 1 {
            return Some(vec![0x1b, key.as_bytes()[0]]);
        }
    }

    None
}

fn bright_variant(named: NamedColor) -> Option<NamedColor> {
    match named {
        NamedColor::Black => Some(NamedColor::BrightBlack),
        NamedColor::Red => Some(NamedColor::BrightRed),
        NamedColor::Green => Some(NamedColor::BrightGreen),
        NamedColor::Yellow => Some(NamedColor::BrightYellow),
        NamedColor::Blue => Some(NamedColor::BrightBlue),
        NamedColor::Magenta => Some(NamedColor::BrightMagenta),
        NamedColor::Cyan => Some(NamedColor::BrightCyan),
        NamedColor::White => Some(NamedColor::BrightWhite),
        _ => None,
    }
}

fn resolve_ansi_color(
    c: AnsiColor,
    colors: &alacritty_terminal::term::color::Colors,
    dim: bool,
) -> Hsla {
    let (r, g, b) = match c {
        AnsiColor::Spec(rgb) => (rgb.r, rgb.g, rgb.b),
        AnsiColor::Indexed(idx) => {
            if let Some(rgb) = colors[idx as usize] {
                (rgb.r, rgb.g, rgb.b)
            } else {
                palette_rgb(idx as usize)
            }
        }
        AnsiColor::Named(named) => {
            if let Some(rgb) = colors[named] {
                (rgb.r, rgb.g, rgb.b)
            } else {
                named_rgb(named)
            }
        }
    };
    let hsla = rgba_u8(r, g, b);
    if dim { hsla.opacity(0.65) } else { hsla }
}

fn named_rgb(named: NamedColor) -> (u8, u8, u8) {
    match named {
        NamedColor::Foreground | NamedColor::BrightForeground => TERM_FG_RGB,
        NamedColor::DimForeground => (0x9d, 0xa3, 0xb0),
        NamedColor::Background => TERM_BG_RGB,
        NamedColor::Cursor => TERM_CURSOR_RGB,
        NamedColor::DimBlack => (0x15, 0x18, 0x1e),
        NamedColor::DimRed => (0xb5, 0x67, 0x60),
        NamedColor::DimGreen => (0x5f, 0x97, 0x6e),
        NamedColor::DimYellow => (0xbe, 0xa0, 0x4a),
        NamedColor::DimBlue => (0x66, 0x86, 0xba),
        NamedColor::DimMagenta => (0xa1, 0x82, 0xbc),
        NamedColor::DimCyan => (0x58, 0xa3, 0xb1),
        NamedColor::DimWhite => (0x9a, 0xa0, 0xac),
        other => {
            let idx = other as usize;
            if idx < 16 {
                ANSI16[idx]
            } else {
                TERM_FG_RGB
            }
        }
    }
}

fn palette_rgb(idx: usize) -> (u8, u8, u8) {
    if idx < 16 {
        return ANSI16[idx];
    }
    if idx < 232 {
        let n = (idx - 16) as u8;
        let r = n / 36;
        let g = (n % 36) / 6;
        let b = n % 6;
        let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
        return (level(r), level(g), level(b));
    }
    if idx < 256 {
        let gray = 8 + ((idx - 232) as u8) * 10;
        return (gray, gray, gray);
    }
    match idx {
        256 => TERM_FG_RGB,
        257 => TERM_BG_RGB,
        258 => TERM_CURSOR_RGB,
        _ => TERM_FG_RGB,
    }
}

fn rgba_u8(r: u8, g: u8, b: u8) -> Hsla {
    Rgba {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: 1.0,
    }
    .into()
}
