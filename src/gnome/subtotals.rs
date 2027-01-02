//! La ventanita de los subtotales.
use super::ui::Ui;
use adw::prelude::*;
use gtk::glib;
use std::{cell::Cell, rc::Rc};
use stem::{
    subtotals::{self, Choice, Function},
    t,
};

pub fn edit(ui: &Rc<Ui>) {
    let Some(page) = ui.page().filter(|p| p.grid.commit(false)) else { return };
    let found = subtotals::list(&page.doc.borrow());
    let Some(list) = found else { return ui.toast(&t!("Choose a cell in a list with a name over each column")) };
    let active = page.doc.borrow().selection().active.col;
    let names: Vec<&str> = list.columns.iter().map(|c| c.name.as_str()).collect();
    let combo = |title: String, names: &[&str], selected: usize| {
        let row = adw::ComboRow::builder().title(title).use_markup(false).model(&gtk::StringList::new(names)).build();
        row.set_selected(selected as u32);
        row
    };
    // Se agrupa por la columna en la que se está; si es de números, por la primera que no lo sea.
    let was = list.now.clone();
    let named = |index: u32| list.columns.iter().position(|c| c.index == index && !c.numbers);
    let by = combo(t!("Group By"), &names, was.as_ref().and_then(|w| list.columns.iter().position(|c| c.index == w.by)).or_else(|| named(active)).or_else(|| list.columns.iter().position(|c| !c.numbers)).unwrap_or(0));
    by.set_subtitle_lines(2);
    let functions = Function::ALL.map(Function::name);
    let sums = list.columns.iter().any(|c| c.numbers);
    let function = combo(t!("Calculate"), &functions.each_ref().map(String::as_str), was.as_ref().and_then(|w| Function::ALL.iter().position(|f| *f == w.function)).unwrap_or(usize::from(!sums)));
    let first = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    first.append(&by);
    first.append(&function);
    // Como en Excel, de entrada el último número.
    let last = list.columns.iter().rposition(|c| c.numbers).unwrap_or(list.columns.len() - 1);
    let second = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
    let checks: Vec<(adw::ActionRow, gtk::CheckButton)> = list
        .columns
        .iter()
        .enumerate()
        .map(|(i, column)| {
            let check = gtk::CheckButton::builder().active(was.as_ref().map_or(i == last, |w| w.columns.contains(&column.index))).valign(gtk::Align::Center).build();
            let row = adw::ActionRow::builder().title(&column.name).use_markup(false).activatable_widget(&check).build();
            row.add_prefix(&check);
            second.append(&row);
            (row, check)
        })
        .collect();
    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.append(&first);
    content.append(&gtk::Label::builder().label(t!("Columns")).xalign(0.0).css_classes(["heading"]).build());
    content.append(&gtk::ScrolledWindow::builder().child(&second).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(240).build());

    let dialog = adw::AlertDialog::new(Some(&t!("Subtotals")), None);
    dialog.set_extra_child(Some(&content));
    dialog.add_response("cancel", &t!("Cancel"));
    if list.now.is_some() {
        dialog.add_response("remove", &t!("Remove"));
        dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    }
    dialog.add_response("save", &t!("Apply"));
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    dialog.set_focus(Some(&by));

    let list = Rc::new(list);
    let now = {
        let (list, by, function, checks) = (list.clone(), by.clone(), function.clone(), checks.clone());
        Rc::new(move || {
            let by = list.columns[(by.selected() as usize).min(list.columns.len() - 1)].index;
            let function = Function::ALL[(function.selected() as usize).min(4)];
            // Contar vale para cualquier columna; lo demás, para las que tienen números.
            let offered = |i: usize| list.columns[i].index != by && (list.columns[i].numbers || function == Function::Count);
            for (i, (row, _)) in checks.iter().enumerate() {
                row.set_visible(offered(i));
            }
            let columns = (0..checks.len()).filter(|i| offered(*i) && checks[*i].1.is_active()).map(|i| list.columns[i].index).collect();
            Choice { range: list.range, by, function, columns }
        })
    };
    let sorted = Rc::new(Cell::new(u32::MAX));
    let refresh = {
        let (now, by, page, dialog) = (now.clone(), by.clone(), page.clone(), dialog.downgrade());
        Rc::new(move || {
            let choice = now();
            if sorted.replace(choice.by) != choice.by {
                let doc = page.doc.borrow();
                let sort = subtotals::scattered(doc.wb(), doc.sheet(), choice.range, choice.by);
                by.set_subtitle(&if sort { t!("The rows will be sorted by this column") } else { String::new() });
            }
            if let Some(dialog) = dialog.upgrade() {
                dialog.set_response_enabled("save", !choice.columns.is_empty());
            }
        })
    };
    refresh();
    for row in [&by, &function] {
        let refresh = refresh.clone();
        row.connect_selected_notify(move |_| refresh());
    }
    for (_, check) in &checks {
        let refresh = refresh.clone();
        check.connect_toggled(move |_| refresh());
    }
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let answer = dialog.choose_future(Some(&ui.window)).await;
        let result = match answer.as_str() {
            "save" => page.doc.borrow_mut().put_subtotals(&now()),
            "remove" => page.doc.borrow_mut().remove_subtotals(list.range),
            _ => return,
        };
        ui.finish(&page, result.map(|()| serde_json::Value::Null));
    });
}
