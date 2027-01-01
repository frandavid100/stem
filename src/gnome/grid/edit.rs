//! Escribir en una celda. El texto está en un solo `TextBuffer`, que comparten el editor de la
//! celda y la barra de fórmulas.
use super::paint::REFERENCE_COLORS;
use super::*;
use stem::{core::addr::quote_sheet, engine::formula, formula_text, function_help, names, protect};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// Se ha empezado a escribir encima: las flechas confirman y pasan a otra celda.
    Enter,
    /// Se está corrigiendo lo que había: las flechas mueven el cursor.
    Edit,
}

pub(super) struct Edit {
    pub sheet: usize,
    pub cell: CellRef,
    pub mode: Mode,
    original: String,
    /// Se corrige lo que había, en vez de escribir otra cosa encima.
    kept: bool,
    point: Option<Point>,
}

/// La referencia que se está señalando con el ratón o las flechas: qué trozo del texto ocupa.
struct Point {
    start: i32,
    end: i32,
    anchor: CellRef,
    cursor: CellRef,
}

/// Un texto más largo se enseña recortado en la barra hasta que se empieza a editar: componerlo
/// entero en cada celda por la que se pasa bloquea la ventana.
const MAX_PREVIEW: usize = 4000;

#[derive(Default)]
pub(super) struct Completion {
    popover: RefCell<Option<gtk::Popover>>,
    list: gtk::ListBox,
    names: RefCell<Vec<String>>,
    /// Dónde empieza en el texto el nombre que se completa.
    start: Cell<i32>,
    /// Si tiene que verse. Aparece un poco después, cuando lo escrito ya está en su sitio.
    shown: Cell<bool>,
    /// La firma de la función en la que está el cursor.
    signature: gtk::Label,
    /// Lo que hace la función, o lo que se pide en el argumento.
    about: gtk::Label,
}

impl Completion {
    pub fn dispose(&self) {
        if let Some(popover) = self.popover.take() {
            popover.unparent();
        }
    }
    /// Si se está eligiendo en la lista. La explicación de una función no usa el teclado.
    fn open(&self) -> bool {
        self.list.get_visible() && self.shown.get()
    }
    fn explain(&self, text: Option<&str>) {
        self.about.set_label(text.unwrap_or_default());
        self.about.set_visible(text.is_some());
    }
    fn close(&self) {
        self.shown.set(false);
        if let Some(popover) = self.popover.borrow().as_ref() {
            popover.popdown();
        }
    }
    fn step(&self, by: i32) {
        let n = self.names.borrow().len() as i32;
        let at = self.list.selected_row().map_or(0, |r| r.index());
        if n > 0 {
            self.list.select_row(self.list.row_at_index((at + by).rem_euclid(n)).as_ref());
        }
    }
}

thread_local! {
    static EDITOR_CSS: gtk::CssProvider = {
        let css = gtk::CssProvider::new();
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
        }
        css
    };
}

impl Grid {
    pub(super) fn setup_editor(&self) {
        let imp = self.imp();
        let editor = &imp.editor;
        editor.add_css_class("cell-editor");
        editor.set_visible(false);
        editor.set_wrap_mode(gtk::WrapMode::WordChar);
        editor.set_accepts_tab(false);
        editor.set_parent(self);
        self.watch_editor(editor);
        for (i, color) in REFERENCE_COLORS.iter().enumerate() {
            let tag = gtk::TextTag::new(Some(&format!("ref{i}")));
            tag.set_foreground_rgba(Some(&super::paint::rgba(*color, 1.0)));
            imp.buffer.tag_table().add(&tag);
        }
        imp.buffer.connect_changed(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |_| {
                if !grid.imp().loading.get() {
                    grid.typed();
                }
            }
        ));
        imp.buffer.connect_cursor_position_notify(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |_| {
                if !grid.imp().loading.get() && grid.is_editing() && !grid.imp().completion.open() {
                    grid.explain();
                }
            }
        ));
        let popover = gtk::Popover::builder().autohide(false).has_arrow(false).can_focus(false).position(gtk::PositionType::Bottom).halign(gtk::Align::Start).build();
        popover.add_css_class("completion");
        imp.completion.list.set_can_focus(false);
        imp.completion.list.connect_row_activated(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |_, _| grid.accept_completion()
        ));
        imp.completion.list.connect_row_selected(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |_, row| {
                let completion = &grid.imp().completion;
                let name = row.and_then(|r| completion.names.borrow().get(r.index() as usize).cloned());
                completion.explain(name.and_then(|n| function_help::about(n.strip_suffix('(')?, Document::locale())));
            }
        ));
        for (label, class) in [(&imp.completion.signature, "signature"), (&imp.completion.about, "dim-label")] {
            label.add_css_class(class);
            label.set_wrap(true);
            label.set_xalign(0.0);
            label.set_width_chars(44);
            label.set_max_width_chars(44);
        }
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&imp.completion.list);
        content.append(&imp.completion.signature);
        content.append(&imp.completion.about);
        popover.set_child(Some(&content));
        // La explicación tapa celdas: un clic la quita.
        let click = gtk::GestureClick::new();
        click.connect_pressed(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |_, _, _, _| {
                if !grid.imp().completion.open() {
                    grid.imp().completion.close();
                }
            }
        ));
        content.add_controller(click);
        popover.set_parent(self);
        imp.completion.popover.replace(Some(popover));
    }

    pub fn buffer_is_formula(&self) -> bool {
        self.text().starts_with('=')
    }

    /// Una tecla en la barra de fórmulas. `true` si no debe llegar al texto.
    pub fn bar_key(&self, key: gdk::Key, state: gdk::ModifierType) -> bool {
        self.editor_key(key, state, false)
    }

    fn watch_editor(&self, view: &gtk::TextView) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            #[upgrade_or]
            glib::Propagation::Proceed,
            move |controller, key, _, state| {
                let in_cell = controller.widget().is_some_and(|w| w == *grid.imp().editor.upcast_ref::<gtk::Widget>());
                if grid.editor_key(key, state, in_cell) { glib::Propagation::Stop } else { glib::Propagation::Proceed }
            }
        ));
        view.add_controller(keys);
    }

    pub fn is_editing(&self) -> bool {
        self.imp().edit.borrow().is_some() || self.is_writing()
    }

    pub(super) fn text(&self) -> String {
        let (start, end) = self.imp().buffer.bounds();
        self.imp().buffer.text(&start, &end, true).into()
    }

    /// Pone en la barra el contenido de la celda activa, si no se está escribiendo.
    pub(super) fn load_text(&self) {
        if self.is_editing() {
            return;
        }
        // Con un gráfico o una imagen elegidos no hay ninguna celda que leer.
        let mut text = if self.selected_object().is_some() { String::new() } else { self.read(|d| d.edit_text(d.selection().active)).unwrap_or_default() };
        if let Some((end, _)) = text.char_indices().nth(MAX_PREVIEW) {
            text.truncate(end);
        }
        if text != self.text() {
            self.replace_text(&text);
        }
        self.color_references();
    }

    fn replace_text(&self, text: &str) {
        let imp = self.imp();
        imp.loading.set(true);
        imp.buffer.begin_irreversible_action();
        imp.buffer.set_text(text);
        imp.buffer.end_irreversible_action();
        imp.loading.set(false);
    }

    /// Devuelve el teclado a donde se estaba: la celda, o lo que se escribe en ella. Falso si lo que
    /// se escribe está en otra hoja y solo se ve en la barra de fórmulas.
    pub fn take_keyboard(&self) -> bool {
        if !self.is_editing() {
            return self.grab_focus();
        }
        if self.is_writing() {
            return self.imp().writer.grab_focus();
        }
        self.imp().editor.is_visible() && self.imp().editor.grab_focus()
    }

    /// Lo que tiene el teclado en la hoja: la celda o la forma en la que se escribe o, si no, la hoja.
    pub fn keyboard_place(&self) -> gtk::Widget {
        let writer = &self.imp().writer;
        if writer.is_visible() {
            return writer.clone().upcast();
        }
        let editor = &self.imp().editor;
        if self.is_editing() && editor.is_visible() { editor.clone().upcast() } else { self.clone().upcast() }
    }

    /// Empieza a escribir. `clear` quita lo que había, como al teclear sobre una celda.
    pub fn start_edit(&self, mode: Mode, clear: bool) {
        if self.read(|d| protect::is_locked(d.wb(), d.sheet(), d.selection().active)) == Some(true) {
            return self.emit(Event::Error(protect::refusal()));
        }
        self.begin(mode, clear);
        let imp = self.imp();
        imp.editor.grab_focus();
        imp.buffer.place_cursor(&imp.buffer.end_iter());
    }

    fn begin(&self, mode: Mode, clear: bool) {
        let imp = self.imp();
        if self.is_editing() {
            return;
        }
        let Some((sheet, cell)) = self.read(|d| (d.sheet_index(), d.selection().active)) else { return };
        if self.selected_object().is_some() {
            self.clear_object();
        }
        self.cancel_format();
        self.set_copied(false);
        let original = self.read(|d| d.edit_text(cell)).unwrap_or_default();
        if !clear && original.chars().nth(MAX_PREVIEW).is_some() {
            self.replace_text(&original);
        }
        imp.edit.replace(Some(Edit { sheet, cell, mode, original, kept: !clear, point: None }));
        if clear {
            self.replace_text("");
        }
        self.scroll_to(cell);
        self.style_editor(cell);
        imp.editor.set_visible(true);
        self.color_references();
        self.queue_allocate();
        self.queue_draw();
        self.emit(Event::Changed);
    }

    /// Escribe algo donde está el cursor, o al final de la celda si no se estaba escribiendo en ella.
    pub fn insert_text(&self, text: &str) {
        if !self.is_editing() {
            self.start_edit(Mode::Edit, false);
        }
        let buffer = &self.imp().buffer;
        buffer.delete_selection(true, true);
        buffer.insert_at_cursor(text);
    }

    /// Escribe la fecha de hoy donde está el cursor.
    pub(super) fn write_today(&self) {
        let short = self.read(|d| d.region().short_date).unwrap_or("yyyy-mm-dd");
        let Ok(now) = glib::DateTime::now_local() else { return };
        let text = short.replace("yyyy", &now.year().to_string());
        let text = if text.contains("mm") { text.replace("mm", &format!("{:02}", now.month())) } else { text.replace('m', &now.month().to_string()) };
        let text = if text.contains("dd") { text.replace("dd", &format!("{:02}", now.day_of_month())) } else { text.replace('d', &now.day_of_month().to_string()) };
        self.insert_text(&text);
    }

    fn style_editor(&self, cell: CellRef) {
        let palette = self.palette();
        let css = self.read(|d| {
            let look = stem::look::look(d.wb(), d.sheet_index(), d.sheet(), cell, &mut self.imp().cf.borrow_mut());
            let f = &look.style.font;
            let z = d.sheet().zoom as f32 / 100.0;
            let ink = look.color.map_or(palette.ink, |c| palette.color(c));
            let paper = look.fill.map_or(palette.paper, |c| palette.color(c));
            format!(
                "textview.cell-editor, textview.cell-editor text {{ font-family: \"{}\"; font-size: {}px; font-weight: {}; font-style: {}; color: {ink}; background: {paper}; }}",
                super::paint::family(&f.name).replace(['"', '\\', '\n'], ""),
                f.size * 96.0 / 72.0 * z,
                if f.bold { "bold" } else { "normal" },
                if f.italic { "italic" } else { "normal" },
            )
        });
        if let Some(css) = css {
            EDITOR_CSS.with(|p| p.load_from_string(&css));
        }
    }

    /// Coloca el editor sobre su celda. Crece hacia la derecha y luego hacia abajo.
    pub(super) fn place_editor(&self) {
        let imp = self.imp();
        if !imp.editor.is_visible() {
            return;
        }
        let edit = imp.edit.borrow();
        let (Some(edit), Some(g)) = (edit.as_ref(), self.geometry()) else { return };
        let away = self.read(|d| d.sheet_index() != edit.sheet).unwrap_or(true);
        imp.editor.set_opacity(if away { 0.0 } else { 1.0 });
        let r = g.rect(self.merged(edit.cell));
        let layout = imp.editor.create_pango_layout(Some(&self.text()));
        let natural = layout.pixel_size().0 + 14;
        let room = (g.size.0 as i32 - r.x() as i32 - 4).max(r.width() as i32);
        let width = natural.clamp(r.width() as i32 - 1, room).max(20);
        let place = |height: i32| {
            imp.editor.measure(gtk::Orientation::Horizontal, height);
            imp.editor.size_allocate(&gtk::Allocation::new(r.x() as i32, r.y() as i32, width, height), -1);
        };
        // GtkTextView no mide su alto para el ancho que se le pide, sino para el que ya tiene.
        if imp.editor.width() != width {
            place((g.size.1 as i32).max(1));
        }
        let (_, height, ..) = imp.editor.measure(gtk::Orientation::Vertical, width);
        place(height.max(r.height() as i32 - 1));
    }

    fn typed(&self) {
        if !self.is_editing() {
            // Se ha escrito en la barra de fórmulas.
            self.begin(Mode::Edit, false);
        }
        if let Some(edit) = self.imp().edit.borrow_mut().as_mut() {
            edit.point = None;
        }
        self.color_references();
        self.suggest();
        self.queue_allocate();
        self.queue_draw();
    }

    fn color_references(&self) {
        let buffer = &self.imp().buffer;
        let (start, end) = buffer.bounds();
        for i in 0..REFERENCE_COLORS.len() {
            buffer.remove_tag_by_name(&format!("ref{i}"), &start, &end);
        }
        if !self.is_editing() {
            return;
        }
        let text = self.text();
        let chars = |byte: usize| text[..byte].chars().count() as i32;
        for (i, m) in formula_text::mentions(&text, Document::locale()).iter().enumerate() {
            let (from, to) = (buffer.iter_at_offset(chars(m.start)), buffer.iter_at_offset(chars(m.end)));
            buffer.apply_tag_by_name(&format!("ref{}", i % REFERENCE_COLORS.len()), &from, &to);
        }
    }

    /// Los rangos de la fórmula que caen en la hoja a la vista, con su número de color.
    pub(super) fn mentioned(&self, doc: &Document) -> Vec<(usize, RangeRef)> {
        let edit = self.imp().edit.borrow();
        let Some(edit) = edit.as_ref() else { return Vec::new() };
        formula_text::mentions(&self.text(), Document::locale())
            .into_iter()
            .enumerate()
            .filter(|(_, m)| match &m.sheet {
                Some(name) => name.eq_ignore_ascii_case(&doc.sheet().name),
                None => doc.sheet_index() == edit.sheet,
            })
            .map(|(i, m)| (i, m.range))
            .collect()
    }

    /// Guarda lo escrito. `false` si la fórmula no se entiende: entonces se sigue escribiendo.
    pub fn commit(&self, fill: bool) -> bool {
        let imp = self.imp();
        self.finish_writing(true);
        let Some((sheet, cell, same, kept)) = imp.edit.borrow().as_ref().map(|e| (e.sheet, e.cell, e.original == self.text(), e.kept)) else { return true };
        let Some(doc) = self.doc() else { return true };
        self.return_to(sheet);
        if !same || fill {
            let anyway = imp.anyway.take();
            let result = {
                let mut doc = doc.borrow_mut();
                if anyway { doc.enter(sheet, cell, &self.text(), fill, kept).map(|()| None) } else { doc.enter_within_limits(sheet, cell, &self.text(), fill, kept) }
            };
            let problem = match result {
                Ok(None) => None,
                Ok(Some(refusal)) => Some(Event::Refused(refusal)),
                Err(e) => Some(Event::Error(e)),
            };
            if let Some(problem) = problem {
                self.refresh();
                self.emit(problem);
                return false;
            }
        }
        self.finish();
        true
    }

    /// Guarda lo escrito aunque la celda no lo admita, y sigue por donde se iba.
    pub fn commit_anyway(&self) {
        let imp = self.imp();
        imp.anyway.set(true);
        if !imp.leaving.take().is_some_and(|(key, state, in_cell)| self.editor_key(key, state, in_cell)) || imp.anyway.take() {
            imp.anyway.set(true);
            self.commit(false);
        }
        imp.anyway.set(false);
    }

    pub fn cancel(&self) {
        self.finish_writing(false);
        let sheet = self.imp().edit.borrow().as_ref().map(|e| e.sheet);
        if let Some(sheet) = sheet {
            self.return_to(sheet);
            self.finish();
        }
    }

    fn return_to(&self, sheet: usize) {
        if self.read(|d| d.sheet_index()) != Some(sheet)
            && let Some(doc) = self.doc()
        {
            let _ = doc.borrow_mut().run("sheet.activate", serde_json::json!({"sheet": sheet}));
        }
    }

    fn finish(&self) {
        let imp = self.imp();
        imp.edit.replace(None);
        imp.completion.close();
        self.grab_focus();
        imp.editor.set_visible(false);
        self.report(Ok(()));
    }

    pub(super) fn editor_key(&self, key: gdk::Key, state: gdk::ModifierType, in_cell: bool) -> bool {
        use gdk::Key;
        let state = crate::gnome::key_state(key, state);
        let imp = self.imp();
        let (shift, ctrl, alt) =
            (state.contains(gdk::ModifierType::SHIFT_MASK), state.contains(gdk::ModifierType::CONTROL_MASK), state.contains(gdk::ModifierType::ALT_MASK));
        let choosing = imp.completion.open();
        let enter = matches!(key, Key::Return | Key::KP_Enter);
        imp.leaving.set(Some((key, state, in_cell)));
        match key {
            Key::Escape if choosing => imp.completion.close(),
            Key::Escape => {
                if self.is_editing() { self.cancel() } else { self.grab_focus(); }
            }
            Key::Tab | Key::KP_Tab | Key::ISO_Left_Tab if ctrl => return false,
            // Intro también elige, como en LibreOffice: a medio nombre no hay nada que guardar.
            Key::Tab | Key::KP_Tab | Key::Return | Key::KP_Enter if choosing && !alt && !ctrl && !(enter && self.word_is_whole()) => self.accept_completion(),
            Key::Return | Key::KP_Enter if alt => {
                imp.buffer.delete_selection(true, true);
                imp.buffer.insert_at_cursor("\n");
            }
            Key::Return | Key::KP_Enter => {
                if self.commit(ctrl) {
                    self.grab_focus();
                    if !ctrl {
                        self.enter(shift);
                    }
                }
            }
            Key::Tab | Key::KP_Tab | Key::ISO_Left_Tab => {
                if self.commit(false) {
                    self.grab_focus();
                    self.tab(key == Key::ISO_Left_Tab || shift);
                }
            }
            Key::F2 => {
                if let Some(e) = imp.edit.borrow_mut().as_mut() {
                    e.mode = if e.mode == Mode::Enter { Mode::Edit } else { Mode::Enter };
                    e.point = None;
                }
            }
            Key::F4 => self.cycle_absolute(),
            Key::semicolon if ctrl && !alt => self.write_today(),
            // El punto del teclado numérico es la coma decimal donde se usa coma, como en Excel.
            Key::KP_Decimal | Key::KP_Separator if !ctrl && !alt => {
                imp.buffer.delete_selection(true, true);
                imp.buffer.insert_at_cursor(&self.read(|d| d.region().decimal).unwrap_or('.').to_string());
            }
            Key::Up | Key::KP_Up if choosing => imp.completion.step(-1),
            Key::Down | Key::KP_Down if choosing => imp.completion.step(1),
            Key::Page_Up | Key::Page_Down if ctrl && self.is_editing() && self.text().starts_with('=') => {
                self.point_sheet(if key == Key::Page_Up { -1 } else { 1 });
            }
            _ => {
                let Some((dr, dc)) = super::input::arrow(key) else { return false };
                let entering = imp.edit.borrow().as_ref().is_some_and(|e| e.mode == Mode::Enter);
                if !in_cell || !entering {
                    return false;
                }
                if self.can_point() {
                    self.point_by(dr, dc, shift, ctrl);
                } else if self.commit(false) {
                    self.advance(dr, dc);
                }
            }
        }
        true
    }

    /// Si en el cursor puede ir una referencia: tras un operador, o en la que se acaba de señalar.
    pub(super) fn can_point(&self) -> bool {
        let edit = self.imp().edit.borrow();
        let Some(edit) = edit.as_ref() else { return false };
        let text = self.text();
        if !text.starts_with('=') {
            return false;
        }
        let cursor = self.imp().buffer.cursor_position();
        if edit.point.as_ref().is_some_and(|p| p.end == cursor) {
            return true;
        }
        let before: String = text.chars().take(cursor as usize).collect();
        // Dentro de un texto entre comillas no hay referencias.
        before.matches('"').count() % 2 == 0 && before.trim_end().ends_with(['=', '(', ';', ',', '+', '-', '*', '/', '^', '&', '<', '>', ':', '{'])
    }

    /// Escribe en la fórmula la referencia de `anchor` a `cursor`, en lugar de la que se señalaba.
    pub(super) fn point_to(&self, range: RangeRef, anchor: CellRef, cursor: CellRef) {
        let imp = self.imp();
        let Some((home, old)) = imp.edit.borrow().as_ref().map(|e| (e.sheet, e.point.as_ref().map(|p| (p.start, p.end)))) else { return };
        let mut text = range.a1();
        let away = self.read(|d| (d.sheet_index() != home).then(|| quote_sheet(&d.sheet().name))).flatten();
        if let Some(sheet) = away {
            text = format!("{sheet}!{text}");
        }
        let buffer = &imp.buffer;
        imp.loading.set(true);
        let start = match old {
            Some((start, end)) => {
                buffer.delete(&mut buffer.iter_at_offset(start), &mut buffer.iter_at_offset(end));
                start
            }
            None => {
                buffer.delete_selection(true, true);
                buffer.cursor_position()
            }
        };
        let mut at = buffer.iter_at_offset(start);
        buffer.insert(&mut at, &text);
        buffer.place_cursor(&at);
        imp.loading.set(false);
        if let Some(edit) = imp.edit.borrow_mut().as_mut() {
            edit.point = Some(Point { start, end: start + text.chars().count() as i32, anchor, cursor });
        }
        imp.completion.close();
        self.color_references();
        self.queue_allocate();
        self.queue_draw();
    }

    /// La celda donde se empezó a señalar.
    pub(super) fn pointed(&self) -> Option<CellRef> {
        self.imp().edit.borrow().as_ref()?.point.as_ref().map(|p| p.anchor)
    }

    /// Deja lo señalado y pone un separador, para señalar además otra cosa.
    pub(super) fn point_another(&self) {
        let imp = self.imp();
        if imp.edit.borrow_mut().as_mut().and_then(|e| e.point.take()).is_some() {
            imp.loading.set(true);
            imp.buffer.insert_at_cursor(if Document::locale() == formula::FormulaLocale::Es { ";" } else { "," });
            imp.loading.set(false);
        }
    }

    fn point_by(&self, dr: i64, dc: i64, extend: bool, jump: bool) {
        let from = self.imp().edit.borrow().as_ref().map(|e| e.point.as_ref().map_or((e.cell, e.cell), |p| (p.anchor, p.cursor)));
        let Some((anchor, cursor)) = from else { return };
        let to = if jump {
            self.read(|d| stem::engine::selection::jump(d.sheet(), cursor, dr, dc)).unwrap_or(cursor)
        } else {
            cursor.offset_clamped(dr, dc)
        };
        let anchor = if extend { anchor } else { to };
        self.point_to(RangeRef::new(anchor, to), anchor, to);
        self.scroll_to(to);
    }

    /// Cambia de hoja sin dejar de escribir la fórmula, para señalar celdas de otra.
    pub fn point_sheet(&self, by: i32) {
        let to = self.read(|d| {
            let n = d.wb().sheets.len() as i32;
            let mut to = d.sheet_index() as i32 + by;
            while to > 0 && to < n - 1 && d.wb().sheets[to as usize].visibility != stem::model::sheet::Visibility::Visible {
                to += by.signum();
            }
            to.clamp(0, n - 1)
        });
        if let Some(to) = to {
            self.run("sheet.activate", serde_json::json!({"sheet": to}));
        }
    }

    /// F4: A1, $A$1, A$1, $A1.
    fn cycle_absolute(&self) {
        let imp = self.imp();
        let text = self.text();
        let cursor = imp.buffer.cursor_position() as usize;
        let chars = |byte: usize| text[..byte].chars().count();
        let Some(m) = formula_text::mentions(&text, Document::locale()).into_iter().find(|m| chars(m.start) <= cursor && cursor <= chars(m.end)) else { return };
        let whole = &text[m.start..m.end];
        let (sheet, body) = whole.rsplit_once('!').map_or(("", whole), |(s, b)| (s, b));
        let turned: Vec<String> = body
            .split(':')
            .map(|part| {
                let bare = part.replace('$', "");
                let digits = bare.find(|c: char| c.is_ascii_digit()).unwrap_or(bare.len());
                let (col, row) = bare.split_at(digits);
                let (abs_col, abs_row) = (part.starts_with('$'), part[1.min(part.len())..].contains('$'));
                let (c, r) = match (abs_col, abs_row) {
                    (false, false) => ("$", "$"),
                    (true, true) => ("", "$"),
                    (false, true) => ("$", ""),
                    (true, false) => ("", ""),
                };
                format!("{}{col}{}{row}", if col.is_empty() { "" } else { c }, if row.is_empty() { "" } else { r })
            })
            .collect();
        let new = format!("{}{}{}", sheet, if sheet.is_empty() { "" } else { "!" }, turned.join(":"));
        let start = chars(m.start) as i32;
        imp.buffer.delete(&mut imp.buffer.iter_at_offset(start), &mut imp.buffer.iter_at_offset(chars(m.end) as i32));
        let mut at = imp.buffer.iter_at_offset(start);
        imp.buffer.insert(&mut at, &new);
        imp.buffer.place_cursor(&at);
        imp.completion.close();
    }

    /// Ofrece nombres y funciones que empiecen por lo que se está escribiendo.
    fn suggest(&self) {
        let completion = &self.imp().completion;
        let text = self.text();
        let cursor = self.imp().buffer.cursor_position();
        let before: Vec<char> = text.chars().take(cursor as usize).collect();
        let word = |c: &char| c.is_alphanumeric() || *c == '.' || *c == '_';
        let start = before.iter().rposition(|c| !word(c)).map_or(0, |i| i + 1);
        let prefix: String = before[start..].iter().collect();
        let quoted = before.iter().filter(|c| **c == '"').count() % 2 == 1;
        let next_is_word = text.chars().nth(cursor as usize).is_some_and(|c| word(&c) || c == '(');
        let after_sheet = start > 0 && matches!(before[start - 1], '!' | '$' | '\'');
        if !text.starts_with('=') || quoted || next_is_word || after_sheet || !prefix.starts_with(char::is_alphabetic) {
            return self.explain();
        }
        // Primero los nombres y las tablas del libro, que son menos y los ha puesto alguien.
        let mut found = self.read(|d| names::starting_with(d, &prefix)).unwrap_or_default();
        found.extend(formula_text::completions(&prefix, Document::locale()).into_iter().map(|f| f + "("));
        found.truncate(8);
        if found.is_empty() {
            return self.explain();
        }
        while let Some(row) = completion.list.row_at_index(0) {
            completion.list.remove(&row);
        }
        for name in &found {
            let label = gtk::Label::builder().label(name.trim_end_matches('(')).xalign(0.0).margin_start(6).margin_end(18).build();
            completion.list.append(&label);
        }
        completion.names.replace(found);
        completion.list.select_row(completion.list.row_at_index(0).as_ref());
        completion.start.set(start as i32);
        self.show_completion(self.imp().buffer.cursor_position(), true);
    }

    /// Enseña los argumentos de la función en la que está el cursor y qué va en el que toca.
    fn explain(&self) {
        let completion = &self.imp().completion;
        let before: String = self.text().chars().take(self.imp().buffer.cursor_position() as usize).collect();
        let Some((start, help)) = function_help::inside(&before, Document::locale()) else { return completion.close() };
        let parts = help.signature.iter().map(|p| {
            let text = glib::markup_escape_text(&p.text);
            if p.current { format!("<b>{text}</b>") } else { text.to_string() }
        });
        completion.signature.set_markup(&parts.collect::<String>());
        completion.explain(Some(&help.text));
        self.show_completion(start as i32, false);
    }

    /// Enseña la lista o la explicación junto al carácter `offset`.
    fn show_completion(&self, offset: i32, choosing: bool) {
        let completion = &self.imp().completion;
        completion.list.set_visible(choosing);
        completion.signature.set_visible(!choosing);
        completion.shown.set(true);
        // En el primer fotograma se coloca el editor con el texto nuevo; en el segundo ya se sabe dónde va.
        let placed = Cell::new(false);
        self.add_tick_callback(move |grid, _| {
            if !placed.replace(true) {
                return glib::ControlFlow::Continue;
            }
            let completion = &grid.imp().completion;
            if let Some(popover) = completion.popover.borrow().as_ref().filter(|_| completion.shown.get()) {
                popover.set_pointing_to(Some(&grid.text_rectangle(offset)));
                popover.popup();
            }
            glib::ControlFlow::Break
        });
    }

    /// Un carácter de lo que se escribe, en coordenadas de la cuadrícula, esté en la celda o en la barra.
    fn text_rectangle(&self, offset: i32) -> gdk::Rectangle {
        let focus = self.root().and_then(|r| r.focus()).and_downcast::<gtk::TextView>();
        let view = focus.unwrap_or_else(|| self.imp().editor.clone());
        let (cursor, _) = view.cursor_locations(Some(&self.imp().buffer.iter_at_offset(offset)));
        let (x, y) = view.buffer_to_window_coords(gtk::TextWindowType::Widget, cursor.x(), cursor.y());
        let point = view.compute_point(self, &gtk::graphene::Point::new(x as f32, y as f32));
        let point = point.unwrap_or_else(|| gtk::graphene::Point::new(0.0, 0.0));
        gdk::Rectangle::new(point.x() as i32, point.y() as i32, 1, cursor.height())
    }

    /// Lo que se está escribiendo ya significa algo sin completarlo: una celda, un nombre o una tabla.
    fn word_is_whole(&self) -> bool {
        let start = self.imp().completion.start.get() as usize;
        let word: String = self.text().chars().take(self.imp().buffer.cursor_position() as usize).skip(start).collect();
        RangeRef::parse(&word).is_some() || self.read(|d| d.wb().name(&word, d.sheet_index()).is_some() || d.wb().table(&word).is_some()).unwrap_or(false)
    }

    fn accept_completion(&self) {
        let imp = self.imp();
        let index = imp.completion.list.selected_row().map_or(0, |r| r.index()) as usize;
        let Some(name) = imp.completion.names.borrow().get(index).cloned() else { return };
        let buffer = &imp.buffer;
        let mut start = buffer.iter_at_offset(imp.completion.start.get());
        let mut end = buffer.iter_at_offset(buffer.cursor_position());
        buffer.delete(&mut start, &mut end);
        buffer.insert(&mut start, &name);
        buffer.place_cursor(&start);
        self.explain();
    }

    /// Escribe una función donde está el cursor, o en una fórmula nueva.
    pub fn insert_function(&self, name: &str) {
        let editing = self.is_editing();
        self.start_edit(Mode::Edit, !editing);
        let buffer = &self.imp().buffer;
        buffer.delete_selection(true, true);
        let equals = if self.text().is_empty() { "=" } else { "" };
        buffer.insert_at_cursor(&format!("{equals}{name}("));
    }
}
