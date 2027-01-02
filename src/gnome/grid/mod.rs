//! La cuadrícula: un widget que pinta la hoja activa del motor y traduce ratón y teclado a sus
//! comandos. No guarda datos del libro, solo lo que hace falta para pintarlo.
mod chart_sheets;
mod edit;
mod input;
mod limits;
mod objects;
mod outline;
mod paint;
mod shapes;

pub use edit::Mode;
pub use paint::{HASHES, text_width};

use adw::prelude::*;
use gtk::{gdk, glib, graphene::Rect, gsk, pango, subclass::prelude::*};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::Arc,
};
use stem::{
    core::{CellRef, MAX_COLS, MAX_ROWS, RangeRef},
    document::Document,
    engine::cf::CfCache,
    glide::Glide,
    model::{ObjKind, ObjRef, Sheet, Workbook, sheet::LineIndex},
    t,
};

/// Lo que la cuadrícula cuenta a su ventana.
pub enum Event {
    /// Ha cambiado el libro, la selección o la hoja: hay que volver a leerlo todo.
    Changed,
    Error(String),
    Context(f64, f64),
    Filter(CellRef, gdk::Rectangle),
    /// Desplegar la lista de esta celda.
    List(CellRef, gdk::Rectangle),
    /// La celda no admite lo que se ha escrito.
    Refused(stem::limits::Refusal),
    OpenLink(String),
    /// Donde se quieren soltar estas celdas ya hay datos.
    Overwrite(RangeRef, CellRef),
    /// Pasar a la hoja anterior o a la siguiente.
    Turn(i32),
}

/// La fila o columna que hay en `at`. Donde acaban las que se ven, la última de ellas: lo que se
/// escribiera en una oculta no se vería.
fn shown_at(lines: &LineIndex, at: f64) -> u32 {
    let line = lines.at(at);
    let start = lines.start(line);
    if start > 0.0 && lines.start(line + 1) <= start { lines.at(start - 0.01) } else { line }
}

/// Posiciones de filas y columnas de una hoja, en píxeles del motor (96 ppp, sin zoom).
pub(super) struct Lines {
    wb: Arc<Workbook>,
    sheet: usize,
    pub cols: LineIndex,
    pub rows: LineIndex,
    pub outline: outline::Outline,
}

impl Lines {
    fn new(wb: &Arc<Workbook>, si: usize, sheet: &Sheet) -> Lines {
        Lines {
            wb: wb.clone(),
            sheet: si,
            cols: LineIndex::new(&sheet.cols, sheet.default_col_width, MAX_COLS),
            rows: LineIndex::new(&sheet.rows, sheet.default_row_height, MAX_ROWS),
            outline: outline::Outline::new(sheet),
        }
    }

    /// La hoja con otro tamaño en una columna o en una fila, mientras se arrastra su borde.
    fn resized(wb: &Arc<Workbook>, si: usize, sheet: &Sheet, cols: bool, line: u32, size: f32) -> Lines {
        let mut lines = Lines::new(wb, si, sheet);
        let mut custom = if cols { sheet.cols.clone() } else { sheet.rows.clone() };
        let info = custom.entry(line).or_default();
        (info.size, info.hidden) = (Some(size), false);
        if cols {
            lines.cols = LineIndex::new(&custom, sheet.default_col_width, MAX_COLS);
        } else {
            lines.rows = LineIndex::new(&custom, sheet.default_row_height, MAX_ROWS);
        }
        lines
    }
}

/// Dónde cae cada cosa en el widget en este momento.
#[derive(Clone)]
pub(super) struct Geometry {
    pub lines: Rc<Lines>,
    pub z: f64,
    /// Ancho de los números de fila y alto de las letras de columna, con las franjas de los grupos.
    pub head: (f64, f64),
    /// Ancho y alto de esas franjas, que van por fuera.
    pub gutter: (f64, f64),
    pub scroll: (f64, f64),
    /// Filas y columnas inmovilizadas.
    pub frozen: (u32, u32),
    pub size: (f64, f64),
}

impl Geometry {
    fn frozen_size(&self) -> (f64, f64) {
        ((self.lines.cols.start(self.frozen.1) * self.z).round(), (self.lines.rows.start(self.frozen.0) * self.z).round())
    }
    pub fn x(&self, col: u32) -> f64 {
        let x = self.head.0 + (self.lines.cols.start(col) * self.z).round();
        if col < self.frozen.1 { x } else { x - self.scroll.0 }
    }
    pub fn y(&self, row: u32) -> f64 {
        let y = self.head.1 + (self.lines.rows.start(row) * self.z).round();
        if row < self.frozen.0 { y } else { y - self.scroll.1 }
    }
    pub fn x_end(&self, col: u32) -> f64 {
        self.x(col) + ((self.lines.cols.start(col + 1) * self.z).round() - (self.lines.cols.start(col) * self.z).round())
    }
    pub fn y_end(&self, row: u32) -> f64 {
        self.y(row) + ((self.lines.rows.start(row + 1) * self.z).round() - (self.lines.rows.start(row) * self.z).round())
    }
    pub fn col_at(&self, x: f64) -> u32 {
        let inside = (x - self.head.0).max(0.0);
        let scroll = if inside < self.frozen_size().0 { 0.0 } else { self.scroll.0 };
        shown_at(&self.lines.cols, (inside + scroll) / self.z).min(MAX_COLS - 1)
    }
    pub fn row_at(&self, y: f64) -> u32 {
        let inside = (y - self.head.1).max(0.0);
        let scroll = if inside < self.frozen_size().1 { 0.0 } else { self.scroll.1 };
        shown_at(&self.lines.rows, (inside + scroll) / self.z).min(MAX_ROWS - 1)
    }
    pub fn cell_at(&self, x: f64, y: f64) -> CellRef {
        CellRef::new(self.row_at(y), self.col_at(x))
    }
    pub fn rect(&self, r: RangeRef) -> Rect {
        let (x, y) = (self.x(r.start.col), self.y(r.start.row));
        rect(x, y, self.x_end(r.end.col) - x, self.y_end(r.end.row) - y)
    }
    /// Las zonas de la hoja que se mueven por separado: rectángulo visible, filas y columnas.
    pub fn panes(&self) -> Vec<(Rect, (u32, u32), (u32, u32))> {
        let (fw, fh) = self.frozen_size();
        let (hx, hy) = self.head;
        let (w, h) = self.size;
        let mut out = Vec::new();
        for frozen_rows in [false, true] {
            for frozen_cols in [false, true] {
                if (frozen_rows && self.frozen.0 == 0) || (frozen_cols && self.frozen.1 == 0) {
                    continue;
                }
                let (x0, x1) = if frozen_cols { (hx, hx + fw) } else { (hx + fw, w) };
                let (y0, y1) = if frozen_rows { (hy, hy + fh) } else { (hy + fh, h) };
                if x1 <= x0 || y1 <= y0 {
                    continue;
                }
                let cols = if frozen_cols { (0, self.frozen.1 - 1) } else { (self.col_at(x0).max(self.frozen.1), self.col_at(x1 - 1.0)) };
                let rows = if frozen_rows { (0, self.frozen.0 - 1) } else { (self.row_at(y0).max(self.frozen.0), self.row_at(y1 - 1.0)) };
                out.push((rect(x0, y0, x1.min(w) - x0, y1.min(h) - y0), rows, cols));
            }
        }
        out
    }
}

pub(super) fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
    Rect::new(x as f32, y as f32, w.max(0.0) as f32, h.max(0.0) as f32)
}

pub type Callback = Box<dyn Fn(Event)>;

/// Una nota, o una conversación con sus respuestas.
fn note_text(comment: &stem::model::Comment) -> String {
    let said = |author: &str, text: &str| if author.is_empty() { text.trim().to_string() } else { format!("{author}: {}", text.trim()) };
    // El texto de una nota clásica ya empieza por su autor, si lo tiene.
    let first = if comment.threaded { said(&comment.author, &comment.text) } else { comment.text.trim().to_string() };
    let all: Vec<String> = std::iter::once(first).chain(comment.replies.iter().map(|(a, t)| said(a, t))).collect();
    // Lo que sigue no se leería en una ventanita.
    all.join("\n\n").chars().take(2000).collect()
}

mod imp {
    use super::*;

    pub struct Grid {
        pub doc: RefCell<Option<Rc<RefCell<Document>>>>,
        pub callback: RefCell<Option<Rc<Callback>>>,
        pub hadjustment: RefCell<Option<gtk::Adjustment>>,
        pub vadjustment: RefCell<Option<gtk::Adjustment>>,
        pub adjustment_signals: RefCell<Vec<(gtk::Adjustment, glib::SignalHandlerId)>>,
        pub lines: RefCell<Option<Rc<Lines>>>,
        pub cf: RefCell<CfCache>,
        pub layouts: RefCell<HashMap<paint::TextKey, pango::Layout>>,
        /// Las faltas de ortografía que se subrayan, y dónde se han pintado.
        pub wrong: RefCell<Option<Rc<stem::spelling::Checked>>>,
        pub underlined: RefCell<Vec<(Rect, String)>>,
        /// Por dónde están los datos de cada imagen. La referencia débil evita que otra ocupe ese sitio.
        pub textures: RefCell<HashMap<usize, (std::sync::Weak<Vec<u8>>, Option<gdk::Texture>)>>,
        /// Las imágenes grandes ya reducidas al tamaño en que se ven, cuando dibuja GTK por sí mismo.
        pub reduced: RefCell<HashMap<(usize, i32, i32), (std::sync::Weak<Vec<u8>>, Option<gdk::MemoryTexture>)>>,
        /// Los dibujos EMF y WMF ya pintados, por imagen y tamaño.
        pub drawings: RefCell<HashMap<(usize, u32, u32), (std::sync::Weak<Vec<u8>>, Option<gsk::RenderNode>)>>,
        pub charts: RefCell<HashMap<objects::ChartKey, gsk::RenderNode>>,
        pub chart_sheets: RefCell<Rc<chart_sheets::ChartSheets>>,
        /// Las sombras ya pasadas a imagen, por dónde está cada una.
        pub shadows: RefCell<HashMap<usize, (std::rc::Weak<gridcraft_xlsx::ShadowImage>, gdk::MemoryTexture)>>,
        /// Los puntos de las imágenes con partes transparentes, para que su sombra las siga.
        pub pixels: RefCell<HashMap<usize, (std::sync::Weak<Vec<u8>>, Option<objects::Pixels>)>>,
        /// Desplazamiento de cada hoja, para volver donde se estaba.
        pub places: RefCell<HashMap<u64, (f64, f64)>>,
        /// Lo último que se ha dicho a un lector de pantalla.
        pub(super) described: posy_ui::access::SpokenName,
        pub shown_sheet: Cell<u64>,
        pub drag: RefCell<input::Drag>,
        /// Se está arrastrando el ratón para ampliar la selección: el borde va con él.
        pub dragged: Cell<bool>,
        pub glide: RefCell<Glide<paint::Target>>,
        pub gliding: Cell<bool>,
        /// El enlace que se abre si se suelta el ratón sin moverlo.
        pub link: RefCell<Option<String>>,
        /// Hasta dónde se ha ido con Tab, y la columna donde se empezó.
        pub tabbed: Cell<Option<(CellRef, u32)>>,
        pub pointer: Cell<(f64, f64)>,
        pub autoscroll: RefCell<Option<glib::SourceId>>,
        pub object: Cell<Option<ObjRef>>,
        /// Rango copiado, con su hoja, hasta que se escriba o se cancele.
        pub copied: RefCell<Option<(u64, Vec<RangeRef>)>>,
        /// Las próximas celdas que se elijan toman el formato copiado.
        pub painting: Cell<bool>,
        /// El aviso de que se está copiando un formato.
        pub notice: RefCell<Option<adw::Toast>>,
        pub editor: gtk::TextView,
        pub buffer: gtk::TextBuffer,
        pub edit: RefCell<Option<edit::Edit>>,
        /// Donde se escribe el texto de una forma.
        pub writer: gtk::TextView,
        pub writing: RefCell<Option<shapes::Writing>>,
        /// Pinta la forma sin su texto.
        pub bare: Cell<bool>,
        pub loading: Cell<bool>,
        pub completion: edit::Completion,
        /// El mensaje que trae el límite de la celda activa.
        pub hint: gtk::Label,
        /// Escribir aunque el límite no lo admita: se ha preguntado.
        pub anyway: Cell<bool>,
        /// La tecla con la que se quiso guardar lo escrito.
        pub leaving: Cell<Option<(gdk::Key, gdk::ModifierType, bool)>>,
    }

    impl Default for Grid {
        fn default() -> Self {
            let buffer = gtk::TextBuffer::new(None);
            let editor = gtk::TextView::with_buffer(&buffer);
            Grid {
                doc: Default::default(),
                callback: Default::default(),
                hadjustment: Default::default(),
                vadjustment: Default::default(),
                adjustment_signals: Default::default(),
                lines: Default::default(),
                cf: RefCell::new(CfCache::new()),
                layouts: Default::default(),
                wrong: Default::default(),
                underlined: Default::default(),
                textures: Default::default(),
                reduced: Default::default(),
                drawings: Default::default(),
                charts: Default::default(),
                chart_sheets: Default::default(),
                shadows: Default::default(),
                pixels: Default::default(),
                places: Default::default(),
                described: Default::default(),
                shown_sheet: Default::default(),
                drag: Default::default(),
                dragged: Default::default(),
                glide: Default::default(),
                gliding: Default::default(),
                link: Default::default(),
                tabbed: Default::default(),
                pointer: Default::default(),
                autoscroll: Default::default(),
                object: Default::default(),
                copied: Default::default(),
                painting: Default::default(),
                notice: Default::default(),
                editor,
                buffer,
                edit: Default::default(),
                writer: Default::default(),
                writing: Default::default(),
                bare: Default::default(),
                loading: Default::default(),
                completion: Default::default(),
                hint: Default::default(),
                anyway: Default::default(),
                leaving: Default::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Grid {
        const NAME: &'static str = "StemGrid";
        type Type = super::Grid;
        type ParentType = gtk::Widget;
        type Interfaces = (gtk::Scrollable,);
        fn class_init(class: &mut Self::Class) {
            class.set_css_name("sheet-grid");
            class.set_accessible_role(gtk::AccessibleRole::Grid);
        }
    }

    impl ObjectImpl for Grid {
        fn properties() -> &'static [glib::ParamSpec] {
            static PROPERTIES: std::sync::OnceLock<Vec<glib::ParamSpec>> = std::sync::OnceLock::new();
            PROPERTIES.get_or_init(|| {
                ["hadjustment", "vadjustment", "hscroll-policy", "vscroll-policy"]
                    .map(glib::ParamSpecOverride::for_interface::<gtk::Scrollable>)
                    .into()
            })
        }
        fn set_property(&self, _: usize, value: &glib::Value, spec: &glib::ParamSpec) {
            match spec.name() {
                "hadjustment" => {
                    self.hadjustment.replace(value.get().unwrap_or_default());
                    self.obj().watch_adjustments();
                }
                "vadjustment" => {
                    self.vadjustment.replace(value.get().unwrap_or_default());
                    self.obj().watch_adjustments();
                }
                _ => {}
            }
        }
        fn property(&self, _: usize, spec: &glib::ParamSpec) -> glib::Value {
            match spec.name() {
                "hadjustment" => self.hadjustment.borrow().to_value(),
                "vadjustment" => self.vadjustment.borrow().to_value(),
                _ => gtk::ScrollablePolicy::Minimum.to_value(),
            }
        }
        fn constructed(&self) {
            self.parent_constructed();
            let grid = self.obj();
            grid.set_focusable(true);
            grid.set_hexpand(true);
            grid.set_vexpand(true);
            grid.set_overflow(gtk::Overflow::Hidden);
            grid.setup_hint();
            grid.setup_editor();
            grid.setup_writer();
            grid.setup_input();
            grid.set_has_tooltip(true);
        }
        fn dispose(&self) {
            if let Some(source) = self.autoscroll.take() {
                source.remove();
            }
            for (a, id) in self.adjustment_signals.take() {
                a.disconnect(id);
            }
            self.completion.dispose();
            self.editor.unparent();
            self.writer.unparent();
            self.hint.unparent();
        }
    }

    impl WidgetImpl for Grid {
        fn measure(&self, _: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            (120, 400, -1, -1)
        }
        /// La nota de la celda por la que pasa el ratón.
        fn query_tooltip(&self, x: i32, y: i32, keyboard: bool, tooltip: &gtk::Tooltip) -> bool {
            let grid = self.obj();
            // GTK puede preguntar en mitad de un cambio: entonces no hay nada que enseñar.
            if grid.doc().is_none_or(|doc| doc.try_borrow().is_err()) {
                return false;
            }
            let Some(g) = grid.geometry().filter(|g| !keyboard && x as f64 >= g.head.0 && y as f64 >= g.head.1) else { return false };
            let cell = grid.merged(g.cell_at(x as f64, y as f64));
            let note = grid.read(|d| d.sheet().comments.get(&cell.start).map(super::note_text)).flatten();
            let link = || grid.link(cell.start).map(|l| l.tooltip.filter(|t| !t.is_empty()).unwrap_or(l.target).trim_start_matches('#').chars().take(200).collect());
            let Some(text) = note.or_else(link) else { return false };
            let label = gtk::Label::builder().label(text).xalign(0.0).wrap(true).max_width_chars(50).build();
            tooltip.set_custom(Some(&label));
            let r = g.rect(cell);
            tooltip.set_tip_area(&gdk::Rectangle::new(r.x() as i32, r.y() as i32, r.width() as i32, r.height() as i32));
            true
        }
        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.parent_size_allocate(width, height, baseline);
            let grid = self.obj();
            grid.update_adjustments();
            grid.place_editor();
            grid.place_writer();
            grid.place_hint();
            // Al menú que se abre sobre la hoja le toca su tamaño aquí: sin esto se quedaría con el primero,
            // que es corto, y no se vería la última opción.
            std::iter::successors(grid.first_child(), |w| w.next_sibling()).filter_map(|w| w.downcast::<gtk::Popover>().ok()).for_each(|p| p.present());
        }
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let grid = self.obj();
            grid.paint(snapshot);
            if self.editor.is_visible() || self.writer.is_visible() {
                // El editor no debe tapar las cabeceras cuando su celda queda detrás de ellas.
                let head = grid.geometry().map_or((0.0, 0.0), |g| g.head);
                snapshot.push_clip(&rect(head.0, head.1, grid.width() as f64 - head.0, grid.height() as f64 - head.1));
                if self.editor.is_visible() {
                    grid.snapshot_child(&self.editor, snapshot);
                    grid.paint_editor_border(snapshot);
                } else {
                    grid.snapshot_child(&self.writer, snapshot);
                    grid.paint_bullets(snapshot);
                }
                snapshot.pop();
            }
            if self.hint.is_visible() {
                grid.snapshot_child(&self.hint, snapshot);
            }
        }
    }

    impl ScrollableImpl for Grid {}
}

glib::wrapper! {
    pub struct Grid(ObjectSubclass<imp::Grid>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

impl Default for Grid {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl Grid {
    pub fn set_document(&self, doc: Rc<RefCell<Document>>) {
        self.imp().doc.replace(Some(doc));
        self.refresh();
    }
    pub fn connect(&self, callback: impl Fn(Event) + 'static) {
        self.imp().callback.replace(Some(Rc::new(Box::new(callback))));
    }
    pub(super) fn emit(&self, event: Event) {
        let callback = self.imp().callback.borrow().clone();
        if let Some(callback) = callback {
            callback(event);
        }
    }
    pub fn buffer(&self) -> gtk::TextBuffer {
        self.imp().buffer.clone()
    }
    pub(super) fn doc(&self) -> Option<Rc<RefCell<Document>>> {
        self.imp().doc.borrow().clone()
    }
    /// Lee algo del documento. No debe llamar a nada que lo modifique.
    pub(super) fn read<R>(&self, f: impl FnOnce(&Document) -> R) -> Option<R> {
        let doc = self.doc()?;
        let doc = doc.borrow();
        Some(f(&doc))
    }
    /// Ejecuta un comando del motor y avisa del resultado.
    pub fn run(&self, id: &str, params: serde_json::Value) -> bool {
        let Some(doc) = self.doc() else { return false };
        // Ctrl+Z sin nada que deshacer no es un error.
        let state = |d: &Document| match id {
            "edit.undo" => d.state().undo.is_empty(),
            "edit.redo" => d.state().redo.is_empty(),
            _ => false,
        };
        if state(&doc.borrow()) {
            return false;
        }
        // Con una forma elegida, el formato es para ella.
        let (id, params) = self.for_shape(id, &params).map_or((id, params), |change| ("shape.edit", change));
        let result = doc.borrow_mut().run(id, params);
        self.report(result.map(|_| ()))
    }
    pub(super) fn report(&self, result: Result<(), String>) -> bool {
        let ok = result.is_ok();
        self.refresh();
        self.emit(Event::Changed);
        if let Err(e) = result {
            self.emit(Event::Error(e));
        }
        ok
    }
    pub fn selected_object(&self) -> Option<ObjRef> {
        self.imp().object.get()
    }
    pub fn clear_object(&self) {
        self.set_object(None);
    }
    /// Elige un gráfico o una imagen, o ninguno. La barra de fórmulas lo sigue.
    pub(super) fn set_object(&self, object: Option<ObjRef>) {
        self.imp().object.set(object);
        self.load_text();
        self.describe();
        self.queue_draw();
    }
    pub fn set_copied(&self, on: bool) {
        let copied = on.then(|| self.read(|d| (d.sheet().uid.get(), d.selection().ranges.clone()))).flatten();
        self.imp().copied.replace(copied);
        self.queue_draw();
    }

    /// Toma el formato de la selección: se lo llevan las próximas celdas que se elijan.
    pub fn take_format(&self) -> bool {
        if self.is_editing() && !self.commit(false) {
            return false;
        }
        let Some(doc) = self.doc() else { return false };
        let taken = doc.borrow_mut().take_format();
        if let Err(e) = taken {
            self.emit(Event::Error(e));
            return false;
        }
        self.set_copied(true);
        self.imp().painting.set(true);
        self.set_cursor_from_name(Some("crosshair"));
        true
    }

    /// El aviso se quita al aplicar el formato o al cancelar.
    pub fn set_notice(&self, toast: Option<adw::Toast>) {
        if let Some(old) = self.imp().notice.replace(toast) {
            old.dismiss();
        }
    }

    /// Lo seleccionado toma el formato copiado.
    pub(super) fn paint_format(&self) {
        if self.imp().painting.replace(false) {
            self.set_notice(None);
            self.set_copied(false);
            self.run("edit.formatPainter", serde_json::json!({"apply": true}));
        }
    }

    pub(super) fn cancel_format(&self) {
        if self.imp().painting.replace(false) {
            self.set_notice(None);
            self.set_copied(false);
            self.set_cursor_from_name(None);
            if let Some(doc) = self.doc() {
                doc.borrow_mut().forget_format(true);
            }
        }
    }

    /// Vuelve a leer el libro después de un cambio.
    pub fn refresh(&self) {
        let imp = self.imp();
        let Some(uid) = self.read(|d| d.sheet().uid.get()) else { return };
        let before = imp.shown_sheet.replace(uid);
        if let Some(object) = imp.object.get()
            && !self.read(|d| d.sheet().has_object(object)).unwrap_or(false)
        {
            imp.object.set(None);
        }
        if before != uid {
            imp.object.set(None);
            if let (Some(h), Some(v)) = (self.hadj(), self.vadj()) {
                if before != 0 {
                    imp.places.borrow_mut().insert(before, (h.value(), v.value()));
                }
                let place = imp.places.borrow().get(&uid).copied();
                let place = place.or_else(|| {
                    self.read(|d| {
                        let (sheet, z) = (d.sheet(), d.sheet().zoom as f64 / 100.0);
                        let (fr, fc) = sheet.freeze.unwrap_or_default();
                        let top = sheet.view_top_left;
                        // Con paneles inmovilizados, la hoja empieza donde acaban ellos.
                        let x = sheet.col_left(top.col.max(fc)) - sheet.col_left(fc);
                        let y = sheet.row_top(top.row.max(fr)) - sheet.row_top(fr);
                        (x * z, y * z)
                    })
                });
                self.update_adjustments();
                let (x, y) = place.unwrap_or_default();
                self.reach(&h, x);
                self.reach(&v, y);
                h.set_value(x);
                v.set_value(y);
            }
        }
        if imp.object.get().is_none() {
            // Se ha deshecho o borrado la forma en la que se escribía.
            imp.writing.replace(None);
            imp.writer.set_visible(false);
        }
        self.update_adjustments();
        self.load_text();
        self.queue_allocate();
        self.describe();
        self.show_hint();
        self.queue_draw();
    }

    /// El nombre de la cuadrícula es lo elegido: al cambiar, el lector de pantalla lo dice.
    pub(super) fn describe(&self) {
        let object = self.imp().object.get();
        let text = self.read(|d| {
            if let Some(object) = object {
                let (kind, name) = match object.kind {
                    ObjKind::Chart => (t!("Chart"), d.sheet().charts.iter().find(|c| c.id == object.id).and_then(|c| c.title.as_deref())),
                    ObjKind::Image => (t!("Image"), d.sheet().images.iter().find(|i| i.id == object.id).map(|i| i.alt.as_str())),
                    ObjKind::Shape => (t!("Shape"), stem::shapes::find(d, object.id).map(|s| s.text.as_str())),
                    _ => (t!("Object"), None),
                };
                let object_name = name.map(str::trim).filter(|name| !name.is_empty()).map_or(kind.to_string(), |name| format!("{kind}: {name}"));
                // Con su sitio, dos imágenes sin título no suenan igual.
                let cell = d.sheet().object_anchor(object).map(|a| a.cell.a1()).unwrap_or_default();
                return t!("{object} in {cell}", object = object_name, cell = cell);
            }
            let c = d.selection().active;
            let cell = stem::engine::display::cell_text(d.wb(), d.sheet(), c);
            let mut cell = if cell.trim().is_empty() { t!("{cell}, empty", cell = c.a1()) } else { format!("{}, {cell}", c.a1()) };
            // Lo que se ve en la celda sin estar en su texto: el triángulo de la nota y el subrayado.
            let sheet = d.sheet_index();
            if let Some(comment) = d.sheet().comments.get(&c) {
                cell = format!("{cell}. {}", if comment.threaded { t!("It has a comment") } else { t!("It has a note") });
            }
            let wrong = self.imp().wrong.borrow().as_ref().map(|w| stem::spelling::mistakes_in(d.wb(), w, sheet, c)).unwrap_or_default();
            if !wrong.is_empty() {
                cell = format!("{cell}. {}: {}", t!("Possible spelling mistake"), wrong.join(", "));
            }
            match d.selection().ranges.last() {
                // Lo elegido crece sin que cambie la celda activa.
                Some(range) if range.start != range.end && !d.selection().is_one_merged_cell(d.sheet()) => t!("{from} to {to} selected. {cell}", from = range.start.a1(), to = range.end.a1(), cell = cell),
                _ => cell,
            }
        });
        if let Some(text) = text {
            self.imp().described.set(self, &text);
        }
    }

    pub(super) fn hadj(&self) -> Option<gtk::Adjustment> {
        self.imp().hadjustment.borrow().clone()
    }
    pub(super) fn vadj(&self) -> Option<gtk::Adjustment> {
        self.imp().vadjustment.borrow().clone()
    }

    fn watch_adjustments(&self) {
        let imp = self.imp();
        for (a, id) in imp.adjustment_signals.take() {
            a.disconnect(id);
        }
        for a in [self.hadj(), self.vadj()].into_iter().flatten() {
            let weak = self.downgrade();
            let id = a.connect_value_changed(move |_| {
                if let Some(grid) = weak.upgrade() {
                    grid.queue_allocate();
                    grid.queue_draw();
                }
            });
            imp.adjustment_signals.borrow_mut().push((a, id));
        }
    }

    /// Suelta el libro del que guarda medidas, que va a dejar su sitio a otro.
    pub fn forget_book(&self) {
        self.imp().lines.take();
        self.imp().chart_sheets.take();
    }

    fn lines(&self, wb: &Arc<Workbook>, si: usize, sheet: &Sheet) -> Rc<Lines> {
        let mut cache = self.imp().lines.borrow_mut();
        if let Some(lines) = cache.as_ref().filter(|l| Arc::ptr_eq(&l.wb, wb) && l.sheet == si) {
            return lines.clone();
        }
        let lines = Rc::new(Lines::new(wb, si, sheet));
        *cache = Some(lines.clone());
        self.imp().charts.borrow_mut().clear();
        // Las escalas de color y las bandas de una tabla dependen de todas sus celdas.
        self.imp().cf.take();
        lines
    }

    pub(super) fn geometry(&self) -> Option<Geometry> {
        self.read(|d| self.geometry_of(d))
    }

    pub(super) fn geometry_of(&self, d: &Document) -> Geometry {
        let sheet = d.sheet();
        let lines = self.resized_lines().unwrap_or_else(|| self.lines(d.wb(), d.sheet_index(), sheet));
        let z = (sheet.zoom.max(10) as f64) / 100.0;
        let scroll = (self.hadj().map_or(0.0, |a| a.value().round()), self.vadj().map_or(0.0, |a| a.value().round()));
        let frozen = sheet.freeze.unwrap_or_default();
        let size = (self.width() as f64, self.height() as f64);
        let gutter = lines.outline.size();
        let mut g = Geometry { lines, z, head: gutter, gutter, scroll, frozen, size };
        if sheet.show_headings {
            let digits = (g.row_at(size.1) + 1).to_string().len().max(3) as f64;
            g.head = (gutter.0 + (digits * 8.0 + 14.0).round(), gutter.1 + 24.0);
        }
        g
    }

    /// El recorrido de las barras: lo que ocupa la hoja y un poco más; crece al llegar al final.
    pub(super) fn update_adjustments(&self) {
        let Some((g, used)) = self.read(|d| (self.geometry_of(d), d.sheet().used_range())) else { return };
        let (Some(h), Some(v)) = (self.hadj(), self.vadj()) else { return };
        let end = used.map_or(CellRef::default(), |r| r.end);
        let (fw, fh) = g.frozen_size();
        for (a, index, last, max, view, frozen) in [
            (&h, &g.lines.cols, end.col, MAX_COLS, g.size.0 - g.head.0 - fw, fw),
            (&v, &g.lines.rows, end.row, MAX_ROWS, g.size.1 - g.head.1 - fh, fh),
        ] {
            let page = view.max(1.0);
            let whole = (index.start(max) * g.z - frozen).max(page);
            let content = index.start((last + 1).min(max)) * g.z - frozen + page * 0.5;
            let upper = content.max(a.value() + page * 1.5).max(page).min(whole);
            a.configure(a.value().min(upper - page), 0.0, upper, 60.0, page * 0.9, page);
        }
    }

    fn reach(&self, a: &gtk::Adjustment, value: f64) {
        if value + a.page_size() > a.upper() {
            a.set_upper(value + a.page_size() * 1.5);
        }
    }

    pub fn scroll_to(&self, c: CellRef) {
        let Some(g) = self.geometry() else { return };
        let (Some(h), Some(v)) = (self.hadj(), self.vadj()) else { return };
        let (fw, fh) = g.frozen_size();
        // Las barras de desplazamiento flotan sobre la hoja: la celda activa no queda debajo.
        const BAR: f64 = 14.0;
        if c.col >= g.frozen.1 {
            let (x0, x1) = (g.x(c.col) - g.head.0 - fw, g.x_end(c.col) - g.head.0 - fw);
            let page = h.page_size();
            let move_by = if x0 < 0.0 || x1 - x0 > page - BAR { x0 } else { (x1 + BAR - page).max(0.0) };
            self.reach(&h, h.value() + move_by);
            h.set_value(h.value() + move_by);
        }
        if c.row >= g.frozen.0 {
            let (y0, y1) = (g.y(c.row) - g.head.1 - fh, g.y_end(c.row) - g.head.1 - fh);
            let page = v.page_size();
            let move_by = if y0 < 0.0 || y1 - y0 > page - BAR { y0 } else { (y1 + BAR - page).max(0.0) };
            self.reach(&v, v.value() + move_by);
            v.set_value(v.value() + move_by);
        }
    }

    pub(super) fn cell_rectangle(&self, c: CellRef) -> gdk::Rectangle {
        let Some(g) = self.geometry() else { return gdk::Rectangle::new(0, 0, 1, 1) };
        let r = g.rect(self.merged(c));
        gdk::Rectangle::new(r.x() as i32, r.y() as i32, r.width() as i32, r.height() as i32)
    }
    pub fn active_rectangle(&self) -> gdk::Rectangle {
        self.cell_rectangle(self.read(|d| d.selection().active).unwrap_or_default())
    }
    pub(super) fn merged(&self, c: CellRef) -> RangeRef {
        self.read(|d| d.sheet().merge_at(c)).flatten().unwrap_or(RangeRef::cell(c))
    }
}

/// La letra con la que se ve otra, para las comprobaciones.
pub fn shown_family(name: &str) -> std::rc::Rc<str> {
    paint::family(name)
}
