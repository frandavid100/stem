//! Imprimir, exportar a PDF y preparar la página de una hoja.
use super::{files, hear, ui::Ui};
use adw::prelude::*;
use gtk::{gio, glib};
use std::{cell::Cell, path::Path, rc::Rc, time::Duration};
use stem::{
    core::RangeRef,
    model::{Orientation, PrintSettings, paper},
    printing::{self, Fit, What},
    t,
};

/// Qué se quiere imprimir. Si no hay dónde elegir, no lo pregunta.
async fn ask(ui: &Rc<Ui>, title: String) -> Option<What> {
    let page = ui.page().filter(|p| p.grid.commit(false))?;
    let (here, cells, several) = {
        let doc = page.doc.borrow();
        let charts = page.grid.chart_sheets(&doc);
        let chart = match page.place() {
            super::ui::Place::Chart(i) => Some(charts.list.get(i)?.name.clone()),
            super::ui::Place::Sheet(_) => None,
        };
        let ranges = &doc.selection().ranges;
        // Unas celdas combinadas son una sola.
        let one = matches!(&ranges[..], [r] if r.is_single() || doc.sheet().merges.contains(r));
        let cells = (chart.is_none() && page.grid.selected_object().is_none() && !one).then(|| ranges.clone());
        let visible = doc.wb().sheets.iter().filter(|s| s.visibility == stem::model::sheet::Visibility::Visible).count();
        (chart.map_or(What::Sheet, What::Chart), cells, visible + charts.list.iter().filter(|c| !c.hidden).count() > 1)
    };
    if cells.is_none() && !several {
        return Some(here);
    }
    let mut choices = vec![(t!("This Sheet"), here)];
    if let Some(ranges) = cells {
        let names = ranges.iter().map(RangeRef::a1).collect::<Vec<_>>().join(", ");
        let label = if names.chars().count() > 30 { t!("Selected Cells") } else { t!("Selected Cells ({cells})", cells = names) };
        choices.push((label, What::Cells(ranges)));
    }
    if several {
        choices.push((t!("Whole Workbook"), What::Workbook));
    }
    let content = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let mut first: Option<gtk::CheckButton> = None;
    let checks: Vec<gtk::CheckButton> = choices
        .iter()
        .map(|(label, _)| {
            let check = gtk::CheckButton::builder().label(label).build();
            check.set_group(first.as_ref());
            first.get_or_insert_with(|| check.clone());
            content.append(&check);
            check
        })
        .collect();
    checks[0].set_active(true);
    let dialog = adw::AlertDialog::new(Some(&title), None);
    dialog.set_extra_child(Some(&content));
    dialog.add_responses(&[("cancel", &t!("Cancel")), ("next", &t!("Continue"))]);
    dialog.set_response_appearance("next", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("next"));
    dialog.set_close_response("cancel");
    if dialog.choose_future(Some(&ui.window)).await != "next" {
        return None;
    }
    let chosen = checks.iter().position(|c| c.is_active())?;
    Some(choices.swap_remove(chosen).1)
}

/// Hace el PDF aparte, para que la ventana siga respondiendo.
async fn make(ui: &Rc<Ui>, what: What) -> Option<Vec<u8>> {
    let job = ui.page()?.doc.borrow().to_print(what);
    ui.busy.start();
    let made = gio::spawn_blocking(move || job.pdf()).await;
    ui.busy.stop();
    match made.unwrap_or_else(|_| Err(t!("The pages could not be prepared"))) {
        Ok(pdf) => {
            if pdf.cut {
                ui.toast(&t!("Only the first {n} pages are included", n = printing::MOST_PAGES));
            }
            Some(pdf.bytes)
        }
        Err(e) => {
            ui.toast(&e);
            None
        }
    }
}

pub fn print(ui: &Rc<Ui>) {
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let Some(what) = ask(&ui, t!("Print")).await else { return };
        if let Some(pdf) = make(&ui, what).await {
            files::send(&ui, &pdf).await;
        }
    });
}

pub fn export_pdf(ui: &Rc<Ui>) {
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let Some(what) = ask(&ui, t!("Export as PDF")).await else { return };
        let Some(page) = ui.page() else { return };
        let name = Path::new(page.doc.borrow().title()).with_extension("pdf");
        let dialog = gtk::FileDialog::builder().title(t!("Export as PDF")).initial_name(name.to_string_lossy()).filters(&files::filters(&[("PDF".into(), &["pdf"])])).build();
        let Some(path) = dialog.save_future(Some(&ui.window)).await.ok().and_then(|f| f.path()) else { return };
        if let Some(pdf) = make(&ui, what).await {
            let result = gio::spawn_blocking(move || stem::document::write_pdf(&path, &pdf)).await.unwrap_or_else(|_| Err("panic".into()));
            ui.toast(&result.map_or_else(|e| e, |()| t!("PDF exported")));
        }
    });
}

fn combo(title: String, options: &[String], selected: usize) -> adw::ComboRow {
    let options: Vec<&str> = options.iter().map(String::as_str).collect();
    let row = adw::ComboRow::builder().title(title).model(&gtk::StringList::new(&options)).build();
    row.set_selected(selected as u32);
    row
}

fn entry(title: String, text: &str) -> adw::EntryRow {
    let row = adw::EntryRow::builder().title(title).use_markup(false).activates_default(true).build();
    row.set_text(text);
    row
}

/// Una fila que se abre y se activa a la vez, con sus campos dentro.
fn option(title: String, on: bool, rows: &[&adw::EntryRow]) -> adw::ExpanderRow {
    let row = adw::ExpanderRow::builder().title(title).show_enable_switch(true).enable_expansion(on).expanded(on).build();
    rows.iter().for_each(|r| row.add_row(*r));
    // Al activarla hay que ver con qué.
    row.connect_enable_expansion_notify(|row| row.set_expanded(row.enables_expansion()));
    row
}

fn lines_text(lines: Option<(u32, u32)>, columns: bool) -> String {
    let Some((a, b)) = lines else { return String::new() };
    let text = if columns { RangeRef::cols(a, b) } else { RangeRef::rows(a, b) }.a1();
    match text.split_once(':') {
        Some((a, b)) if a == b => a.to_string(),
        _ => text,
    }
}

/// Un encabezado o un pie: tres textos en los que se pueden poner datos del libro.
struct Header {
    row: adw::ExpanderRow,
    texts: [adw::EntryRow; 3],
}

impl Header {
    fn new(title: String, spec: &str) -> Header {
        let texts = printing::header_texts(spec);
        let names = [t!("Left"), t!("Middle"), t!("Right")];
        let row = adw::ExpanderRow::builder().title(title).use_markup(false).subtitle_lines(1).build();
        let texts: [adw::EntryRow; 3] = std::array::from_fn(|i| {
            let entry = entry(names[i].clone(), &texts[i]);
            let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["navigation-sidebar"]).build();
            let fields = printing::fields();
            fields.iter().for_each(|(_, name)| list.append(&hear::row(&gtk::Label::builder().label(name).xalign(0.0).build(), name, "")));
            let popover = gtk::Popover::builder().child(&list).build();
            list.connect_row_activated(glib::clone!(
                #[weak]
                entry,
                #[weak]
                popover,
                move |_, row| {
                    popover.popdown();
                    let Some(text) = fields.get(row.index() as usize).and_then(|(code, _)| printing::field(*code)) else { return };
                    // Donde estuviera el cursor.
                    let mut at = entry.position();
                    entry.insert_text(&text, &mut at);
                    entry.grab_focus_without_selecting();
                    entry.set_position(at);
                }
            ));
            let button = gtk::MenuButton::builder().icon_name("list-add-symbolic").popover(&popover).valign(gtk::Align::Center).tooltip_text(t!("Insert Data")).css_classes(["flat"]).build();
            entry.add_suffix(&button);
            row.add_row(&entry);
            entry
        });
        let header = Header { row, texts };
        header.summarize();
        header
    }

    fn read(&self) -> [String; 3] {
        std::array::from_fn(|i| self.texts[i].text().to_string())
    }

    fn summarize(&self) {
        let texts: Vec<String> = self.read().iter().map(|t| t.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty()).collect();
        self.row.set_subtitle(&if texts.is_empty() { t!("None") } else { texts.join(" · ") });
    }
}

const PAPERS: [&str; 5] = ["A4", "A3", "A5", "Letter", "Legal"];

/// Un archivo que no dice su papel va en el habitual.
fn stated(paper: &str) -> &'static str {
    paper::canonical(paper).unwrap_or(if paper.is_empty() { printing::usual_paper() } else { "Letter" })
}

fn paper_name(paper: &str) -> String {
    match paper {
        "Letter" => t!("Letter"),
        "Legal" => t!("Legal"),
        other => other.to_string(),
    }
}

struct Form {
    before: PrintSettings,
    papers: Vec<String>,
    paper: adw::ComboRow,
    orientation: adw::ComboRow,
    margins: adw::ComboRow,
    /// Izquierda, derecha, arriba y abajo.
    sides: [adw::SpinRow; 4],
    unit: f64,
    fits: Vec<Fit>,
    fit: adw::ComboRow,
    percent: adw::SpinRow,
    area: adw::ExpanderRow,
    range: adw::EntryRow,
    /// El área del archivo cuando son varios rangos o una tabla: se conserva si no se toca.
    kept: Option<String>,
    repeat: adw::ExpanderRow,
    rows: adw::EntryRow,
    columns: adw::EntryRow,
    header: Header,
    footer: Header,
}

/// Lee un campo y lo señala si no se entiende.
fn read<T>(row: &adw::EntryRow, parse: impl Fn(&str) -> Option<T>) -> Option<Option<T>> {
    let text = row.text();
    let value = if text.trim().is_empty() { Some(None) } else { parse(text.trim()).map(Some) };
    hear::set_wrong(row, value.is_none());
    value
}

impl Form {
    fn new(before: PrintSettings, kept: Option<String>, selection: String, frozen: u32) -> Form {
        let mut papers: Vec<String> = PAPERS.iter().map(|p| p.to_string()).collect();
        let current = stated(&before.paper).to_string();
        if !papers.contains(&current) {
            papers.insert(0, current.clone());
        }
        let at = papers.iter().position(|p| *p == current).unwrap_or_default();
        let paper = combo(t!("Paper Size"), &papers.iter().map(|p| paper_name(p)).collect::<Vec<_>>(), at);
        let orientation = combo(t!("Orientation"), &[t!("Portrait"), t!("Landscape")], (before.orientation == Orientation::Landscape).into());

        let named = printing::margins_named(&before.margins);
        let margins = combo(t!("Margins"), &[t!("Normal"), t!("Narrow"), t!("Wide"), t!("Custom Margins")], named.unwrap_or(3));
        let (unit, name) = if printing::in_inches() { (1.0, t!("in")) } else { (2.54, t!("cm")) };
        let titles = [t!("Left"), t!("Right"), t!("Top"), t!("Bottom")];
        let sides: [adw::SpinRow; 4] = std::array::from_fn(|i| {
            let row = adw::SpinRow::with_range(0.0, 20.0 * unit, 0.1);
            row.set_digits(2);
            row.set_title(&format!("{} ({name})", titles[i]));
            row.set_value(f64::from(before.margins[i]) * unit);
            row
        });

        let now = Fit::of(&before);
        let mut fits = vec![(Fit::Actual, t!("Actual Size")), (Fit::Columns, t!("Fit to Width")), (Fit::Page, t!("All on One Page")), (Fit::Percent, t!("Percentage"))];
        if now == Fit::Kept {
            let text = match before.fit_to {
                Some((wide, tall)) if wide > 0 && tall > 0 => t!("{wide} × {tall} Pages", wide = wide, tall = tall),
                _ => t!("As in the File"),
            };
            fits.insert(0, (Fit::Kept, text));
        }
        let (fits, names): (Vec<Fit>, Vec<String>) = fits.into_iter().unzip();
        let fit = combo(t!("Scale"), &names, fits.iter().position(|f| *f == now).unwrap_or_default());
        let percent = adw::SpinRow::with_range(10.0, 400.0, 5.0);
        percent.set_title(&t!("Percentage"));
        percent.set_value(before.scale.into());

        let range = entry(t!("Cells, Such as A1:F40"), &kept.clone().unwrap_or_else(|| before.print_area.map_or(selection, |r| r.a1())));
        let area = option(t!("Print Only Some Cells"), before.print_area.is_some() || kept.is_some(), &[&range]);
        let repeats = before.title_rows.is_some() || before.title_cols.is_some();
        // Lo habitual es repetir la cabecera, que son las filas inmovilizadas si las hay.
        let first = if repeats { before.title_rows } else { Some((0, frozen.clamp(1, 10) - 1)) };
        let rows = entry(t!("Rows, Such as 1:2"), &lines_text(first, false));
        let columns = entry(t!("Columns, Such as A:B"), &lines_text(before.title_cols, true));
        let repeat = option(t!("Repeat Rows on Every Page"), repeats, &[&rows, &columns]);
        let header = Header::new(t!("Header"), &before.header);
        let footer = Header::new(t!("Footer"), &before.footer);
        Form { before, papers, paper, orientation, margins, sides, unit, fits, fit, percent, area, range, kept, repeat, rows, columns, header, footer }
    }

    fn page(&self) -> adw::PreferencesPage {
        let page = adw::PreferencesPage::new();
        let group = |rows: &[&gtk::Widget]| {
            let group = adw::PreferencesGroup::new();
            rows.iter().for_each(|r| group.add(*r));
            page.add(&group);
            group
        };
        let [left, right, top, bottom] = &self.sides;
        group(&[self.paper.upcast_ref(), self.orientation.upcast_ref(), self.margins.upcast_ref(), top.upcast_ref(), bottom.upcast_ref(), left.upcast_ref(), right.upcast_ref(), self.fit.upcast_ref(), self.percent.upcast_ref()]);
        group(&[self.area.upcast_ref(), self.repeat.upcast_ref()]);
        let words = group(&[self.header.row.upcast_ref(), self.footer.row.upcast_ref()]);
        if self.before.different_first || self.before.different_odd_even {
            words.set_description(Some(&t!("This file has other headers or footers for the first page or the even pages. They stay as they are.")));
        }
        page
    }

    /// Enseña solo los campos que hacen falta.
    fn refresh(&self) {
        let custom = self.margins.selected() == 3;
        self.sides.iter().for_each(|s| s.set_visible(custom));
        self.percent.set_visible(self.fits.get(self.fit.selected() as usize) == Some(&Fit::Percent));
        self.header.summarize();
        self.footer.summarize();
    }

    fn keeps_area(&self) -> bool {
        self.area.enables_expansion() && self.kept.as_deref() == Some(self.range.text().trim())
    }
    /// El área del archivo deja de valer.
    fn drops_area(&self) -> bool {
        self.kept.is_some() && !self.keeps_area()
    }

    /// Los ajustes elegidos, si se entienden todos.
    fn read(&self) -> Option<PrintSettings> {
        let mut new = self.before.clone();
        if let Some(paper) = self.papers.get(self.paper.selected() as usize)
            && stated(&new.paper) != paper
        {
            new.paper = paper.clone();
        }
        new.orientation = if self.orientation.selected() == 1 { Orientation::Landscape } else { Orientation::Portrait };
        match printing::MARGINS.get(self.margins.selected() as usize) {
            Some(named) => {
                if printing::margins_named(&new.margins) != Some(self.margins.selected() as usize) {
                    new.margins = *named;
                }
            }
            None => {
                for (row, margin) in self.sides.iter().zip(&mut new.margins) {
                    // Lo que no se ha tocado no se redondea.
                    if (f64::from(*margin) * self.unit - row.value()).abs() > 0.0051 {
                        *margin = (row.value() / self.unit) as f32;
                    }
                }
            }
        }
        self.fits.get(self.fit.selected() as usize)?.apply(&mut new, self.percent.value() as u16);
        // Se leen todos, para señalar todos los que estén mal.
        let same = self.keeps_area();
        let area = read(&self.range, |t| if same { Some(RangeRef::default()) } else { RangeRef::parse(&t.replace('$', "").to_uppercase()) });
        let rows = read(&self.rows, |t| printing::lines(t, false));
        let columns = read(&self.columns, |t| printing::lines(t, true));
        new.print_area = if same { self.before.print_area } else if self.area.enables_expansion() { area? } else { None };
        (new.title_rows, new.title_cols) = if self.repeat.enables_expansion() { (rows?, columns?) } else { (None, None) };
        for (header, spec) in [(&self.header, &mut new.header), (&self.footer, &mut new.footer)] {
            *spec = printing::header(spec, &header.read());
            let long = spec.chars().count() > printing::LONGEST_HEADER;
            header.texts.iter().for_each(|t| hear::set_wrong(t, long));
            if long {
                return None;
            }
        }
        // Un `pageSetup` que no dice el papel quiere decir Carta, así que con otro cambio se dice.
        if new.paper.is_empty() && new != self.before {
            new.paper = stated("").into();
        }
        Some(new)
    }

    fn connect(&self, changed: impl Fn() + Clone + 'static) {
        for combo in [&self.paper, &self.orientation, &self.margins, &self.fit] {
            let changed = changed.clone();
            combo.connect_selected_notify(move |_| changed());
        }
        for spin in self.sides.iter().chain([&self.percent]) {
            let changed = changed.clone();
            spin.connect_value_notify(move |_| changed());
        }
        for row in [&self.area, &self.repeat] {
            let changed = changed.clone();
            row.connect_enable_expansion_notify(move |_| changed());
        }
        for entry in [&self.range, &self.rows, &self.columns].into_iter().chain(&self.header.texts).chain(&self.footer.texts) {
            let changed = changed.clone();
            entry.connect_changed(move |_| changed());
        }
    }
}

pub fn page_setup(ui: &Rc<Ui>) {
    let Some(page) = ui.page().filter(|p| p.grid.commit(false)) else { return };
    let (wb, name, before, kept, selection, frozen) = {
        let doc = page.doc.borrow();
        let sheet = doc.sheet();
        let selected = doc.selection().current();
        let range = if selected.is_single() { sheet.used_range().map(|r| r.a1()).unwrap_or_default() } else { selected.a1() };
        (doc.wb().clone(), sheet.name.clone(), sheet.print.clone(), printing::kept_area(doc.wb(), doc.sheet_index()), range, sheet.freeze.map_or(0, |f| f.0))
    };
    let form = Rc::new(Form::new(before, kept, selection, frozen));
    let title = adw::WindowTitle::new(&t!("Page Setup"), &name);
    let cancel = gtk::Button::with_label(&t!("Cancel"));
    let apply = gtk::Button::builder().label(t!("Apply")).css_classes(["suggested-action"]).build();
    let header = adw::HeaderBar::builder().title_widget(&title).show_start_title_buttons(false).show_end_title_buttons(false).build();
    header.pack_start(&cancel);
    header.pack_end(&apply);
    let view = adw::ToolbarView::builder().content(&form.page()).build();
    view.add_top_bar(&header);
    let dialog = adw::Dialog::builder().title(t!("Page Setup")).content_width(480).content_height(650).child(&view).default_widget(&apply).focus_widget(&form.paper).build();

    let wait: Rc<Cell<u32>> = Rc::default();
    let changed = {
        let (form, apply, title) = (Rc::downgrade(&form), apply.downgrade(), title.downgrade());
        move || {
            let (Some(form), Some(apply)) = (form.upgrade(), apply.upgrade()) else { return };
            form.refresh();
            let settings = form.read();
            apply.set_sensitive(settings.is_some());
            let drop = form.drops_area();
            wait.set(wait.get() + 1);
            let Some(settings) = settings else { return };
            // Las páginas se cuentan aparte, cuando se deja de teclear.
            let (turn, wait, wb, name, title) = (wait.get(), wait.clone(), wb.clone(), name.clone(), title.clone());
            glib::spawn_future_local(async move {
                glib::timeout_future(Duration::from_millis(150)).await;
                if wait.get() != turn {
                    return;
                }
                let count = gio::spawn_blocking(move || printing::count(&wb, &settings, drop)).await;
                if let (Ok(count), Some(title), true) = (count, title.upgrade(), wait.get() == turn) {
                    let pages = if count == 1 { t!("1 page") } else { t!("{n} pages", n = count) };
                    title.set_subtitle(&format!("{name} · {pages}"));
                }
            });
        }
    };
    changed();
    form.connect(changed);
    cancel.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));
    apply.connect_clicked(glib::clone!(
        #[weak]
        ui,
        #[weak]
        dialog,
        #[strong]
        form,
        move |_| {
            let Some(new) = form.read() else { return };
            dialog.close();
            if let Some(params) = printing::changes(&form.before, &new, form.drops_area()) {
                ui.run("pageLayout.pageSetup", params);
            }
        }
    ));
    dialog.present(Some(&ui.window));
}

/// Si abrir y aceptar sin tocar nada deja la hoja como estaba. Para las pruebas con libros.
pub fn keeps(settings: &PrintSettings, kept: Option<String>) -> bool {
    let form = Form::new(settings.clone(), kept, String::new(), 0);
    form.read().as_ref() == Some(settings) && !form.drops_area()
}
