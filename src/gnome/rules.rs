//! El diálogo de las reglas de color: las que hay en la hoja y, en otra página, la que se crea o se cambia.
use super::{
    hear,
    ui::{Page, Place, Ui},
};
use adw::prelude::*;
use gtk::glib;
use std::{cell::RefCell, rc::Rc};
use stem::{
    core::{CellRef, RangeRef},
    model::{CfRule, Color, CondFormat, PatternType, Style, Theme},
    rules::{self, Choice, When},
    t,
};

/// Un libro puede traer miles, de copiar y pegar celdas; las que siguen no se usan desde aquí.
const MOST_ROWS: usize = 100;

struct Dialog {
    ui: Rc<Ui>,
    page: Rc<Page>,
    dialog: adw::Dialog,
    views: adw::NavigationView,
    toasts: adw::ToastOverlay,
    list: gtk::Box,
}

pub fn show(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    if matches!(page.place(), Place::Chart(_)) {
        return ui.toast(&t!("This sheet is only a chart"));
    }
    if page.grid.is_editing() && !page.grid.commit(false) {
        return;
    }
    let (views, toasts) = (adw::NavigationView::new(), adw::ToastOverlay::new());
    toasts.set_child(Some(&views));
    let dialog = adw::Dialog::builder().title(t!("Color Rules")).content_width(460).child(&toasts).build();
    let list = gtk::Box::new(gtk::Orientation::Vertical, 24);
    let this = Rc::new(Dialog { ui: ui.clone(), page, dialog, views, toasts, list });
    if this.page.doc.borrow().rules().is_empty() {
        // Sin ninguna, se empieza por la primera.
        this.views.add(&this.clone().edit(None));
    } else {
        let add = gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text(t!("New Rule")).build();
        add.connect_clicked(glib::clone!(
            #[strong]
            this,
            move |_| this.views.push(&this.clone().edit(None))
        ));
        let header = adw::HeaderBar::new();
        header.pack_start(&add);
        this.fill();
        // El diálogo no crece al pasar a otra página: se le da sitio para la de una regla.
        this.dialog.set_content_height(440);
        this.views.add(&adw::NavigationPage::new(&framed(&header, &this.list), &t!("Color Rules")));
    }
    this.dialog.present(Some(&ui.window));
    // Los controles guardan el diálogo, y el diálogo los controles.
    this.dialog.connect_closed(glib::clone!(
        #[strong(rename_to = views)]
        this.views,
        #[strong(rename_to = list)]
        this.list,
        move |_| {
            views.replace(&[]);
            empty(&list);
        }
    ));
}

fn empty(list: &gtk::Box) {
    while let Some(child) = list.first_child() {
        list.remove(&child);
    }
}

fn framed(header: &adw::HeaderBar, content: &impl IsA<gtk::Widget>) -> adw::ToolbarView {
    let clamp = adw::Clamp::builder().child(content).maximum_size(560).margin_top(12).margin_bottom(24).margin_start(12).margin_end(12).build();
    let scrolled = gtk::ScrolledWindow::builder().child(&clamp).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).build();
    let view = adw::ToolbarView::builder().content(&scrolled).build();
    view.add_top_bar(header);
    view
}

fn boxed() -> gtk::ListBox {
    gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).valign(gtk::Align::Start).build()
}

fn combo(title: String, options: &[String]) -> adw::ComboRow {
    let options: Vec<&str> = options.iter().map(String::as_str).collect();
    adw::ComboRow::builder().title(title).model(&gtk::StringList::new(&options)).build()
}

fn paint(cr: &gtk::cairo::Context, [r, g, b]: [u8; 3]) {
    cr.set_source_rgb(f64::from(r) / 255.0, f64::from(g) / 255.0, f64::from(b) / 255.0);
}

/// Una celda con lo que pone la regla.
fn sample(rule: &CfRule, theme: &Theme) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().content_width(32).content_height(24).valign(gtk::Align::Center).css_classes(["rule-sample"]).overflow(gtk::Overflow::Hidden).build();
    let (rule, theme) = (rule.clone(), theme.clone());
    area.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (f64::from(w), f64::from(h));
        let rgb = |c: &Color, or: [u8; 3]| c.resolve(&theme).unwrap_or(or);
        paint(cr, [255; 3]);
        let _ = cr.paint();
        match &rule {
            CfRule::ColorScale { stops } => {
                let fade = gtk::cairo::LinearGradient::new(0.0, 0.0, w, 0.0);
                for (i, (_, color)) in stops.iter().enumerate() {
                    let [r, g, b] = rgb(color, [255; 3]).map(|v| f64::from(v) / 255.0);
                    fade.add_color_stop_rgb(i as f64 / (stops.len().max(2) - 1) as f64, r, g, b);
                }
                let _ = cr.set_source(&fade);
                let _ = cr.paint();
            }
            CfRule::DataBar { color, .. } => {
                let [r, g, b] = rgb(color, [0x63, 0x8e, 0xc6]).map(|v| f64::from(v) / 255.0);
                cr.set_source_rgba(r, g, b, 0.55);
                for (i, long) in [0.45, 0.85].into_iter().enumerate() {
                    cr.rectangle(3.0, 3.0 + i as f64 * h / 2.0, (w - 6.0) * long, h / 2.0 - 5.0);
                }
                let _ = cr.fill();
            }
            CfRule::IconSet { reverse, .. } => {
                let mut colors = [[0xc0, 0x1c, 0x28], [0xe5, 0xa5, 0x0a], [0x2e, 0xc2, 0x7e]];
                if *reverse {
                    colors.reverse();
                }
                for (i, color) in colors.into_iter().enumerate() {
                    paint(cr, color);
                    cr.arc(w * (i as f64 + 1.0) / 4.0, h / 2.0, 3.5, 0.0, std::f64::consts::TAU);
                    let _ = cr.fill();
                }
            }
            _ => {
                let plain = Style::default();
                let style = rule.style().unwrap_or(&plain);
                if style.fill.pattern != PatternType::None {
                    paint(cr, rgb(&style.fill.fg, [255; 3]));
                    let _ = cr.paint();
                }
                let weight = if style.font.bold { gtk::cairo::FontWeight::Bold } else { gtk::cairo::FontWeight::Normal };
                cr.select_font_face("sans-serif", gtk::cairo::FontSlant::Normal, weight);
                cr.set_font_size(12.0);
                paint(cr, rgb(&style.font.color, [0; 3]));
                if let Ok(size) = cr.text_extents("Aa") {
                    cr.move_to((w - size.width()) / 2.0 - size.x_bearing(), (h - size.height()) / 2.0 - size.y_bearing());
                    let _ = cr.show_text("Aa");
                }
            }
        }
    });
    area
}

/// Muestras entre las que se elige una.
struct Samples {
    row: adw::PreferencesRow,
    buttons: Vec<gtk::ToggleButton>,
    rules: Vec<CfRule>,
}

impl Samples {
    /// `own` es la que ya tenía la regla; si no es ninguna de `list`, va la primera.
    fn new(title: String, list: Vec<(String, CfRule)>, own: Option<CfRule>, same: impl Fn(&CfRule, &CfRule) -> bool, theme: &Theme) -> Samples {
        let found = own.as_ref().and_then(|own| list.iter().position(|(_, r)| same(own, r)));
        let extra = own.filter(|_| found.is_none()).map(|rule| (t!("As It Is"), rule));
        let list: Vec<_> = extra.into_iter().chain(list).collect();
        let strip = gtk::Box::builder().spacing(2).halign(gtk::Align::End).hexpand(true).build();
        let mut buttons: Vec<gtk::ToggleButton> = Vec::new();
        for (name, rule) in &list {
            let button = gtk::ToggleButton::builder().child(&sample(rule, theme)).tooltip_text(name).css_classes(["flat", "rule-choice"]).build();
            button.update_property(&[gtk::accessible::Property::Label(name)]);
            button.set_group(buttons.first());
            strip.append(&button);
            buttons.push(button);
        }
        if let Some(button) = buttons.get(found.unwrap_or(0)) {
            button.set_active(true);
        }
        let line = gtk::Box::builder().spacing(12).margin_top(8).margin_bottom(8).margin_start(12).margin_end(8).build();
        line.append(&gtk::Label::new(Some(&title)));
        line.append(&strip);
        let row = adw::PreferencesRow::builder().title(title).child(&line).activatable(false).focusable(false).build();
        Samples { row, buttons, rules: list.into_iter().map(|(_, r)| r).collect() }
    }

    fn picked(&self) -> &CfRule {
        &self.rules[self.buttons.iter().position(|b| b.is_active()).unwrap_or(0)]
    }
}

impl Dialog {
    fn fill(self: &Rc<Self>) {
        empty(&self.list);
        let doc = self.page.doc.borrow();
        let selected = doc.selection().ranges.clone();
        let (here, rest): (Vec<_>, Vec<_>) = doc.rules().into_iter().partition(|(_, r)| r.ranges.iter().any(|a| selected.iter().any(|b| a.intersects(b))));
        for (title, rules) in [(t!("In the Selected Cells"), here), (t!("In the Rest of the Sheet"), rest)] {
            if rules.is_empty() {
                continue;
            }
            let group = adw::PreferencesGroup::builder().title(title).build();
            for (index, rule) in rules.iter().take(MOST_ROWS) {
                group.add(&self.row(*index, rule, &doc.describe_rule(rule), &doc.wb().theme));
            }
            if rules.len() > MOST_ROWS {
                group.set_description(Some(&t!("The first {n} of {all}", n = MOST_ROWS, all = rules.len())));
            }
            self.list.append(&group);
        }
        if doc.rules().is_empty() {
            self.list.append(&gtk::Label::builder().label(t!("There are no color rules in this sheet")).css_classes(["dim-label"]).margin_top(48).build());
        }
    }

    fn row(self: &Rc<Self>, index: usize, rule: &CondFormat, text: &str, theme: &Theme) -> adw::ActionRow {
        let row = adw::ActionRow::builder().title(text).use_markup(false).title_lines(1).subtitle(rules::ranges_text(&rule.ranges)).subtitle_lines(1).activatable(true).build();
        row.add_prefix(&sample(&rule.rule, theme));
        let delete = gtk::Button::builder().icon_name("user-trash-symbolic").tooltip_text(t!("Delete Rule")).valign(gtk::Align::Center).css_classes(["flat"]).build();
        delete.connect_clicked(glib::clone!(
            #[strong(rename_to = this)]
            self,
            move |_| {
                let done = this.page.doc.borrow_mut().remove_rule(index);
                if this.finish(done) {
                    hear::leave(&this.ui.window);
                    this.fill();
                    if !this.list.child_focus(gtk::DirectionType::TabForward) {
                        this.views.child_focus(gtk::DirectionType::TabForward);
                    }
                }
            }
        ));
        row.add_suffix(&delete);
        row.connect_activated(glib::clone!(
            #[strong(rename_to = this)]
            self,
            move |_| this.views.push(&this.clone().edit(Some(index)))
        ));
        row
    }

    /// Los errores se dicen dentro del diálogo, que tapa los de la ventana.
    fn finish(&self, done: Result<(), String>) -> bool {
        match done {
            Ok(()) => {
                self.ui.finish(&self.page, Ok(serde_json::Value::Null));
                true
            }
            Err(e) => {
                self.toasts.add_toast(adw::Toast::builder().title(e).use_markup(false).build());
                false
            }
        }
    }

    /// La página de una regla, o de una nueva para lo seleccionado.
    fn edit(self: Rc<Self>, index: Option<usize>) -> adw::NavigationPage {
        let doc = self.page.doc.borrow();
        let old = index.and_then(|i| doc.sheet().cond_formats.get(i)).cloned();
        let theme = doc.wb().theme.clone();
        let ranges = old.as_ref().map_or_else(|| doc.selection().ranges.clone(), |r| r.ranges.clone());
        let at = RangeRef::top_left(&ranges).unwrap_or_default();
        let choice = old.as_ref().and_then(|r| doc.rule_choice(r));
        drop(doc);
        let rule = old.as_ref().map(|r| r.rule.clone());

        let cells = adw::EntryRow::builder().title(t!("Cells")).text(rules::ranges_text(&ranges)).activates_default(true).build();
        let show = combo(t!("Show"), &[t!("Color"), t!("Color Scale"), t!("Bars"), t!("Dots")]);
        let general = boxed();
        general.append(&cells);
        general.append(&show);

        let mut offered = When::OFFERED.to_vec();
        if let Some(when) = choice.as_ref().map(|c| c.when).filter(|w| !offered.contains(w)) {
            offered.insert(0, when);
        }
        let which = combo(t!("Which Cells"), &offered.iter().map(|w| w.name()).collect::<Vec<_>>());
        which.set_selected(choice.as_ref().and_then(|c| offered.iter().position(|w| *w == c.when)).unwrap_or(0) as u32);
        let entry = |i: usize| adw::EntryRow::builder().text(choice.as_ref().map_or("", |c| &c.values[i])).activates_default(true).build();
        let values = [entry(0), entry(1)];
        let count = adw::SpinRow::with_range(1.0, 1000.0, 1.0);
        hear::name_number(&count);
        count.set_title(&t!("How Many"));
        count.set_value(choice.as_ref().map_or(10, |c| c.count).into());
        let mut periods: Vec<String> = rules::PERIODS.map(String::from).into();
        let mut period_names: Vec<String> = rules::period_names().into();
        if let Some(other) = choice.as_ref().map(|c| &c.period).filter(|p| !periods.contains(p)) {
            periods.push(other.clone());
            period_names.push(other.clone());
        }
        let period = combo(t!("Date"), &period_names);
        period.set_selected(choice.as_ref().and_then(|c| periods.iter().position(|p| *p == c.period)).unwrap_or(0) as u32);
        let styled = |style: Style| CfRule::NoBlanks { style: Box::new(style) };
        let rgb = {
            let theme = theme.clone();
            move |c: &Color| c.resolve(&theme)
        };
        let colors = Samples::new(
            t!("Color"),
            rules::styles().map(|(name, style)| (name, styled(style))).into(),
            choice.as_ref().map(|c| styled(c.style.clone())),
            |a, b| a == b,
            &theme,
        );
        let own = |is: fn(&CfRule) -> bool| rule.clone().filter(is);
        let scales = Samples::new(
            t!("Colors"),
            rules::scales().into(),
            own(|r| matches!(r, CfRule::ColorScale { .. })),
            |a, b| matches!((a, b), (CfRule::ColorScale { stops: a }, CfRule::ColorScale { stops: b }) if a.len() == b.len() && a.iter().zip(b).all(|(a, b)| rgb(&a.1) == rgb(&b.1))),
            &theme,
        );
        let bars = Samples::new(
            t!("Color"),
            rules::bars().into(),
            own(|r| matches!(r, CfRule::DataBar { .. })),
            |a, b| matches!((a, b), (CfRule::DataBar { color: a, .. }, CfRule::DataBar { color: b, .. }) if rgb(a) == rgb(b)),
            &theme,
        );
        let high = combo(t!("Highest Values"), &[t!("Green"), t!("Red")]);
        high.set_selected(matches!(rule, Some(CfRule::IconSet { reverse: true, .. })).into());

        let details = boxed();
        for row in [which.upcast_ref::<gtk::Widget>(), values[0].upcast_ref(), values[1].upcast_ref(), count.upcast_ref(), period.upcast_ref(), colors.row.upcast_ref()] {
            details.append(row);
        }
        for row in [scales.row.upcast_ref::<gtk::Widget>(), bars.row.upcast_ref(), high.upcast_ref()] {
            details.append(row);
        }
        show.set_selected(match &rule {
            Some(CfRule::ColorScale { .. }) => 1,
            Some(CfRule::DataBar { .. }) => 2,
            Some(CfRule::IconSet { .. }) => 3,
            _ => 0,
        });
        let (scale_row, bar_row, color_row) = (scales.row.clone(), bars.row.clone(), colors.row.clone());
        let refresh = Rc::new(glib::clone!(
            #[weak]
            show,
            #[weak]
            which,
            #[weak(rename_to = first)]
            values[0],
            #[weak(rename_to = second)]
            values[1],
            #[weak]
            count,
            #[weak]
            period,
            #[weak]
            high,
            #[weak]
            scale_row,
            #[weak]
            bar_row,
            #[weak]
            color_row,
            #[strong]
            offered,
            move || {
                let (kind, when) = (show.selected(), offered[which.selected() as usize]);
                let (color, n) = (kind == 0, when.values());
                which.set_visible(color);
                color_row.set_visible(color);
                first.set_visible(color && n > 0);
                second.set_visible(color && n > 1);
                first.set_title(&match when {
                    When::Formula => t!("Formula for {cell}, Such as {example}", cell = at.a1(), example = format!("={}>10", at.a1())),
                    When::Is(_) if n == 2 => t!("From"),
                    When::Is(_) => t!("Value"),
                    _ => t!("Text"),
                });
                second.set_title(&t!("To"));
                count.set_visible(color && matches!(when, When::Highest | When::Lowest));
                period.set_visible(color && when == When::Dates);
                scale_row.set_visible(kind == 1);
                bar_row.set_visible(kind == 2);
                high.set_visible(kind == 3);
            }
        ));
        refresh();
        for row in [&show, &which] {
            let refresh = refresh.clone();
            row.connect_selected_notify(move |_| refresh());
        }

        let content = gtk::Box::new(gtk::Orientation::Vertical, 24);
        content.append(&general);
        content.append(&details);
        let save = gtk::Button::builder().label(if old.is_some() { t!("Apply") } else { t!("Add") }).css_classes(["suggested-action"]).build();
        let header = adw::HeaderBar::builder().show_end_title_buttons(false).build();
        let alone = self.list.first_child().is_none();
        if alone {
            header.set_show_start_title_buttons(false);
            self.dialog.set_focus(Some(&show));
            let cancel = gtk::Button::with_label(&t!("Cancel"));
            cancel.connect_clicked(glib::clone!(
                #[weak(rename_to = dialog)]
                self.dialog,
                move |_| {
                    dialog.close();
                }
            ));
            header.pack_start(&cancel);
        }
        header.pack_end(&save);
        let page = adw::NavigationPage::new(&framed(&header, &content), &if old.is_some() { t!("Color Rule") } else { t!("New Color Rule") });
        page.connect_shown(glib::clone!(
            #[weak(rename_to = dialog)]
            self.dialog,
            #[weak]
            save,
            move |_| dialog.set_default_widget(Some(&save))
        ));
        let this = self.clone();
        let before = RefCell::new(old);
        save.connect_clicked(move |_| {
            let old = before.borrow();
            let rule = match show.selected() {
                0 => None,
                1 => Some(scales.picked().clone()),
                2 => Some(bars.picked().clone()),
                _ => Some(rules::dots(high.selected() == 1)),
            };
            let style = colors.picked().style().cloned().unwrap_or_default();
            let choice = Choice {
                when: offered[which.selected() as usize],
                values: [0, 1].map(|i| values[i].text().trim().to_string()),
                count: count.value() as u32,
                period: periods[period.selected() as usize].clone(),
                style,
            };
            let done = this.keep(&cells.text(), index, old.as_ref(), rule, &choice, at);
            drop(old);
            if this.finish(done) {
                if alone {
                    this.dialog.close();
                } else {
                    this.fill();
                    this.views.pop();
                }
            }
        });
        page
    }

    fn keep(&self, cells: &str, index: Option<usize>, old: Option<&CondFormat>, rule: Option<CfRule>, choice: &Choice, at: CellRef) -> Result<(), String> {
        let ranges = rules::read_ranges(cells)?;
        let mut doc = self.page.doc.borrow_mut();
        let rule = match (rule, old) {
            (Some(rule), Some(old)) => rules::recolored(&old.rule, &rule),
            (Some(rule), None) => rule,
            (None, old) => doc.rule_of(choice, at, &ranges, old)?,
        };
        match index {
            Some(index) => doc.change_rule(index, ranges, rule),
            None => doc.add_rule(ranges, rule),
        }
    }
}
