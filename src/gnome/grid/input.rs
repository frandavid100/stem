//! Ratón y teclado sobre la cuadrícula.
use super::objects::Contains;
use super::outline::Toggle;
use super::paint::{filter_button_rect, filter_buttons, handle_rect};
use super::*;
use serde_json::json;
use stem::{
    core::addr::col_to_letters,
    engine::{Selection, selection::jump},
    model::Underline,
    reach,
};

#[derive(Default)]
pub(super) enum Drag {
    #[default]
    None,
    Cells,
    Cols(u32),
    Rows(u32),
    /// Cambia el tamaño de una columna o de una fila. `lines` es la hoja como quedaría al soltar.
    Resize { cols: bool, line: u32, grab: f64, before: f64, now: f64, lines: Option<Rc<Lines>> },
    Fill { source: RangeRef, target: RangeRef },
    /// Lleva las celdas a otro sitio, cogidas por el borde. `press` es la celda bajo el puntero.
    Move { source: RangeRef, press: CellRef, target: RangeRef },
    /// Señala un rango para una fórmula, desde la celda, columna o fila donde se empezó.
    Point(RangeRef),
    /// `line` dice, al llevar el extremo de una línea, si se ha cruzado con el otro a lo ancho y a lo alto.
    Object { object: ObjRef, side: (i8, i8), from: (f64, f64), start: Rect, now: Rect, line: Option<(bool, bool)> },
}

/// Hacia dónde mueve una tecla de flecha.
pub(super) fn arrow(key: gdk::Key) -> Option<(i64, i64)> {
    use gdk::Key;
    Some(match key {
        Key::Up | Key::KP_Up => (-1, 0),
        Key::Down | Key::KP_Down => (1, 0),
        Key::Left | Key::KP_Left => (0, -1),
        Key::Right | Key::KP_Right => (0, 1),
        _ => return None,
    })
}

/// Qué hay debajo del puntero.
enum Spot {
    Corner,
    /// Las franjas de los grupos, con el botón que haya debajo.
    Outline(Option<Toggle>),
    Col(u32),
    Row(u32),
    ColEdge(u32),
    RowEdge(u32),
    FillHandle,
    /// El borde de la selección, sobre esta celda.
    Border(CellRef),
    Handle(ObjRef, (i8, i8)),
    Object(ObjRef),
    Filter(CellRef, Rect),
    /// El botón de la lista de la celda activa.
    List(CellRef),
    Cell(CellRef),
}

impl Grid {
    pub(super) fn resized_lines(&self) -> Option<Rc<Lines>> {
        match &*self.imp().drag.try_borrow().ok()? {
            Drag::Resize { lines, .. } => lines.clone(),
            _ => None,
        }
    }
    pub(super) fn fill_target(&self) -> Option<RangeRef> {
        match *self.imp().drag.borrow() {
            Drag::Fill { target, .. } => Some(target),
            Drag::Move { source, target, .. } if source != target => Some(target),
            _ => None,
        }
    }
    pub(super) fn dragged_object(&self) -> Option<Rect> {
        match *self.imp().drag.borrow() {
            Drag::Object { now, .. } => Some(now),
            _ => None,
        }
    }

    /// La línea que se arrastra pasa a subir en vez de bajar, o al revés.
    pub(super) fn turned_over(&self) -> bool {
        matches!(*self.imp().drag.borrow(), Drag::Object { line: Some((across, down)), .. } if across != down)
    }

    pub(super) fn setup_input(&self) {
        let click = gtk::GestureClick::builder().button(gdk::BUTTON_PRIMARY).build();
        click.connect_pressed(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |gesture, n, x, y| grid.press(n, x, y, gesture.current_event_state())
        ));
        click.connect_released(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |_, _, _, _| {
                if let Some(link) = grid.imp().link.take().filter(|_| !grid.imp().dragged.get()) {
                    grid.emit(Event::OpenLink(link));
                }
            }
        ));
        self.add_controller(click);

        let drag = gtk::GestureDrag::new();
        drag.connect_drag_update(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |gesture, dx, dy| {
                if let Some((x, y)) = gesture.start_point() {
                    grid.drag_to(x + dx, y + dy);
                }
            }
        ));
        drag.connect_drag_end(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |_, _, _| grid.drop_drag()
        ));
        drag.connect_cancel(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |_, _| {
                grid.imp().drag.take();
                grid.queue_draw();
            }
        ));
        self.add_controller(drag);

        let menu = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
        menu.connect_pressed(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |gesture, _, x, y| {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                grid.open_menu(x, y);
            }
        ));
        self.add_controller(menu);
        let long = gtk::GestureLongPress::builder().touch_only(true).build();
        long.connect_pressed(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |_, x, y| grid.open_menu(x, y)
        ));
        self.add_controller(long);

        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |_, x, y| {
                grid.imp().pointer.set((x, y));
                grid.set_cursor_from_name(Some(grid.cursor_name(x, y)));
            }
        ));
        self.add_controller(motion);

        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
        scroll.connect_scroll(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |controller, _, dy| {
                if !controller.current_event_state().contains(posy_ui::keys::COMMAND) {
                    return glib::Propagation::Proceed;
                }
                let zoom = grid.read(|d| d.sheet().zoom).unwrap_or(100) as f64;
                grid.set_zoom(zoom - dy.signum() * 10.0);
                glib::Propagation::Stop
            }
        ));
        self.add_controller(scroll);

        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |controller, key, _, state| {
                if grid.is_editing() {
                    return glib::Propagation::Proceed;
                }
                let writes = posy_ui::keys::writes(crate::gnome::without_altgr(state));
                if grid.key(key, crate::gnome::key_state(key, state)) {
                    return glib::Propagation::Stop;
                }
                let dead = key.name().is_some_and(|n| n.starts_with("dead_") || n == "Multi_key");
                let letter = dead || key.to_unicode().is_some_and(|c| !c.is_control());
                if !letter || !writes {
                    return glib::Propagation::Proceed;
                }
                if grid.write_in_shape(None) {
                    if grid.is_writing() {
                        controller.forward(&grid.imp().writer);
                    }
                    return glib::Propagation::Stop;
                }
                // La primera tecla la escribe el propio editor, con su método de entrada.
                grid.start_edit(Mode::Enter, true);
                if grid.is_editing() && (!matches!(key, gdk::Key::KP_Decimal | gdk::Key::KP_Separator) || !grid.editor_key(key, state, true)) {
                    controller.forward(&grid.imp().editor);
                }
                glib::Propagation::Stop
            }
        ));
        self.add_controller(keys);
    }

    pub fn set_zoom(&self, percent: f64) {
        self.run("view.zoom", json!({"percent": percent.clamp(25.0, 400.0).round() as u32}));
    }

    fn spot(&self, x: f64, y: f64) -> Option<Spot> {
        let g = self.geometry()?;
        let near = |a: f64, b: f64| (a - b).abs() <= 4.0;
        if x < g.gutter.0 || y < g.gutter.1 {
            return Some(Spot::Outline(self.toggle_at(&g, x, y)));
        }
        if x < g.head.0 && y < g.head.1 {
            return Some(Spot::Corner);
        }
        if y < g.head.1 {
            let col = g.col_at(x);
            return Some(if near(x, g.x_end(col)) {
                Spot::ColEdge(col)
            } else if col > 0 && near(x, g.x(col)) && x > g.head.0 + 4.0 {
                Spot::ColEdge(col - 1)
            } else {
                Spot::Col(col)
            });
        }
        if x < g.head.0 {
            let row = g.row_at(y);
            return Some(if near(y, g.y_end(row)) {
                Spot::RowEdge(row)
            } else if row > 0 && near(y, g.y(row)) && y > g.head.1 + 4.0 {
                Spot::RowEdge(row - 1)
            } else {
                Spot::Row(row)
            });
        }
        if let Some(object) = self.imp().object.get()
            && let Some(r) = self.object_rect(object)
            && let Some((side, _)) = self.grips(object, &r).into_iter().find(|(_, h)| h.expand_contains(x, y))
        {
            return Some(Spot::Handle(object, side));
        }
        if let Some((cell, r)) = self.read(|d| self.list_button(&g, d)).flatten()
            && r.expand_contains(x, y)
        {
            return Some(Spot::List(cell));
        }
        if let Some((object, _)) = self.object_at(x, y) {
            return Some(Spot::Object(object));
        }
        let cell = g.cell_at(x, y);
        self.read(|d| {
            let ranges = &d.selection().ranges;
            if !self.is_editing() && ranges.len() == 1 && handle_rect(&g, ranges[0]).expand_contains(x, y) {
                return Spot::FillHandle;
            }
            for (c, _) in filter_buttons(d.sheet()) {
                if c == cell {
                    let r = filter_button_rect(&g, d.sheet(), c);
                    if r.expand_contains(x, y) {
                        return Spot::Filter(c, r);
                    }
                }
            }
            if !self.is_editing() && ranges.len() == 1 && on_border(&g.rect(ranges[0]), x, y) {
                return Spot::Border(cell);
            }
            Spot::Cell(cell)
        })
    }

    pub(super) fn link(&self, cell: CellRef) -> Option<stem::model::Hyperlink> {
        self.read(|d| d.sheet().hyperlinks.get(&cell).cloned()).flatten()
    }

    fn cursor_name(&self, x: f64, y: f64) -> &'static str {
        match self.spot(x, y) {
            Some(Spot::Cell(_) | Spot::Border(_) | Spot::FillHandle | Spot::Filter(..)) if self.imp().painting.get() => "crosshair",
            Some(Spot::ColEdge(_)) => "col-resize",
            Some(Spot::RowEdge(_)) => "row-resize",
            Some(Spot::Outline(Some(_))) => "pointer",
            Some(Spot::FillHandle) => "crosshair",
            Some(Spot::Object(_) | Spot::Border(_)) => "move",
            Some(Spot::Handle(object, _)) if self.line_slope(object).is_some() => "crosshair",
            Some(Spot::Handle(_, side)) => match side {
                (0, _) => "ns-resize",
                (_, 0) => "ew-resize",
                (a, b) if a == b => "nwse-resize",
                _ => "nesw-resize",
            },
            Some(Spot::Cell(c)) if self.link(c).is_some() => "pointer",
            Some(Spot::Cell(_)) => "cell",
            _ => "default",
        }
    }

    /// Cambia la selección sin pasar por un comando: ocurre en cada movimiento del ratón.
    pub(super) fn select(&self, change: impl FnOnce(&mut Selection, &Sheet)) {
        let Some(doc) = self.doc() else { return };
        {
            let mut doc = doc.borrow_mut();
            let Some(state) = doc.session.active_mut() else { return };
            let wb = state.wb.clone();
            let Some(sheet) = wb.active() else { return };
            let before = state.selection.clone();
            change(&mut state.selection, sheet);
            state.selection.expand_merges(sheet);
            if before == state.selection && self.imp().object.get().is_none() {
                return;
            }
        }
        self.imp().object.set(None);
        self.load_text();
        self.show_hint();
        self.describe();
        self.queue_draw();
        self.emit(Event::Changed);
    }

    fn press(&self, n: i32, x: f64, y: f64, state: gdk::ModifierType) {
        let imp = self.imp();
        if self.in_writer(x, y) {
            return;
        }
        if imp.editor.is_visible() && imp.editor.compute_bounds(self).is_some_and(|r| r.contains_point(&gtk::graphene::Point::new(x as f32, y as f32))) {
            return;
        }
        let (shift, ctrl) = (state.contains(gdk::ModifierType::SHIFT_MASK), state.contains(posy_ui::keys::COMMAND));
        let Some(mut spot) = self.spot(x, y) else { return };
        // Pulsar dos veces, o con Mayús o Ctrl, es para la celda aunque se acierte en el borde.
        if let Spot::Border(cell) = spot
            && (n > 1 || shift || ctrl)
        {
            spot = Spot::Cell(cell);
        }
        // Eligiendo las celdas que toman un formato, todo lo que hay en ellas es para elegirlas.
        let painting = imp.painting.get();
        if painting
            && matches!(spot, Spot::Border(_) | Spot::FillHandle | Spot::Filter(..))
            && let Some(g) = self.geometry()
        {
            spot = Spot::Cell(g.cell_at(x, y));
        }
        if self.is_editing() {
            if self.can_point() {
                let range = match spot {
                    Spot::Cell(c) | Spot::Filter(c, _) => Some(self.merged(c)),
                    Spot::Col(c) => Some(full_cols(c, c)),
                    Spot::Row(r) => Some(full_rows(r, r)),
                    _ => None,
                };
                if let Some(range) = range {
                    // Con Mayús se amplía lo señalado, y con Ctrl se añade otro rango.
                    let from = if shift { self.pointed().map_or(range, RangeRef::cell) } else { range };
                    if ctrl {
                        self.point_another();
                    }
                    self.point_along(from, range.start);
                    imp.drag.replace(Drag::Point(from));
                    return;
                }
            }
            if !self.commit(false) {
                return;
            }
        }
        self.grab_focus();
        let drag = match spot {
            Spot::Corner => {
                self.run("edit.selectAll", json!({}));
                Drag::None
            }
            Spot::Outline(toggle) => {
                if let Some(toggle) = toggle {
                    self.toggle(toggle);
                }
                Drag::None
            }
            Spot::ColEdge(col) if n == 2 => {
                self.autofit(true, col);
                Drag::None
            }
            Spot::RowEdge(row) if n == 2 => {
                self.autofit(false, row);
                Drag::None
            }
            Spot::ColEdge(line) | Spot::RowEdge(line) => {
                let cols = matches!(spot, Spot::ColEdge(_));
                let Some(g) = self.geometry() else { return };
                let index = if cols { &g.lines.cols } else { &g.lines.rows };
                let before = index.start(line + 1) - index.start(line);
                Drag::Resize { cols, line, grab: if cols { x } else { y }, before, now: before, lines: None }
            }
            Spot::Col(col) => {
                let from = if shift { self.read(|d| d.selection().anchor.col).unwrap_or(col) } else { col };
                self.select_lines(full_cols(from, col), CellRef::new(0, from), ctrl);
                Drag::Cols(from)
            }
            Spot::Row(row) => {
                let from = if shift { self.read(|d| d.selection().anchor.row).unwrap_or(row) } else { row };
                self.select_lines(full_rows(from, row), CellRef::new(from, 0), ctrl);
                Drag::Rows(from)
            }
            Spot::FillHandle if n == 2 => {
                if let Some((source, target)) = self.read(|d| Some((d.selection().ranges[0], reach::fill_down(d.sheet(), d.selection().ranges[0])?))).flatten() {
                    self.fill(source, target);
                }
                Drag::None
            }
            Spot::Border(press) => {
                let source = self.read(|d| d.selection().ranges[0]).unwrap_or_default();
                Drag::Move { source, press, target: source }
            }
            Spot::FillHandle => {
                let source = self.read(|d| d.selection().ranges[0]).unwrap_or_default();
                Drag::Fill { source, target: source }
            }
            Spot::Handle(object, side) => {
                let Some(start) = self.object_rect(object) else { return };
                let line = self.line_slope(object).map(|_| (false, false));
                Drag::Object { object, side, from: (x, y), start, now: start, line }
            }
            Spot::Object(object) => {
                self.set_object(Some(object));
                self.emit(Event::Changed);
                if n == 2 && self.write_in_shape(None) {
                    return;
                }
                let Some(start) = self.object_rect(object) else { return };
                Drag::Object { object, side: (0, 0), from: (x, y), start, now: start, line: None }
            }
            Spot::Filter(cell, r) => {
                self.emit(Event::Filter(cell, whole(&r)));
                Drag::None
            }
            Spot::List(cell) => {
                self.emit(Event::List(cell, self.active_rectangle()));
                Drag::None
            }
            Spot::Cell(cell) => {
                // Como en Excel, un clic abre el enlace al soltar; arrastrando o con el teclado solo se selecciona.
                imp.link.replace(self.link(cell).filter(|_| n == 1 && !shift && !painting).map(|l| l.target));
                if ctrl && imp.link.borrow().is_some() {
                    return;
                }
                if n == 2 {
                    self.start_edit(Mode::Edit, false);
                    return;
                }
                self.select(|s, _| {
                    if shift {
                        s.extend_to(cell);
                    } else if ctrl {
                        s.ranges.push(RangeRef::cell(cell));
                        (s.active, s.anchor) = (cell, cell);
                    } else {
                        *s = Selection::at(cell);
                    }
                });
                Drag::Cells
            }
        };
        imp.dragged.set(false);
        imp.drag.replace(drag);
    }

    fn select_lines(&self, range: RangeRef, active: CellRef, add: bool) {
        self.select(|s, _| {
            if add {
                s.ranges.push(range);
            } else {
                s.ranges = vec![range];
            }
            (s.active, s.anchor) = (active, active);
        });
    }

    fn autofit(&self, cols: bool, line: u32) {
        let lines = self.selected_lines(cols, line);
        if cols {
            self.run("home.autofitColumnWidth", json!({"cols": lines}));
        } else {
            self.run("home.autofitRowHeight", json!({"rows": lines}));
        }
    }

    /// Las columnas (o filas) enteras seleccionadas, si `line` es una de ellas; si no, solo ella.
    fn selected_lines(&self, cols: bool, line: u32) -> String {
        let name = |a: u32, b: u32| if cols { format!("{}:{}", col_to_letters(a), col_to_letters(b)) } else { format!("{}:{}", a + 1, b + 1) };
        let ends = |r: &RangeRef| if cols { (r.start.col, r.end.col) } else { (r.start.row, r.end.row) };
        let ranges = self.read(|d| d.selection().ranges.clone()).unwrap_or_default();
        let whole = ranges.iter().all(|r| if cols { r.is_full_cols() } else { r.is_full_rows() });
        if whole && ranges.iter().map(ends).any(|(a, b)| a <= line && line <= b) {
            return ranges.iter().map(ends).map(|(a, b)| name(a, b)).collect::<Vec<_>>().join(",");
        }
        name(line, line)
    }

    fn drag_to(&self, x: f64, y: f64) {
        let imp = self.imp();
        imp.pointer.set((x, y));
        let Some(g) = self.geometry() else { return };
        let cell = g.cell_at(x.clamp(g.head.0, g.size.0), y.clamp(g.head.1, g.size.1));
        let mut scrolls = true;
        let mut drag = imp.drag.borrow_mut();
        match &mut *drag {
            Drag::None => return,
            Drag::Cells => {
                drop(drag);
                if self.read(|d| d.selection().moving_end()) != Some(cell) {
                    imp.dragged.set(true);
                }
                self.select(|s, _| s.extend_to(cell));
            }
            Drag::Cols(from) => {
                let range = full_cols(*from, cell.col);
                drop(drag);
                self.select(|s, _| if let Some(last) = s.ranges.last_mut() { *last = range });
            }
            Drag::Rows(from) => {
                let range = full_rows(*from, cell.row);
                drop(drag);
                self.select(|s, _| if let Some(last) = s.ranges.last_mut() { *last = range });
            }
            Drag::Point(from) => {
                let from = *from;
                drop(drag);
                self.point_along(from, cell);
            }
            Drag::Resize { cols, line, grab, before, now, lines } => {
                scrolls = false;
                let size = (*before + (if *cols { x } else { y } - *grab) / g.z).max(0.0).round();
                // Un temblor al pulsar no cambia nada.
                if size != *now && (lines.is_some() || (size - *before).abs() * g.z > 1.0) {
                    *now = size;
                    *lines = self.read(|d| Rc::new(Lines::resized(d.wb(), d.sheet_index(), d.sheet(), *cols, *line, size as f32)));
                }
            }
            Drag::Fill { source, target } => {
                *target = stretch(*source, cell);
                drop(drag);
            }
            Drag::Move { source, press, target } => {
                *target = carry(*source, *press, cell);
                drop(drag);
            }
            Drag::Object { object, side, from, start, now, line } => {
                scrolls = false;
                let (dx, dy) = ((x - from.0) as f32, (y - from.1) as f32);
                if line.is_some() {
                    let (to, crossed) = Self::stretch_line(start, *side, dx, dy);
                    (*now, *line) = (to, Some(crossed));
                    drop(drag);
                    return self.queue_draw();
                }
                let (mut x0, mut y0, mut x1, mut y1) = (start.x(), start.y(), start.x() + start.width(), start.y() + start.height());
                if *side == (0, 0) {
                    (x0, x1, y0, y1) = (x0 + dx, x1 + dx, y0 + dy, y1 + dy);
                    let (over_x, over_y) = ((g.head.0 as f32 - g.scroll.0 as f32 - x0).max(0.0), (g.head.1 as f32 - g.scroll.1 as f32 - y0).max(0.0));
                    (x0, x1, y0, y1) = (x0 + over_x, x1 + over_x, y0 + over_y, y1 + over_y);
                }
                match side.0 {
                    -1 => x0 = (x0 + dx).min(x1 - 12.0),
                    1 => x1 = (x1 + dx).max(x0 + 12.0),
                    _ => {}
                }
                match side.1 {
                    -1 => y0 = (y0 + dy).min(y1 - 12.0),
                    1 => y1 = (y1 + dy).max(y0 + 12.0),
                    _ => {}
                }
                // Una imagen no se deforma al tirar de una esquina, como en Excel; un gráfico sí cambia de forma.
                if object.kind == stem::model::ObjKind::Image && side.0 != 0 && side.1 != 0 && start.width() > 0.0 && start.height() > 0.0 {
                    let scale = ((x1 - x0) / start.width()).max((y1 - y0) / start.height());
                    let (w, h) = (start.width() * scale, start.height() * scale);
                    if side.0 < 0 { x0 = x1 - w } else { x1 = x0 + w }
                    if side.1 < 0 { y0 = y1 - h } else { y1 = y0 + h }
                }
                *now = Rect::new(x0, y0, x1 - x0, y1 - y0);
            }
        }
        self.queue_draw();
        if scrolls {
            self.autoscroll();
        }
    }

    /// Señala de `from` a `to`; si se empezó en una cabecera, columnas o filas enteras.
    fn point_along(&self, from: RangeRef, to: CellRef) {
        let range = if from.is_full_cols() {
            full_cols(from.start.col, to.col)
        } else if from.is_full_rows() {
            full_rows(from.start.row, to.row)
        } else if from.contains(to) {
            from
        } else {
            RangeRef::new(from.start, to)
        };
        self.point_to(range, from.start, to);
    }

    /// Al arrastrar hasta fuera de la hoja, sigue desplazándola.
    fn autoscroll(&self) {
        let imp = self.imp();
        if imp.autoscroll.borrow().is_some() || self.beyond() == (0.0, 0.0) {
            return;
        }
        let weak = self.downgrade();
        let source = glib::timeout_add_local(std::time::Duration::from_millis(30), move || {
            let Some(grid) = weak.upgrade() else { return glib::ControlFlow::Break };
            let (dx, dy) = grid.beyond();
            if (dx, dy) == (0.0, 0.0) || matches!(*grid.imp().drag.borrow(), Drag::None) {
                grid.imp().autoscroll.take();
                return glib::ControlFlow::Break;
            }
            for (a, by) in [(grid.hadj(), dx), (grid.vadj(), dy)] {
                if let Some(a) = a {
                    if a.value() + by + a.page_size() > a.upper() {
                        a.set_upper(a.upper() + by.abs() * 20.0);
                    }
                    a.set_value(a.value() + by);
                }
            }
            let (x, y) = grid.imp().pointer.get();
            grid.drag_to(x, y);
            glib::ControlFlow::Continue
        });
        imp.autoscroll.replace(Some(source));
    }

    fn beyond(&self) -> (f64, f64) {
        let Some(g) = self.geometry() else { return (0.0, 0.0) };
        let (x, y) = self.imp().pointer.get();
        let over = |v: f64, from: f64, to: f64| (if v < from { v - from } else if v > to { v - to } else { 0.0 } * 0.6).clamp(-60.0, 60.0);
        let (dx, dy) = (over(x, g.head.0, g.size.0 - 2.0), over(y, g.head.1, g.size.1 - 2.0));
        // Por las cabeceras, la hoja solo se desplaza a lo largo de ellas.
        match &*self.imp().drag.borrow() {
            Drag::Cols(_) => (dx, 0.0),
            Drag::Rows(_) => (0.0, dy),
            Drag::Point(r) if r.is_full_cols() => (dx, 0.0),
            Drag::Point(r) if r.is_full_rows() => (0.0, dy),
            _ => (dx, dy),
        }
    }

    fn drop_drag(&self) {
        let Some(g) = self.geometry() else { return };
        match self.imp().drag.take() {
            Drag::Cells | Drag::Cols(_) | Drag::Rows(_) if self.imp().painting.get() => self.paint_format(),
            Drag::Resize { cols: true, line, before, now, .. } if now != before => {
                self.run("home.columnWidth", json!({"cols": self.selected_lines(true, line), "width": now}));
            }
            Drag::Resize { cols: false, line, before, now, .. } if now != before => {
                self.run("home.rowHeight", json!({"rows": self.selected_lines(false, line), "height": now}));
            }
            Drag::Fill { source, target } if source != target => {
                self.fill(source, target);
            }
            // Un clic en el borde sin arrastrar es un clic en la celda.
            Drag::Move { source, press, target } if source == target => self.select(|s, _| *s = Selection::at(press)),
            Drag::Move { source, target, .. } => self.move_cells(source, target.start, false),
            Drag::Object { object, start, now, line, .. } if start != now => {
                let cell = g.cell_at((now.x() as f64).max(g.head.0), (now.y() as f64).max(g.head.1));
                let place = json!({
                    "kind": object.kind.name(), "id": object.id, "at": cell.a1(),
                    "dx": (now.x() as f64 - g.x(cell.col)) / g.z, "dy": (now.y() as f64 - g.y(cell.row)) / g.z,
                    "width": now.width() as f64 / g.z, "height": now.height() as f64 / g.z,
                });
                if let Some((crossed, doc)) = line.zip(self.doc()) {
                    let result = doc.borrow_mut().move_line(object.id, place, crossed);
                    self.report(result);
                } else {
                    self.run("object.move", place);
                }
            }
            _ => self.queue_draw(),
        }
    }

    fn fill(&self, source: RangeRef, target: RangeRef) {
        let Some(doc) = self.doc() else { return };
        let result = doc.borrow_mut().auto_fill(source, target);
        if let Err(e) = result {
            self.emit(Event::Error(e));
        }
        self.refresh();
        self.emit(Event::Changed);
    }

    /// Suelta en `to` las celdas de `from`. Si allí hay datos, pregunta antes.
    pub fn move_cells(&self, from: RangeRef, to: CellRef, overwrite: bool) {
        let Some(doc) = self.doc() else { return };
        let result = doc.borrow_mut().move_cells(from, to, overwrite);
        match result {
            Ok(true) => self.set_copied(false),
            Ok(false) => self.emit(Event::Overwrite(from, to)),
            Err(e) => self.emit(Event::Error(e)),
        }
        self.refresh();
        self.emit(Event::Changed);
    }

    fn open_menu(&self, x: f64, y: f64) {
        if self.is_editing() && !self.commit(false) {
            return;
        }
        self.grab_focus();
        match self.spot(x, y) {
            Some(Spot::Outline(_)) => return,
            Some(Spot::Object(o) | Spot::Handle(o, _)) => {
                self.set_object(Some(o));
                self.emit(Event::Changed);
            }
            Some(Spot::Cell(c) | Spot::Filter(c, _) | Spot::Border(c)) => {
                if !self.read(|d| d.selection().contains(c)).unwrap_or(true) || self.imp().object.get().is_some() {
                    self.select(|s, _| *s = Selection::at(c));
                }
            }
            Some(Spot::Col(c) | Spot::ColEdge(c)) => {
                if !self.read(|d| d.selection().ranges.iter().any(|r| r.is_full_cols() && r.start.col <= c && c <= r.end.col)).unwrap_or(true) {
                    self.select_lines(full_cols(c, c), CellRef::new(0, c), false);
                }
            }
            Some(Spot::Row(r) | Spot::RowEdge(r)) => {
                if !self.read(|d| d.selection().ranges.iter().any(|q| q.is_full_rows() && q.start.row <= r && r <= q.end.row)).unwrap_or(true) {
                    self.select_lines(full_rows(r, r), CellRef::new(r, 0), false);
                }
            }
            _ => {}
        }
        self.emit(Event::Context(x, y));
    }

    /// Pasa a otra celda después de escribir: por dentro de la selección si es de varias.
    pub(super) fn advance(&self, dr: i64, dc: i64) {
        self.select(|s, sheet| {
            if s.is_single_cell() || s.is_one_merged_cell(sheet) {
                *s = Selection::at(step(sheet, s.active, dr, dc));
            } else {
                s.cycle(dr + dc > 0, dc != 0);
            }
        });
        self.show_active();
    }

    /// Tab, a la celda de al lado. Se recuerda en qué columna se empezó.
    pub(super) fn tab(&self, back: bool) {
        let at = |grid: &Grid| grid.read(|d| d.selection().active).unwrap_or_default();
        let from = at(self);
        let first = self.imp().tabbed.get().filter(|(end, _)| *end == from).map_or(from.col, |(_, first)| first);
        self.advance(0, if back { -1 } else { 1 });
        self.imp().tabbed.set(Some((at(self), first)));
    }

    /// Intro, a la fila siguiente; si se ha venido con Tab, a la columna donde se empezó, como en Excel.
    pub(super) fn enter(&self, back: bool) {
        if let Some((end, first)) = self.imp().tabbed.take().filter(|_| !back)
            && self.read(|d| d.selection().is_single_cell() && d.selection().active == end).unwrap_or(false)
        {
            self.select(|s, _| *s = Selection::at(CellRef::new(end.row, first)));
        }
        self.advance(if back { -1 } else { 1 }, 0);
    }

    pub fn select_cell(&self, c: CellRef) {
        self.select(|s, _| *s = Selection::at(c));
    }

    /// Selecciona un gráfico y lo trae a la vista.
    pub fn show_object(&self, object: ObjRef) {
        let corners = self.read(|d| {
            let sheet = d.sheet();
            let a = sheet.object_anchor(object)?;
            let (x, y) = (sheet.col_left(a.cell.col) + (a.dx + a.width) as f64, sheet.row_top(a.cell.row) + (a.dy + a.height) as f64);
            Some((a.cell, CellRef::new(sheet.row_at(y), sheet.col_at(x))))
        });
        let Some((start, end)) = corners.flatten() else { return };
        self.set_object(Some(object));
        // Entero si cabe y, si no, desde su principio.
        self.scroll_to(end);
        self.scroll_to(start);
        self.queue_draw();
        self.emit(Event::Changed);
    }

    pub fn show_active(&self) {
        if let Some(c) = self.read(|d| d.selection().active) {
            self.scroll_to(c);
        }
    }

    fn move_to(&self, extend: bool, to: impl FnOnce(&Sheet, CellRef) -> CellRef) {
        let mut seen = CellRef::default();
        self.select(|s, sheet| {
            let from = if extend { s.moving_end() } else { s.active };
            seen = to(sheet, from);
            // Si se acaban las filas o columnas que se ven, en la última de ellas.
            let back = |to: u32, from: u32, hidden: &dyn Fn(u32) -> bool| if hidden(to) && to > from { (from..to).rev().find(|l| !hidden(*l)).unwrap_or(from) } else { to };
            seen = CellRef::new(back(seen.row, from.row, &|r| sheet.is_row_hidden(r)), back(seen.col, from.col, &|c| sheet.is_col_hidden(c)));
            if extend { s.extend_to(seen) } else { *s = Selection::at(seen) }
        });
        self.scroll_to(seen);
    }

    fn key(&self, key: gdk::Key, state: gdk::ModifierType) -> bool {
        use gdk::Key;
        let (shift, ctrl, alt) =
            (state.contains(gdk::ModifierType::SHIFT_MASK), state.contains(gdk::ModifierType::CONTROL_MASK), state.contains(gdk::ModifierType::ALT_MASK));
        if let Some(object) = self.imp().object.get() {
            match key {
                Key::Delete | Key::KP_Delete | Key::BackSpace => {
                    self.run("object.delete", json!({"kind": object.kind.name(), "id": object.id}));
                    return true;
                }
                Key::Escape => {
                    self.clear_object();
                    self.emit(Event::Changed);
                    return true;
                }
                Key::Tab | Key::KP_Tab | Key::ISO_Left_Tab if !ctrl => {
                    self.step_object(shift || key == Key::ISO_Left_Tab);
                    return true;
                }
                _ => {}
            }
            if let (Some((dr, dc)), Some(a)) = (arrow(key), self.read(|d| d.sheet().object_anchor(object)).flatten()) {
                let by = if ctrl { 1.0 } else { 8.0 };
                self.run(
                    "object.move",
                    json!({"kind": object.kind.name(), "id": object.id, "at": a.cell.a1(), "dx": a.dx + dc as f32 * by, "dy": a.dy + dr as f32 * by}),
                );
                return true;
            }
        }
        if let Some((dr, dc)) = arrow(key) {
            if alt && shift && !ctrl {
                // Como en Excel: a la derecha agrupa y a la izquierda desagrupa.
                match dc {
                    1 => self.group_selection(true),
                    -1 => self.group_selection(false),
                    _ => return false,
                }
                return true;
            }
            if alt {
                return self.open_filter_here(dr);
            }
            if ctrl {
                self.move_to(shift, |sheet, c| jump(sheet, c, dr, dc));
            } else if shift {
                self.select(|s, sheet| s.extend_by(sheet, dr, dc));
                if let Some(c) = self.read(|d| d.selection().moving_end()) {
                    self.scroll_to(c);
                }
            } else {
                self.move_to(false, |sheet, c| step(sheet, c, dr, dc));
            }
            return true;
        }
        let page = || {
            let g = self.geometry()?;
            let v = self.vadj()?;
            Some(((v.page_size() / (20.0 * g.z)) as i64 - 1).max(1))
        };
        match key {
            Key::Page_Up | Key::Page_Down | Key::KP_Page_Up | Key::KP_Page_Down => {
                let by = if matches!(key, Key::Page_Up | Key::KP_Page_Up) { -1 } else { 1 };
                if ctrl {
                    self.emit(Event::Turn(by as i32));
                } else {
                    let n = page().unwrap_or(20);
                    self.move_to(shift, |_, c| if alt { c.offset_clamped(0, by * n / 2) } else { c.offset_clamped(by * n, 0) });
                }
            }
            Key::Home | Key::KP_Home => self.move_to(shift, |sheet, c| {
                // Con filas o columnas inmovilizadas, Ctrl+Inicio va a la primera celda que se desplaza,
                // como en Excel: ir a A1, que siempre está a la vista, no movería la hoja.
                let (rows, cols) = sheet.freeze.unwrap_or_default();
                if ctrl { CellRef::new(rows, cols) } else { CellRef::new(c.row, 0) }
            }),
            Key::End | Key::KP_End => self.move_to(shift, |sheet, c| {
                let used = sheet.used_range().map_or(CellRef::default(), |r| r.end);
                if ctrl { used } else { CellRef::new(c.row, used.col) }
            }),
            Key::Tab | Key::KP_Tab | Key::ISO_Left_Tab if !ctrl => self.tab(shift || key == Key::ISO_Left_Tab),
            Key::Return | Key::KP_Enter if !ctrl && !alt && !shift && self.imp().painting.get() => self.paint_format(),
            // Con algo recién copiado aquí, Intro lo pega, como en Excel.
            Key::Return | Key::KP_Enter if !ctrl && !alt && !shift && self.imp().copied.borrow().is_some() && self.clipboard().is_local() => self.paste(false),
            Key::Return | Key::KP_Enter if !ctrl && !alt => self.enter(shift),
            Key::equal | Key::KP_Equal if alt && !ctrl => {
                self.run("formulas.autoSum", json!({"function": "SUM"}));
            }
            // Escribiendo una fórmula, F4 cambia sus referencias.
            Key::F4 if !shift && !ctrl && !alt => {
                let _ = WidgetExt::activate_action(self, "win.repeat", None);
            }
            Key::F2 if !shift => {
                if !self.write_in_shape(None) {
                    self.start_edit(Mode::Edit, false);
                }
            }
            Key::Delete | Key::KP_Delete if !ctrl => {
                self.run("edit.clearContents", json!({}));
            }
            // Como en Excel: vacía la celda y empieza a escribir.
            Key::BackSpace if !ctrl => self.start_edit(Mode::Enter, true),
            Key::Escape if self.imp().painting.get() => self.cancel_format(),
            Key::Escape => {
                self.run("edit.clearClipboard", json!({}));
                self.set_copied(false);
            }
            // Como en Excel. Después, Tab pasa al siguiente.
            Key::_5 | Key::KP_5 if ctrl && alt => self.step_object(false),
            Key::Menu => self.menu_here(),
            Key::F10 if shift => self.menu_here(),
            Key::space if ctrl && !shift => self.lines_of_selection(true),
            Key::space if shift && !ctrl => self.lines_of_selection(false),
            _ if ctrl && !alt => return self.shortcut(key, shift),
            _ => return false,
        }
        true
    }

    fn menu_here(&self) {
        if let Some(r) = self.selected_object().and_then(|o| self.object_rect(o)) {
            return self.emit(Event::Context((r.x() + r.width() / 2.0) as f64, (r.y() + r.height() / 2.0) as f64));
        }
        let r = self.active_rectangle();
        self.emit(Event::Context((r.x() + r.width() / 2) as f64, (r.y() + r.height()) as f64));
    }

    fn open_filter_here(&self, dr: i64) -> bool {
        let Some(g) = self.geometry() else { return false };
        let found = self.read(|d| {
            let c = d.selection().active;
            filter_buttons(d.sheet()).iter().any(|(b, _)| *b == c).then(|| (c, filter_button_rect(&g, d.sheet(), c)))
        });
        match found.flatten().filter(|_| dr == 1) {
            Some((c, r)) => {
                self.emit(Event::Filter(c, whole(&r)));
                true
            }
            None if dr == 1 => match self.read(|d| self.list_button(&g, d)).flatten() {
                Some((c, _)) => {
                    self.emit(Event::List(c, self.active_rectangle()));
                    true
                }
                None => false,
            },
            None => false,
        }
    }

    fn lines_of_selection(&self, cols: bool) {
        self.select(|s, _| {
            for r in &mut s.ranges {
                *r = if cols { full_cols(r.start.col, r.end.col) } else { full_rows(r.start.row, r.end.row) };
            }
        });
    }

    fn shortcut(&self, key: gdk::Key, shift: bool) -> bool {
        use gdk::Key;
        match key.to_lower() {
            Key::c if shift => {
                let _ = WidgetExt::activate_action(self, "win.copy-format", None);
            }
            Key::c | Key::Insert => self.copy(false),
            Key::x => self.copy(true),
            Key::v => self.paste(shift),
            Key::a => match self.read(|d| reach::around(d.sheet(), d.selection().active, &d.selection().ranges)).flatten() {
                Some(region) => self.select(|s, _| s.ranges = vec![region]),
                None => {
                    self.run("edit.selectAll", json!({}));
                }
            },
            Key::l if shift => {
                let _ = WidgetExt::activate_action(self, "win.filter", None);
            }
            Key::_1 | Key::KP_1 => {
                let _ = WidgetExt::activate_action(self, "win.number-format", None);
            }
            Key::semicolon => {
                self.start_edit(Mode::Enter, true);
                if self.is_editing() {
                    self.write_today();
                }
            }
            Key::d => {
                self.run("edit.fillDown", json!({}));
            }
            Key::r => {
                self.run("edit.fillRight", json!({}));
            }
            Key::b => {
                self.switch_font("home.bold");
            }
            Key::i => {
                self.switch_font("home.italic");
            }
            Key::u => {
                self.switch_font("home.underline");
            }
            Key::z if shift => {
                self.run("edit.redo", json!({}));
            }
            Key::z => {
                self.run("edit.undo", json!({}));
            }
            Key::y => {
                self.run("edit.redo", json!({}));
            }
            _ => return false,
        }
        true
    }

    /// Pone o quita negrita, cursiva o subrayado y lo dice al lector de pantalla: en la celda no se oye.
    fn switch_font(&self, command: &str) {
        if !self.run(command, json!({})) {
            return;
        }
        let text = self.read(|d| {
            let font = &d.wb().styles.get(d.sheet().style_id(d.selection().active)).font;
            let (name, on) = match command {
                "home.bold" => (t!("Bold"), font.bold),
                "home.italic" => (t!("Italic"), font.italic),
                _ => (t!("Underline"), font.underline != Underline::None),
            };
            if on { t!("{name}: on", name = name) } else { t!("{name}: off", name = name) }
        });
        posy_ui::access::announce(self, &text.unwrap_or_default());
    }

    pub fn copy(&self, cut: bool) {
        self.cancel_format();
        let Some(doc) = self.doc() else { return };
        let result = doc.borrow_mut().run(if cut { "edit.cut" } else { "edit.copy" }, json!({"html": true}));
        match result {
            Ok(data) => {
                let part = |mime: &str, name: &str| data[name].as_str().map(|t| gdk::ContentProvider::for_bytes(mime, &glib::Bytes::from(t.as_bytes())));
                let text = data["text"].as_str().map(|t| gdk::ContentProvider::for_value(&t.to_value()));
                let parts: Vec<_> = [part("text/html", "html"), text].into_iter().flatten().collect();
                let _ = self.clipboard().set_content(Some(&gdk::ContentProvider::new_union(&parts)));
                self.set_copied(true);
                self.emit(Event::Changed);
            }
            Err(e) => self.emit(Event::Error(e)),
        }
    }

    /// Pega. Con `plain`, solo los valores, con el formato de las celdas de destino.
    pub fn paste(&self, plain: bool) {
        let grid = self.clone();
        glib::spawn_future_local(async move {
            let clipboard = grid.clipboard();
            let formats = clipboard.formats();
            let has_text = formats.contains_type(String::static_type()) || formats.contain_mime_type("text/plain;charset=utf-8");
            if !has_text && formats.contains_type(gdk::Texture::static_type()) {
                if let Ok(Some(texture)) = clipboard.read_texture_future().await {
                    use base64::Engine;
                    let data = base64::engine::general_purpose::STANDARD.encode(texture.save_to_png_bytes());
                    if grid.run("insert.picture", json!({"base64": data, "mime": "image/png"}))
                        && let Some(id) = grid.read(|d| d.sheet().images.last().map(|i| i.id)).flatten()
                    {
                        grid.show_object(ObjRef::new(stem::model::ObjKind::Image, id));
                    }
                }
                return;
            }
            let text = clipboard.read_text_future().await.ok().flatten();
            let mut html = None;
            // Lo copiado en Stem se pega con sus valores enteros, no como se ven.
            let own = |d: &Document| text.as_ref().zip(d.session.clipboard.as_ref()).is_some_and(|(t, c)| c.text.trim_end_matches(['\r', '\n']) == t.trim_end_matches(['\r', '\n']));
            if plain && grid.read(own).unwrap_or(false) {
                grid.run("edit.pasteSpecial", json!({"what": "values"}));
                grid.set_copied(false);
                return;
            }
            if !plain
                && formats.contain_mime_type("text/html")
                && let Ok((stream, _)) = clipboard.read_future(&["text/html"], glib::Priority::DEFAULT).await
            {
                let out = gtk::gio::MemoryOutputStream::new_resizable();
                let flags = gtk::gio::OutputStreamSpliceFlags::CLOSE_SOURCE | gtk::gio::OutputStreamSpliceFlags::CLOSE_TARGET;
                if out.splice_future(&stream, flags, glib::Priority::DEFAULT).await.is_ok() {
                    html = String::from_utf8(out.steal_as_bytes().to_vec()).ok();
                }
            }
            let mut params = json!({});
            if let Some(text) = text {
                params["text"] = text.as_str().into();
            }
            if let Some(html) = html {
                params["html"] = html.into();
            }
            grid.run("edit.paste", params);
            grid.set_copied(false);
        });
    }
}

fn whole(r: &Rect) -> gdk::Rectangle {
    gdk::Rectangle::new(r.x() as i32, r.y() as i32, r.width() as i32, r.height() as i32)
}

fn full_cols(a: u32, b: u32) -> RangeRef {
    RangeRef::new(CellRef::new(0, a), CellRef::new(MAX_ROWS - 1, b))
}
fn full_rows(a: u32, b: u32) -> RangeRef {
    RangeRef::new(CellRef::new(a, 0), CellRef::new(b, MAX_COLS - 1))
}

/// La celda siguiente que se ve: se salta lo oculto y sale entera de una celda combinada.
fn step(sheet: &Sheet, from: CellRef, dr: i64, dc: i64) -> CellRef {
    let area = sheet.merge_at(from).unwrap_or(RangeRef::cell(from));
    let edge = CellRef::new(if dr > 0 { area.end.row } else { area.start.row }, if dc > 0 { area.end.col } else { area.start.col });
    let edge = CellRef::new(if dr == 0 { from.row } else { edge.row }, if dc == 0 { from.col } else { edge.col });
    let mut at = edge;
    loop {
        match at.offset(dr, dc) {
            None => return from,
            Some(next) => at = next,
        }
        if !(dr != 0 && sheet.is_row_hidden(at.row) || dc != 0 && sheet.is_col_hidden(at.col)) {
            return sheet.merge_at(at).map_or(at, |m| m.start);
        }
    }
}

/// Si el puntero está sobre el borde de una selección. Más por fuera que por dentro, para no
/// estorbar al pulsar en la celda.
fn on_border(r: &Rect, x: f64, y: f64) -> bool {
    const OUT: f32 = 3.0;
    const IN: f32 = 2.0;
    let p = gtk::graphene::Point::new(x as f32, y as f32);
    r.inset_r(-OUT, -OUT).contains_point(&p) && !r.inset_r(IN, IN).contains_point(&p)
}

/// Dónde queda `source` al llevarlo, cogido por `press`, hasta `to`, sin salirse de la hoja.
fn carry(source: RangeRef, press: CellRef, to: CellRef) -> RangeRef {
    let along = |from: u32, size: u32, press: u32, to: u32, max: u32| (from as i64 + to as i64 - press.clamp(from, from + size - 1) as i64).clamp(0, (max - size) as i64) as u32;
    let row = along(source.start.row, source.height(), press.row, to.row, MAX_ROWS);
    let col = along(source.start.col, source.width(), press.col, to.col, MAX_COLS);
    RangeRef::new(CellRef::new(row, col), CellRef::new(row + source.height() - 1, col + source.width() - 1))
}

/// El rango que resulta de arrastrar el tirador de relleno: crece en una sola dirección.
fn stretch(source: RangeRef, to: CellRef) -> RangeRef {
    if source.contains(to) {
        return source;
    }
    let down = to.row as i64 - source.end.row as i64;
    let up = source.start.row as i64 - to.row as i64;
    let right = to.col as i64 - source.end.col as i64;
    let left = source.start.col as i64 - to.col as i64;
    let mut out = source;
    if down.max(up) >= right.max(left) {
        if down > 0 { out.end.row = to.row } else { out.start.row = to.row }
    } else if right > 0 {
        out.end.col = to.col;
    } else {
        out.start.col = to.col;
    }
    out
}
