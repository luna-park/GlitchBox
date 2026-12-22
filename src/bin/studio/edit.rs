use super::effects;
use super::{BG, Clip, LIME, MUTED, Sense, Ui, WHITE, button, clock, rect, text};
use eframe::egui::{CursorIcon, Key, Rect};
use glitchbox::{Effect, manual::Block};

#[derive(Default, Clone, PartialEq)]
struct State {
    blocks: Vec<Block>,
    selected: Option<usize>,
}
#[derive(Clone, Copy)]
enum Part {
    Start,
    Body,
    End,
}
struct Drag {
    before: State,
    part: Part,
    anchor: usize,
}
enum Pick {
    Next(usize),
    Other(usize),
}
#[derive(Default)]
pub(super) struct Editor {
    pub initial_visuals: glitchbox::Visuals,
    pick: Option<Pick>,
    pub selection: super::selection::Selection,
    state: State,
    undo: Vec<State>,
    redo: Vec<State>,
    drag: Option<Drag>,
}
pub(super) enum Action {
    Apply,
    Discard,
    Wait,
}

impl Editor {
    pub fn new(c: &Clip, settings: glitchbox::Settings) -> Self {
        let blocks = c.events.iter().map(Block::from).collect();
        let mut editor = Self {
            state: State {
                blocks,
                selected: None,
            },
            ..Default::default()
        };
        editor.initial_visuals = settings.visuals;
        editor.selection.settings = settings;
        editor
    }
    #[cfg(test)]
    pub fn restore(
        blocks: Vec<Block>,
        settings: glitchbox::Settings,
        range: Option<std::ops::Range<usize>>,
    ) -> Self {
        let mut editor = Self::default();
        editor.state.blocks = blocks;
        editor.initial_visuals = settings.visuals;
        editor.selection.settings = settings;
        editor.selection.range = range;
        editor
    }
    pub(super) fn matches_blocks(&self, blocks: &[Block]) -> bool {
        self.state.blocks == blocks
    }
    pub fn blocks(&self) -> Vec<Block> {
        self.state.blocks.clone()
    }
    fn remember(&mut self, old: State) {
        if old.blocks == self.state.blocks {
            return;
        }
        if self.undo.len() >= 100 {
            self.undo.remove(0);
        }
        self.undo.push(old);
        self.redo.clear();
    }
    fn pick_fragment(&mut self, c: &mut Clip) {
        let Some(pick) = self.pick.take() else { return };
        let Some(analysis) = self.selection.analysis() else {
            return;
        };
        let settings = self.selection.settings;
        let before = self.state.clone();
        let index = match pick {
            Pick::Other(i) => {
                let Some(next) = analysis.reroll(self.state.blocks[i], settings.seed) else {
                    self.selection.message = "Нет другого фрагмента".into();
                    return;
                };
                self.state.blocks[i] = next;
                i
            }
            Pick::Next(from) => {
                let mut cursor = from;
                let mut next = None;
                for b in &self.state.blocks {
                    if b.end <= cursor {
                        continue;
                    }
                    if cursor < b.start
                        && let Some(p) = analysis.pick(cursor..b.start, settings)
                    {
                        next = Some(p);
                        break;
                    }
                    cursor = b.end;
                }
                let Some(block) =
                    next.or_else(|| analysis.pick(cursor..c.times.len() - 1, settings))
                else {
                    self.selection.message = "Нет паузы после курсора".into();
                    return;
                };
                let i = self.state.blocks.partition_point(|b| b.end <= block.start);
                self.state.blocks.insert(i, block);
                i
            }
        };
        self.state.selected = Some(index);
        self.remember(before);
        self.selection.message.clear();
        let _ = c.seek(c.times[self.state.blocks[index].start]);
    }
    fn request_pick(&mut self, pick: Pick, c: &mut Clip, ui: &Ui) {
        c.pause();
        self.pick = Some(pick);
        self.selection.analyze(c);
        if !self.selection.busy() {
            self.pick_fragment(c)
        }
        ui.ctx().request_repaint();
    }
    fn regenerate(&mut self) {
        let Some(range) = self.selection.range.clone() else {
            return;
        };
        let Some(analysis) = self.selection.analysis() else {
            return;
        };
        match analysis.replace(&self.state.blocks, range.clone(), self.selection.settings) {
            Ok(Some(next)) if next == self.state.blocks => {
                self.selection.message = "Без изменений. Попробуйте +1".into()
            }
            Ok(Some(next)) => {
                let count = next
                    .iter()
                    .filter(|b| b.start >= range.start && b.end <= range.end)
                    .count();
                let old = self.state.clone();
                self.state = State {
                    blocks: next,
                    selected: None,
                };
                self.remember(old);
                self.selection.message = format!("Эффектов в выделении: {count}");
            }
            Ok(None) => self.selection.message = "Нет кандидатов. План сохранён".into(),
            Err(e) => self.selection.message = e.to_string(),
        }
    }
    fn undo(&mut self) {
        if let Some(prev) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.state, prev));
            self.selection.message.clear();
        }
    }
    fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.state, next));
            self.selection.message.clear();
        }
    }
    fn add(&mut self, t: &[f64], cursor: f64) {
        let start = frame(t, cursor).min(t.len() - 2);
        let i = self.state.blocks.partition_point(|b| b.end <= start);
        let limit = self.state.blocks.get(i).map_or(t.len() - 1, |b| b.start);
        if start >= limit {
            self.state.selected = Some(i);
            return;
        }
        let opts = self.selection.settings;
        if !opts.can_generate() || opts.only_inserts() {
            return;
        }
        let effect = opts.effect.unwrap_or_else(|| {
            let local: Vec<_> = opts.mix.local().collect();
            local[(opts.seed as usize).wrapping_add(i) % local.len()]
        });
        let end = if effect == Effect::Micro {
            (start + opts.micro_frames).min(limit)
        } else {
            frame(
                t,
                t[start]
                    + if opts.millis == 0 {
                        0.16
                    } else {
                        opts.millis as f64 / 1000.
                    },
            )
            .clamp(start + 1, limit)
        };
        let before = self.state.clone();
        self.state.blocks.insert(
            i,
            Block {
                freeze: opts.freeze_at(effect, start, end),
                effect,
                start,
                end,
                copies: if opts.copies == 0 { 2 } else { opts.copies },
            },
        );
        self.state.selected = Some(i);
        self.remember(before);
    }
    fn delete(&mut self) {
        if let Some(i) = self.state.selected {
            let before = self.state.clone();
            self.state.blocks.remove(i);
            self.state.selected = None;
            self.remember(before)
        }
    }
    fn change(&mut self, part: Part, delta: isize, last: usize) {
        let old = self.state.clone();
        self.state.adjust(part, delta, last);
        self.remember(old);
    }

    pub fn track(&mut self, ui: &mut Ui, r: Rect, c: &mut Clip) -> anyhow::Result<()> {
        let times = &c.times;
        let duration = *times.last().unwrap();
        let x = |t: f64| r.left() + r.width() * (t / duration) as f32;
        let seconds = |p: f32| ((p - r.left()) / r.width()).clamp(0., 1.) as f64 * duration;
        let area = ui.interact(r, ui.id().with("edit track"), Sense::click_and_drag());
        let mut seek = None;
        if self.selection.busy() {
            return Ok(());
        }
        if self.selection.gesture(ui, &area, r, c) {
            self.state.selected = None;
        } else {
            let hit = |pos: f32| {
                let i = self.state.selected;
                if let Some(i) = i
                    && !matches!(self.state.blocks[i].effect, Effect::Insert(_))
                {
                    let b = self.state.blocks[i];
                    let (l, h) = (x(times[b.start]), x(times[b.end]));
                    if (l - 8. ..l).contains(&pos) && l > 8. + r.left() {
                        return Some((i, Part::Start));
                    }
                    if (h..=h + 8.).contains(&pos) && h < r.right() - 8. {
                        return Some((i, Part::End));
                    }
                }
                self.state.blocks.iter().enumerate().find_map(|(i, b)| {
                    let (l, h) = (x(times[b.start]), x(times[b.end]));
                    (pos >= l && pos <= h.max(l + 3.)).then_some((i, Part::Body))
                })
            };
            if let Some(p) = area.hover_pos() {
                let cursor = match hit(p.x) {
                    Some((i, Part::Body))
                        if matches!(self.state.blocks[i].effect, Effect::Insert(_)) =>
                    {
                        CursorIcon::PointingHand
                    }
                    Some((_, Part::Body)) => CursorIcon::Grab,
                    Some(_) => CursorIcon::ResizeHorizontal,
                    None => CursorIcon::PointingHand,
                };
                ui.ctx().set_cursor_icon(cursor)
            }
            if (area.clicked() || area.drag_started())
                && let Some(p) = ui
                    .input(|i| i.pointer.press_origin())
                    .or(area.interact_pointer_pos())
            {
                c.pause();
                let target = hit(p.x);
                self.state.selected = target.map(|(i, _)| i);
                if let Some((i, part)) = target {
                    seek = Some(times[self.state.blocks[i].start]);
                    if area.drag_started()
                        && !matches!(self.state.blocks[i].effect, Effect::Insert(_))
                    {
                        self.drag = Some(Drag {
                            before: self.state.clone(),
                            part,
                            anchor: frame(times, seconds(p.x)),
                        })
                    }
                } else {
                    seek = Some(seconds(p.x))
                }
            }
            if (area.dragged() || area.drag_stopped())
                && let Some(p) = area.interact_pointer_pos()
            {
                if let Some(d) = &self.drag {
                    self.state = d.before.clone();
                    self.state.adjust(
                        d.part,
                        frame(times, seconds(p.x)) as isize - d.anchor as isize,
                        times.len() - 1,
                    );
                    let b = self.state.blocks[self.state.selected.unwrap()];
                    seek = Some(
                        times[if matches!(d.part, Part::End) {
                            b.end - 1
                        } else {
                            b.start
                        }],
                    );
                } else {
                    seek = Some(seconds(p.x))
                }
            }
            if area.drag_stopped()
                && let Some(d) = self.drag.take()
            {
                self.remember(d.before)
            }
        }
        for (i, b) in self.state.blocks.iter().enumerate() {
            let left = x(times[b.start]);
            let right = x(times[b.end]);
            let active = self.state.selected == Some(i);
            ui.painter().rect_filled(
                rect(left, r.top(), (right - left).max(3.), r.height()),
                2,
                if active {
                    effects::color(b.effect)
                } else {
                    effects::color(b.effect).gamma_multiply(0.75)
                },
            );
            if active && !matches!(b.effect, Effect::Insert(_)) {
                for edge in [left - 8., right] {
                    let grip = rect(edge, r.top() + 10., 8., r.height() - 20.).intersect(r);
                    if grip.is_positive() {
                        ui.painter().rect_filled(grip, 2, WHITE);
                    }
                }
                if right - left > 24. {
                    text(
                        ui,
                        left + 2.,
                        r.center().y,
                        12.,
                        BG,
                        format!("×{}", b.copies),
                    );
                }
            }
        }
        self.selection.paint(ui, r, c);
        if let Some(t) = seek {
            c.seek(t)?
        }
        Ok(())
    }

    pub fn panel(&mut self, ui: &mut Ui, x: f32, h: f32, c: &mut Clip) -> Action {
        use super::selection::Request;
        match self.selection.poll(ui, x) {
            Request::Wait => return Action::Wait,
            Request::Ready => {
                if self.pick.is_some() {
                    self.pick_fragment(c)
                } else {
                    self.regenerate()
                }
            }
            Request::Continue => {
                self.pick = None;
            }
        }
        let count = self.state.blocks.len();
        let insert = self.selection.settings.only_inserts();
        if let Some(i) = self
            .state
            .selected
            .filter(|_| self.selection.range.is_none())
        {
            let b = self.state.blocks[i];
            if let Some((Some(effect), frames)) =
                effects::choose(ui, x, Some(b.effect), b.end - b.start, false)
            {
                let before = self.state.clone();
                let limit = self
                    .state
                    .blocks
                    .get(i + 1)
                    .map_or(c.times.len() - 1, |b| b.start);
                let prev = if i == 0 {
                    0
                } else {
                    self.state.blocks[i - 1].end
                };
                let b = &mut self.state.blocks[i];
                if b.effect != effect {
                    b.freeze = self.selection.settings.freeze_at(effect, b.start, b.end);
                }
                b.effect = effect;
                if effect == Effect::Micro {
                    b.start = b.end.saturating_sub(frames).max(prev);
                    b.end = (b.start + frames).min(limit);
                }
                c.pause();
                let _ = c.seek(c.times[b.start]);
                self.remember(before);
            }
            if b.effect == Effect::Freeze {
                let mut style = b.freeze;
                effects::freeze_button(ui, x, &mut style, Some(b.end - b.start), None);
                if style != b.freeze {
                    let before = self.state.clone();
                    self.state.blocks[i].freeze = style;
                    self.remember(before);
                }
            }
        } else {
            effects::settings(ui, x, &mut self.selection.settings);
        }
        text(
            ui,
            x,
            140.,
            14.,
            MUTED,
            if self.selection.armed {
                "Протяните мышью по волне".to_owned()
            } else {
                format!("Блоков: {count}   /   Shift + мышь")
            },
        );
        if button(
            ui,
            rect(x, 160., 262., 36.),
            if insert {
                "+ В ближайшую паузу"
            } else {
                "+ Добавить у курсора"
            },
            false,
            self.selection.settings.can_generate(),
        ) {
            c.pause();
            self.selection.clear();
            if insert {
                self.request_pick(Pick::Next(frame(&c.times, c.pos)), c, ui);
                return Action::Wait;
            }
            self.add(&c.times, c.pos)
        }
        let keys = ui.is_enabled() && self.drag.is_none() && !ui.ctx().egui_wants_keyboard_input();
        if button(
            ui,
            rect(x, 206., 127., 32.),
            "Отменить",
            false,
            !self.undo.is_empty(),
        ) || keys && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Z))
        {
            self.undo()
        }
        if button(
            ui,
            rect(x + 135., 206., 127., 32.),
            "Повторить",
            false,
            !self.redo.is_empty(),
        ) || keys && ui.input(|i| i.modifiers.command && i.key_pressed(Key::Y))
        {
            self.redo()
        }
        if self.selection.range.is_some() {
            if self.selection.panel(ui, x, c) {
                self.regenerate()
            }
            if self.selection.busy() {
                return Action::Wait;
            }
        } else if let Some(i) = self.state.selected {
            let b = self.state.blocks[i];
            text(
                ui,
                x,
                264.,
                15.,
                LIME,
                format!(
                    "#{}    {}    {} мс",
                    i + 1,
                    clock(c.times[b.start]),
                    ((c.times[b.end] - c.times[b.start]) * 1000.).round()
                ),
            );
            if let Effect::Insert(mut ins) = b.effect {
                text(
                    ui,
                    x,
                    294.,
                    15.,
                    WHITE,
                    format!("{}  /  из {}", ins.kind.name(), clock(c.times[ins.donor])),
                );
                if button(ui, rect(x, 312., 262., 32.), "Другой фрагмент", true, true)
                {
                    self.request_pick(Pick::Other(i), c, ui);
                    return Action::Wait;
                }
                if button(ui, rect(x, 353., 125., 32.), "К источнику", false, true) {
                    c.pause();
                    let _ = c.seek(c.times[ins.donor]);
                }
                if button(ui, rect(x + 132., 353., 130., 32.), "К паузе", false, true) {
                    c.pause();
                    let _ = c.seek(c.times[b.start]);
                }
                if button(
                    ui,
                    rect(x, 394., 125., 32.),
                    if ins.sound {
                        "Со звуком"
                    } else {
                        "Без звука"
                    },
                    ins.sound,
                    ins.kind != glitchbox::insert::Kind::Silent,
                ) {
                    ins.sound = !ins.sound;
                }
                if button(
                    ui,
                    rect(x + 132., 394., 130., 32.),
                    if ins.extend {
                        "Удлинить"
                    } else {
                        "Внутри паузы"
                    },
                    ins.extend,
                    ins.fits,
                ) {
                    ins.extend = !ins.extend;
                }
                if b.effect != Effect::Insert(ins) {
                    let old = self.state.clone();
                    self.state.blocks[i].effect = Effect::Insert(ins);
                    self.remember(old);
                }
            } else {
                for (row, (label, part)) in [
                    ("Сдвиг", Part::Body),
                    ("Начало", Part::Start),
                    ("Конец", Part::End),
                ]
                .into_iter()
                .enumerate()
                {
                    let y = 286. + row as f32 * 39.;
                    text(ui, x, y + 15., 14., WHITE, label);
                    for (n, d) in [-1, 1].into_iter().enumerate() {
                        if button(
                            ui,
                            rect(x + 106. + 80. * n as f32, y, 75., 30.),
                            if d < 0 { "-1 кадр" } else { "+1 кадр" },
                            false,
                            true,
                        ) {
                            self.change(part, d, c.times.len() - 1);
                            let block = self.state.blocks[i];
                            c.pause();
                            let _ = c.seek(
                                c.times[if matches!(part, Part::End) {
                                    block.end - 1
                                } else {
                                    block.start
                                }],
                            );
                        }
                    }
                }
                text(
                    ui,
                    x,
                    420.,
                    14.,
                    WHITE,
                    if b.effect == Effect::Reverse {
                        "Циклы"
                    } else {
                        "Копии"
                    },
                );
                for n in 1..=5 {
                    if button(
                        ui,
                        rect(x + 67. + (n - 1) as f32 * 40., 404., 35., 31.),
                        &n.to_string(),
                        b.copies == n,
                        true,
                    ) {
                        let old = self.state.clone();
                        self.state.blocks[i].copies = n;
                        self.remember(old);
                    }
                }
            }
            if button(ui, rect(x, 449., 262., 32.), "Удалить блок", false, true)
                || keys && ui.input(|i| i.key_pressed(Key::Delete))
            {
                self.delete()
            }
        } else {
            if insert {
                text(
                    ui,
                    x,
                    259.,
                    13.,
                    MUTED,
                    "Выберите один или несколько режимов",
                );
                effects::modes(ui, x, 276., &mut self.selection.settings.insert);
                text(ui, x, 398., 14., WHITE, "Для замены выберите блок.");
                text(ui, x, 422., 13., MUTED, "Красный блок отмечает паузу.");
            } else {
                for (j, s) in [
                    "Щёлкните по цветному блоку,",
                    "чтобы выбрать его. Тяните за центр",
                    "для сдвига, за белые края для",
                    "изменения длины.",
                ]
                .iter()
                .enumerate()
                {
                    text(ui, x, 283. + j as f32 * 23., 14., MUTED, s)
                }
            }
        }
        if !self.selection.message.is_empty() && self.selection.range.is_none() {
            text(ui, x, 491., 13., LIME, &self.selection.message);
        }
        if button(
            ui,
            rect(x, h - 128., 262., 33.),
            "Выйти без правок",
            false,
            true,
        ) {
            return Action::Discard;
        }
        if button(ui, rect(x, h - 86., 262., 44.), "Применить", true, true) {
            return Action::Apply;
        }
        Action::Wait
    }
}
pub(super) fn frame(t: &[f64], s: f64) -> usize {
    let k = t.partition_point(|&v| v < s).min(t.len() - 1);
    if k > 0 && (t[k - 1] - s).abs() < (t[k] - s).abs() {
        k - 1
    } else {
        k
    }
}
impl State {
    fn adjust(&mut self, part: Part, delta: isize, last: usize) {
        let Some(i) = self.selected else { return };
        let lo = if i == 0 { 0 } else { self.blocks[i - 1].end };
        let hi = self.blocks.get(i + 1).map_or(last, |b| b.start);
        let b = &mut self.blocks[i];
        let (lo, hi) = if b.effect == Effect::Micro && !matches!(part, Part::Body) {
            (lo.max(b.end.saturating_sub(2)), hi.min(b.start + 2))
        } else {
            (lo, hi)
        };
        match part {
            Part::Start => b.start = b.start.saturating_add_signed(delta).clamp(lo, b.end - 1),
            Part::End => b.end = b.end.saturating_add_signed(delta).clamp(b.start + 1, hi),
            Part::Body => {
                let len = b.end - b.start;
                b.start = b.start.saturating_add_signed(delta).clamp(lo, hi - len);
                b.end = b.start + len;
            }
        }
    }
}
#[test]
fn edit_bounds_and_history() {
    let mut e = Editor::default();
    let t: Vec<_> = (0..=50).map(|i| i as f64 / 25.).collect();
    e.add(&t, 0.);
    e.add(&t, 1.);
    e.change(Part::Body, -99, 50);
    assert_eq!(e.state.blocks[1].start, 4);
    e.change(Part::End, 99, 50);
    assert_eq!(e.state.blocks[1].end, 50);
    e.change(Part::Start, 99, 50);
    assert_eq!(e.state.blocks[1].start, 49);
    e.delete();
    e.undo();
    assert_eq!(e.state.blocks.len(), 2);
    e.redo();
    assert_eq!(e.state.blocks.len(), 1);
    e.undo();
    e.change(Part::Start, -5, 50);
    assert!(e.redo.is_empty());
    e.add(&t, 1.98);
    assert_eq!(e.state.blocks.len(), 2);
}
