//! Elegir qué parte de los datos se trae: las páginas Filas, Columnas y Agrupar.
use super::{Look, Preview, Window, choose, hear};
use adw::prelude::*;
use gtk::{accessible::Property, gio, glib};
use std::{cell::Cell, rc::Rc, time::Duration};
use stem::{
    arrange::{self, Column, Condition, Group, Kind, Shape},
    model::query::{AggOp, FilterOp},
    t,
};

/// Mientras se escribe no se vuelve a calcular con cada letra.
const PAUSE: Duration = Duration::from_millis(250);

/// Qué datos enseña la página que está abierta.
pub(super) struct Open {
    preview: Preview,
    /// Con todas las columnas, para elegir filas.
    whole: bool,
}

/// Las tres filas de la ventana que llevan a cada página.
pub(super) struct Parts {
    pub list: gtk::ListBox,
    rows: [(adw::ActionRow, gtk::Label); 3],
}

impl Parts {
    pub(super) fn new() -> Parts {
        let list = super::list();
        list.update_property(&[Property::Label(&t!("Which Data"))]);
        let row = |title: String| {
            let row = adw::ActionRow::builder().title(title).activatable(true).build();
            let value = gtk::Label::builder().css_classes(["dim-label"]).ellipsize(gtk::pango::EllipsizeMode::End).build();
            row.add_suffix(&value);
            row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            list.append(&row);
            (row, value)
        };
        let rows = [row(t!("Rows")), row(t!("Columns")), row(t!("Group"))];
        Parts { list, rows }
    }

    pub(super) fn connect(&self, window: &Rc<Window>) {
        let opens: [fn(&Rc<Window>); 3] = [Window::open_rows, Window::open_columns, Window::open_group];
        for ((row, _), open) in self.rows.iter().zip(opens) {
            row.connect_activated(glib::clone!(
                #[weak]
                window,
                move |_| open(&window)
            ));
        }
    }

    /// Resume lo elegido.
    pub(super) fn show(&self, look: &Look, wb: &stem::model::Workbook) {
        let Shape { conditions, group, .. } = &look.shape;
        let ready: Vec<&Condition> = conditions.iter().filter(|c| c.is_ready(&look.columns, wb)).collect();
        let rows = match &ready[..] {
            [] => t!("All"),
            [one] => {
                let test = arrange::test_name(kind_of(&look.columns, &one.column), one.op, one.value.is_some()).to_lowercase();
                format!("{} {test} {}", one.column, one.value.as_deref().unwrap_or_default().trim()).trim_end().to_string()
            }
            more => t!("{n} conditions", n = more.len()),
        };
        let columns = amount_of_columns(look);
        let group = group.as_ref().map_or_else(|| t!("No"), |g| t!("By {name}", name = g.by));
        for ((row, label), value) in self.rows.iter().zip([rows, columns, group]) {
            label.set_label(&value);
            hear::describe(row, &value);
        }
    }
}

fn amount_of_columns(look: &Look) -> String {
    match &look.shape.columns {
        Some(chosen) => t!("{n} of {all}", n = chosen.len(), all = look.columns.len()),
        None => t!("All"),
    }
}

fn kind_of(columns: &[Column], name: &str) -> Kind {
    columns.iter().find(|c| c.name == name).map_or(Kind::Text, |c| c.kind)
}

fn heading(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).hexpand(true).css_classes(["heading"]).build()
}

fn body() -> gtk::Box {
    gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_top(12).margin_bottom(18).margin_start(18).margin_end(18).build()
}

fn combo(title: &str, names: &[String], at: usize) -> adw::ComboRow {
    let row = adw::ComboRow::builder().title(title).build();
    choose(&row, names, Some(at));
    hear::describe_choice(&row);
    row
}

fn clear(holder: &gtk::Box) {
    while let Some(child) = holder.first_child() {
        holder.remove(&child);
    }
}

impl Window {
    /// Abre una página. El teclado empieza en su primer control, y no en el botón de volver.
    fn push(self: &Rc<Self>, title: &str, body: &gtk::Box, first: Option<gtk::Widget>, open: Option<Open>) {
        let bar = adw::HeaderBar::builder().show_start_title_buttons(false).show_end_title_buttons(false).build();
        let view = adw::ToolbarView::builder().content(&super::scrolled(body)).build();
        view.add_top_bar(&bar);
        let page = adw::NavigationPage::builder().title(title).child(&view).build();
        let first = first.map(|w| w.downgrade());
        page.connect_shown(move |_| {
            if let Some(first) = first.as_ref().and_then(|w| w.upgrade()) {
                first.grab_focus();
            }
        });
        self.open.replace(open);
        self.show_parts(false);
        self.nav.push(&page);
    }

    /// Cambia lo elegido y vuelve a preparar la muestra.
    fn reshape(self: &Rc<Self>, edit: impl FnOnce(&mut Shape, &[Column])) {
        let changed = {
            let mut look = self.look.borrow_mut();
            let Some(Look { shape, columns, .. }) = look.as_mut() else { return };
            let before = shape.clone();
            edit(shape, columns);
            (before != *shape).then(|| look.as_ref().map(|l| (l.table.clone(), l.columns.clone(), l.shape.clone())))
        };
        let Some(Some((table, columns, shape))) = changed else { return };
        let ticket = self.asked.get().saturating_add(1);
        self.asked.set(ticket);
        self.accept.set_sensitive(false);
        self.busy.start();
        let this = self.clone();
        glib::spawn_future_local(async move {
            glib::timeout_future(PAUSE).await;
            if this.asked.get() != ticket {
                return;
            }
            let wb = this.page.doc.borrow().wb().clone();
            let done = gio::spawn_blocking(move || arrange::arrange(&wb, &table, &columns, &shape)).await;
            if this.asked.get() != ticket {
                return;
            }
            this.busy.stop();
            match done.unwrap_or_else(|_| Err(t!("Stem found something in it that it does not understand."))) {
                Ok(arranged) => {
                    if let Some(look) = this.look.borrow_mut().as_mut() {
                        look.arranged = arranged;
                    }
                    this.accept.set_sensitive(true);
                    this.show_parts(true);
                }
                Err(e) => {
                    this.nav.pop_to_tag("data");
                    this.fail(&e);
                }
            }
        });
    }

    /// Enseña lo que queda, en la ventana y en la página abierta.
    pub(super) fn show_parts(&self, say: bool) {
        let look = self.look.borrow();
        let Some(look) = look.as_ref() else { return };
        self.parts.show(look, self.page.doc.borrow().wb());
        let amount = self.amount_of(look, look.arranged.result.rows, look.shape.group.is_none());
        self.preview.show(&look.arranged.result, &amount);
        let mut said = amount;
        if let Some(open) = &*self.open.borrow() {
            if open.whole {
                said = self.amount_of(look, look.arranged.filtered.rows, true);
                open.preview.show(&look.arranged.filtered, &said);
            } else {
                open.preview.show(&look.arranged.result, &said);
            }
        }
        // Quien no ve la muestra sabe así si ha elegido bien.
        if say {
            posy_ui::access::announce(&self.nav, &said);
        }
    }

    fn open_rows(self: &Rc<Self>) {
        let holder = gtk::Box::new(gtk::Orientation::Vertical, 12);
        let add = gtk::Button::builder().child(&adw::ButtonContent::builder().icon_name("list-add-symbolic").label(t!("Add Condition")).build()).halign(gtk::Align::Center).css_classes(["pill"]).build();
        let preview = Preview::new();
        let body = body();
        body.append(&holder);
        body.append(&add);
        body.append(&preview.caption);
        body.append(&preview.sample);
        let none = self.look.borrow().as_ref().is_some_and(|l| l.shape.conditions.is_empty());
        if none {
            self.add_condition();
        }
        let first = self.fill_conditions(&holder, &add).into_iter().next();
        add.connect_clicked(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[weak]
            holder,
            move |add| {
                this.add_condition();
                if let Some(last) = this.fill_conditions(&holder, add).last() {
                    last.grab_focus();
                }
            }
        ));
        self.push(&t!("Rows"), &body, first.and_upcast(), Some(Open { preview, whole: true }));
    }

    fn add_condition(&self) {
        if let Some(look) = self.look.borrow_mut().as_mut()
            && let Some(first) = look.columns.first()
        {
            look.shape.conditions.push(Condition { column: first.name.clone(), op: FilterOp::Equals, value: Some(String::new()) });
        }
    }

    /// Las condiciones, cada una en su lista. Da el primer control de cada una.
    fn fill_conditions(self: &Rc<Self>, holder: &gtk::Box, add: &gtk::Button) -> Vec<adw::ComboRow> {
        clear(holder);
        let mut firsts = Vec::new();
        let (columns, conditions) = {
            let look = self.look.borrow();
            let Some(look) = look.as_ref() else { return firsts };
            (look.columns.clone(), look.shape.conditions.clone())
        };
        let names: Vec<String> = columns.iter().map(|c| c.name.clone()).collect();
        for (index, condition) in conditions.iter().enumerate() {
            let title = if index == 0 { t!("Bring Only the Rows Where") } else { t!("And Where") };
            let remove = gtk::Button::builder().icon_name("user-trash-symbolic").tooltip_text(t!("Remove Condition")).css_classes(["flat"]).build();
            remove.connect_clicked(glib::clone!(
                #[weak(rename_to = this)]
                self,
                #[weak]
                holder,
                #[weak]
                add,
                move |_| {
                    hear::leave(&this.ui.window);
                    this.reshape(|shape, _| {
                        shape.conditions.remove(index);
                    });
                    this.fill_conditions(&holder, &add);
                    add.grab_focus();
                }
            ));
            let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            head.append(&heading(&title));
            let list = super::list();
            list.update_property(&[Property::Label(&title)]);
            let column = combo(&t!("In the Column"), &names, names.iter().position(|n| *n == condition.column).unwrap_or(0));
            firsts.push(column.clone());
            let test = adw::ComboRow::builder().title(t!("Condition")).build();
            let value = adw::EntryRow::builder().title(t!("Value")).text(condition.value.as_deref().unwrap_or_default()).build();
            list.append(&column);
            list.append(&test);
            list.append(&value);
            let card = gtk::Box::new(gtk::Orientation::Vertical, 12);
            card.append(&head);
            card.append(&list);
            head.append(&remove);
            holder.append(&card);

            let filling = Rc::new(Cell::new(false));
            // Las comparaciones dependen de la columna; la que había sigue si también vale.
            let fill = {
                let (columns, filling, test, value) = (columns.clone(), filling.clone(), test.clone(), value.clone());
                move |condition: &Condition| {
                    let kind = kind_of(&columns, &condition.column);
                    let tests = tests_for(kind, condition);
                    let names: Vec<String> = tests.iter().map(|(op, value)| arrange::test_name(kind, *op, *value)).collect();
                    filling.set(true);
                    choose(&test, &names, tests.iter().position(|t| *t == (condition.op, condition.value.is_some())));
                    filling.set(false);
                    value.set_visible(condition.value.is_some());
                }
            };
            fill(condition);
            hear::describe_choice(&test);
            let mark = {
                let this = Rc::downgrade(self);
                move |value: &adw::EntryRow| {
                    let Some(this) = this.upgrade() else { return };
                    let look = this.look.borrow();
                    let Some(look) = look.as_ref() else { return };
                    let wrong = look.shape.conditions.get(index).is_some_and(|c| c.is_wrong(&look.columns, this.page.doc.borrow().wb()));
                    hear::set_wrong(value, wrong);
                }
            };
            mark(&value);
            let (again, on) = (fill.clone(), mark.clone());
            column.connect_selected_notify(glib::clone!(
                #[weak(rename_to = this)]
                self,
                #[weak]
                value,
                move |column| {
                    this.reshape(|shape, columns| {
                        let (Some(condition), Some(to)) = (shape.conditions.get_mut(index), columns.get(column.selected() as usize)) else { return };
                        condition.column = to.name.clone();
                        if !arrange::tests(to.kind).contains(&(condition.op, condition.value.is_some()))
                            && let Some((op, _)) = arrange::tests(to.kind).first()
                        {
                            condition.op = *op;
                        }
                    });
                    if let Some(condition) = this.condition(index) {
                        again(&condition);
                    }
                    on(&value);
                }
            ));
            let on = mark.clone();
            test.connect_selected_notify(glib::clone!(
                #[weak(rename_to = this)]
                self,
                #[weak]
                value,
                #[strong]
                filling,
                move |test| {
                    if filling.get() {
                        return;
                    }
                    let text = value.text();
                    this.reshape(|shape, columns| {
                        let Some(condition) = shape.conditions.get_mut(index) else { return };
                        let tests = tests_for(kind_of(columns, &condition.column), condition);
                        let Some((op, with)) = tests.get(test.selected() as usize) else { return };
                        condition.op = *op;
                        condition.value = with.then(|| text.to_string());
                    });
                    value.set_visible(this.condition(index).is_some_and(|c| c.value.is_some()));
                    on(&value);
                }
            ));
            value.connect_changed(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |value| {
                    this.reshape(|shape, _| {
                        if let Some(condition) = shape.conditions.get_mut(index).filter(|c| c.value.is_some()) {
                            condition.value = Some(value.text().to_string());
                        }
                    });
                    mark(value);
                }
            ));
        }
        firsts
    }

    fn condition(&self, index: usize) -> Option<Condition> {
        self.look.borrow().as_ref()?.shape.conditions.get(index).cloned()
    }

    fn open_columns(self: &Rc<Self>) {
        let Some((columns, chosen)) = self.look.borrow().as_ref().map(|l| (l.columns.clone(), l.shape.chosen(&l.columns))) else { return };
        let amount = gtk::Label::builder().css_classes(["dim-label", "numeric"]).build();
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        head.append(&heading(&t!("Columns to Bring")));
        head.append(&amount);
        let list = super::list();
        list.update_property(&[Property::Label(&t!("Columns to Bring"))]);
        let checks: Rc<Vec<gtk::CheckButton>> =
            Rc::new(columns.iter().map(|c| gtk::CheckButton::builder().active(chosen.contains(&c.name)).valign(gtk::Align::Center).build()).collect());
        // Sin ninguna columna no habría datos: la última no se puede quitar.
        let count = {
            let (checks, amount) = (checks.clone(), amount.clone());
            move || {
                let on = checks.iter().filter(|c| c.is_active()).count();
                amount.set_label(&t!("{n} of {all}", n = on, all = checks.len()));
                checks.iter().for_each(|c| c.set_sensitive(on > 1 || !c.is_active()));
            }
        };
        count();
        let mut first = None;
        for (column, check) in columns.iter().zip(checks.iter()) {
            let row = adw::ActionRow::builder().title(glib::markup_escape_text(&column.name)).activatable_widget(check).build();
            row.add_prefix(check);
            row.add_suffix(&gtk::Label::builder().label(&column.example).css_classes(["dim-label", "numeric"]).ellipsize(gtk::pango::EllipsizeMode::End).max_width_chars(28).build());
            // El teclado va por las filas, y son ellas las que dicen si están marcadas.
            check.set_can_focus(false);
            hear::describe(&row, &column.example);
            hear::follow_check(&row, check);
            first.get_or_insert_with(|| row.clone());
            list.append(&row);
            let (count, checks, name) = (count.clone(), Rc::downgrade(&checks), column.name.clone());
            check.connect_toggled(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |check| {
                    let Some(checks) = checks.upgrade() else { return };
                    count();
                    this.reshape(|shape, columns| {
                        let all = columns.iter().zip(checks.iter()).filter(|(_, c)| c.is_active()).map(|(c, _)| c.name.clone());
                        shape.choose(all.collect(), columns);
                        // Una que vuelve se suma como las demás solo si se elige al agrupar.
                        if !check.is_active()
                            && let Some(group) = &mut shape.group
                        {
                            group.totals.retain(|(total, _)| *total != name);
                        }
                    });
                }
            ));
        }
        // Las marcas viven mientras está la página.
        let body = body();
        body.connect_destroy(move |_| {
            let _ = &checks;
        });
        body.append(&head);
        body.append(&list);
        self.push(&t!("Columns"), &body, first.and_upcast(), None);
    }

    fn open_group(self: &Rc<Self>) {
        let Some((columns, shape)) = self.look.borrow().as_ref().map(|l| (l.columns.clone(), l.shape.clone())) else { return };
        let chosen = shape.chosen(&columns);
        let by = super::list();
        by.update_property(&[Property::Label(&t!("Group"))]);
        let names: Vec<String> = std::iter::once(t!("Do Not Group")).chain(chosen.iter().cloned()).collect();
        let at = shape.group.as_ref().and_then(|g| chosen.iter().position(|n| *n == g.by)).map_or(0, |i| i + 1);
        let key = combo(&t!("One Row for Each"), &names, at);
        by.append(&key);
        let rest = gtk::Box::new(gtk::Orientation::Vertical, 12);
        self.fill_totals(&rest);
        key.connect_selected_notify(glib::clone!(
            #[weak(rename_to = this)]
            self,
            #[weak]
            rest,
            move |key| {
                this.reshape(|shape, columns| {
                    let chosen = shape.chosen(columns);
                    shape.group = (key.selected() as usize).checked_sub(1).and_then(|i| chosen.get(i)).map(|by| Group::new(by, columns, &chosen));
                });
                this.fill_totals(&rest);
            }
        ));
        let preview = Preview::new();
        let body = body();
        body.append(&by);
        body.append(&rest);
        body.append(&preview.caption);
        body.append(&preview.sample);
        self.push(&t!("Group"), &body, Some(key.upcast()), Some(Open { preview, whole: false }));
    }

    /// Lo que se calcula de las columnas por las que no se agrupa.
    fn fill_totals(self: &Rc<Self>, rest: &gtk::Box) {
        clear(rest);
        let Some((columns, shape)) = self.look.borrow().as_ref().map(|l| (l.columns.clone(), l.shape.clone())) else { return };
        rest.set_visible(shape.group.is_some());
        let Some(group) = &shape.group else { return };
        let chosen = shape.chosen(&columns);
        let list = super::list();
        list.update_property(&[Property::Label(&t!("From the Other Columns"))]);
        for name in chosen.iter().filter(|n| **n != group.by) {
            let kind = kind_of(&columns, name);
            let now = group.totals.iter().find(|(n, _)| n == name).map(|(_, op)| *op);
            let mut ops: Vec<AggOp> = arrange::totals(kind).to_vec();
            if let Some(op) = now.filter(|op| !ops.contains(op)) {
                ops.push(op);
            }
            let names: Vec<String> = std::iter::once(t!("Do Not Include")).chain(ops.iter().map(|op| arrange::total_name(kind, *op))).collect();
            let row = combo(&glib::markup_escape_text(name), &names, now.and_then(|op| ops.iter().position(|o| *o == op)).map_or(0, |i| i + 1));
            let name = name.clone();
            row.connect_selected_notify(glib::clone!(
                #[weak(rename_to = this)]
                self,
                move |row| {
                    let op = (row.selected() as usize).checked_sub(1).and_then(|i| ops.get(i)).copied();
                    this.reshape(|shape, columns| {
                        let chosen = shape.chosen(columns);
                        let Some(group) = &mut shape.group else { return };
                        group.totals.retain(|(n, _)| *n != name);
                        group.totals.extend(op.map(|op| (name.clone(), op)));
                        // En el orden en que estaban las columnas.
                        group.totals.sort_by_key(|(n, _)| chosen.iter().position(|c| c == n));
                    });
                }
            ));
            list.append(&row);
        }
        let count = adw::SwitchRow::builder().title(t!("Number of Rows")).active(group.count.is_some()).build();
        count.connect_active_notify(glib::clone!(
            #[weak(rename_to = this)]
            self,
            move |count| {
                this.reshape(|shape, columns| {
                    let Some(group) = &mut shape.group else { return };
                    // Dos columnas no se pueden llamar igual.
                    let free = |name: &String| !columns.iter().any(|c| c.name.to_lowercase() == name.to_lowercase());
                    let mut names = std::iter::once(t!("Number of Rows")).chain((2..).map(|n| format!("{} {n}", t!("Number of Rows"))));
                    group.count = count.is_active().then(|| names.find(free)).flatten();
                });
            }
        ));
        list.append(&count);
        rest.append(&heading(&t!("From the Other Columns")));
        rest.append(&list);
    }
}

/// Las comparaciones que se ofrecen, con la que ya hubiera aunque no sea corriente.
fn tests_for(kind: Kind, condition: &Condition) -> Vec<(FilterOp, bool)> {
    let mut tests = arrange::tests(kind);
    let now = (condition.op, condition.value.is_some());
    if !tests.contains(&now) {
        tests.push(now);
    }
    tests
}
