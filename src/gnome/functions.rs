//! La lista de todas las funciones, por temas, con lo que hace cada una.
use super::{hear, ui::Ui};
use adw::prelude::*;
use gtk::{gdk, glib};
use std::{cell::RefCell, rc::Rc};
use stem::{document::Document, function_help, t};

fn row(index: usize, entry: &function_help::Entry) -> gtk::ListBoxRow {
    let (name, arguments) = entry.signature.split_at(entry.name.len());
    let signature = format!("<b>{}</b>{}", glib::markup_escape_text(name), glib::markup_escape_text(arguments));
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).margin_top(6).margin_bottom(6).build();
    for (text, class) in [(signature.as_str(), "signature"), (glib::markup_escape_text(entry.text).as_str(), "dim-label")] {
        content.append(&gtk::Label::builder().label(text).use_markup(true).wrap(true).xalign(0.0).css_classes([class]).build());
    }
    // La lista se ordena al buscar: cada fila recuerda cuál es.
    let row = hear::row(&content, &entry.signature, entry.text);
    row.set_widget_name(&index.to_string());
    row
}

fn index(row: &gtk::ListBoxRow) -> usize {
    row.widget_name().parse().unwrap_or_default()
}

/// Abre la lista. La función elegida se escribe donde está el cursor, o en una fórmula nueva.
pub fn show(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    let entries = Rc::new(function_help::all(Document::locale()));
    // Lo que se parece cada una a lo que se busca; sin búsqueda, todas igual.
    let ranks: Rc<RefCell<Vec<Option<u8>>>> = Rc::new(RefCell::new(vec![Some(0); entries.len()]));
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Browse).css_classes(["navigation-sidebar"]).build();
    posy_ui::access::one_stop(&list);
    for (i, entry) in entries.iter().enumerate() {
        list.append(&row(i, entry));
    }
    let empty = adw::StatusPage::builder().icon_name("edit-find-symbolic").title(t!("No Results Found")).css_classes(["compact"]).build();
    list.set_placeholder(Some(&empty));
    let search = gtk::SearchEntry::builder().placeholder_text(t!("Search Functions")).width_request(300).build();
    search.update_property(&[gtk::accessible::Property::Label(&t!("Search Functions"))]);
    let scroller = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&list).build();

    list.set_filter_func(glib::clone!(
        #[strong]
        ranks,
        move |row| ranks.borrow()[index(row)].is_some()
    ));
    list.set_sort_func(glib::clone!(
        #[strong]
        ranks,
        move |a, b| {
            // Lo que no se ve, al final: la primera fila es siempre la mejor.
            let place = |row| (ranks.borrow()[index(row)].unwrap_or(u8::MAX), index(row));
            place(a).cmp(&place(b)).into()
        }
    ));
    list.set_header_func(glib::clone!(
        #[strong]
        entries,
        #[weak]
        search,
        move |row, before| {
            let title = |r: &gtk::ListBoxRow| entries[index(r)].category.as_str();
            let starts = search.text().trim().is_empty() && before.map(title) != Some(title(row));
            let label = starts.then(|| gtk::Label::builder().label(title(row)).xalign(0.0).margin_top(12).margin_bottom(6).margin_start(12).css_classes(["heading"]).build());
            row.set_header(label.as_ref());
        }
    ));
    search.connect_search_changed(glib::clone!(
        #[strong]
        entries,
        #[weak]
        list,
        #[weak]
        scroller,
        move |search| {
            let text = search.text();
            let searching = !text.trim().is_empty();
            ranks.replace(entries.iter().map(|e| if searching { e.matches(&text) } else { Some(0) }).collect());
            list.invalidate_filter();
            list.invalidate_sort();
            list.invalidate_headers();
            let first = list.row_at_index(0).filter(|r| searching && ranks.borrow()[index(r)].is_some());
            list.select_row(first.as_ref());
            scroller.vadjustment().set_value(0.0);
        }
    ));
    search.connect_activate(glib::clone!(
        #[weak]
        list,
        move |_| {
            if let Some(row) = list.selected_row() {
                row.activate();
            }
        }
    ));
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(glib::clone!(
        #[weak]
        list,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_, key, _, _| {
            if key != gdk::Key::Down {
                return glib::Propagation::Proceed;
            }
            let row = list.selected_row().or_else(|| list.row_at_index(0));
            row.map_or(glib::Propagation::Proceed, |r| if r.grab_focus() { glib::Propagation::Stop } else { glib::Propagation::Proceed })
        }
    ));
    search.add_controller(keys);

    let header = adw::HeaderBar::builder().title_widget(&search).build();
    let view = adw::ToolbarView::builder().content(&scroller).build();
    view.add_top_bar(&header);
    let dialog = adw::Dialog::builder().title(t!("All Functions")).content_width(480).content_height(620).child(&view).focus_widget(&search).build();
    search.set_key_capture_widget(Some(&dialog));
    // Escape cierra la lista: el buscador se lo queda y no llega al diálogo.
    search.connect_stop_search(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));
    list.connect_row_activated(glib::clone!(
        #[weak]
        dialog,
        move |_, row| {
            dialog.close();
            page.grid.insert_function(&entries[index(row)].name);
        }
    ));
    dialog.present(Some(&ui.window));
}
