//! La barra inferior: el formato de la celda y un menú por cada cosa que puede haber en la hoja.
use super::{
    palette::{Palette, close},
    tools::{Group, Subject, Tool, Toolbar},
    ui::{Ui, item, run_item, section},
};
use adw::prelude::*;
use gtk::{gio, glib};
use serde_json::{Value as Json, json};
use std::{
    cell::Cell,
    rc::Rc,
};
use stem::{
    core::Value,
    document::Document,
    engine::display,
    model::{HAlign, ObjKind, ObjRef, Underline, VAlign},
    t,
};

pub struct Bar {
    pub toolbar: Rc<Toolbar>,
    updating: Cell<bool>,
    format: gtk::Label,
    formats: gtk::ListBox,
    bold: gtk::ToggleButton,
    italic: gtk::ToggleButton,
    underline: gtk::ToggleButton,
    strike: gtk::ToggleButton,
    font: gtk::DropDown,
    fonts: Vec<String>,
    size: gtk::SpinButton,
    size_label: gtk::Label,
    palettes: Vec<Palette>,
    align_h: [gtk::ToggleButton; 3],
    align_v: [gtk::ToggleButton; 3],
    wrap: gtk::ToggleButton,
    merge: gtk::ToggleButton,
    stat: gtk::Label,
    stat_rows: [(gtk::CheckButton, gtk::Label); 5],
}

/// Nombre, código y ejemplo de cada formato de número.
fn formats() -> Vec<(String, String)> {
    let euro = stem::i18n::region_tag().starts_with("es-ES") || !stem::i18n::region_tag().contains('-') && stem::i18n::is_spanish();
    let (currency, accounting) = if euro {
        ("#,##0.00\\ \"€\"", "_-* #,##0.00\\ \"€\"_-;\\-* #,##0.00\\ \"€\"_-;_-* \"-\"??\\ \"€\"_-;_-@_-")
    } else {
        ("\"$\"#,##0.00", "_(\"$\"* #,##0.00_);_(\"$\"* \\(#,##0.00\\);_(\"$\"* \"-\"??_);_(@_)")
    };
    vec![
        (t!("General"), "General".into()),
        (t!("Number"), "#,##0.00".into()),
        (t!("Currency"), currency.into()),
        (t!("Accounting"), accounting.into()),
        (t!("Percentage"), "0.00%".into()),
        (t!("Short Date"), "m/d/yyyy".into()),
        (t!("Long Date"), "[$-F800]dddd, mmmm dd, yyyy".into()),
        (t!("Time"), "[$-F400]h:mm:ss AM/PM".into()),
        (t!("Fraction"), "# ?/?".into()),
        (t!("Scientific"), "0.00E+00".into()),
        (t!("Text"), "@".into()),
    ]
}

/// El nombre que mejor describe un código cualquiera.
fn format_name(code: &str) -> String {
    let plain: String = {
        let (mut out, mut quoted) = (String::new(), false);
        for c in code.chars() {
            match c {
                '"' => quoted = !quoted,
                _ if !quoted => out.push(c.to_ascii_lowercase()),
                _ => {}
            }
        }
        out
    };
    let has = |c: &[char]| plain.contains(c);
    if let Some((name, _)) = formats().into_iter().find(|(_, c)| c == code) {
        name
    } else if plain.contains("general") {
        t!("General")
    } else if code.contains(['€', '$', '£', '¥']) && !plain.contains("[$-") {
        if code.contains("* ") { t!("Accounting") } else { t!("Currency") }
    } else if has(&['%']) {
        t!("Percentage")
    } else if has(&['y', 'd']) {
        if plain.contains("mmm") || plain.contains("ddd") { t!("Long Date") } else { t!("Short Date") }
    } else if has(&['h', 's']) {
        t!("Time")
    } else if plain.contains("e+") {
        t!("Scientific")
    } else if has(&['/']) {
        t!("Fraction")
    } else if has(&['0', '#', '?']) {
        t!("Number")
    } else if plain.contains('@') {
        t!("Text")
    } else {
        t!("Custom")
    }
}

fn toggle(icon: &str, tooltip: String) -> gtk::ToggleButton {
    let button = gtk::ToggleButton::builder().icon_name(icon).tooltip_text(tooltip).build();
    button.add_css_class("flat");
    button
}

fn push(icon: &str, tooltip: String, ui: &Rc<Ui>, id: &'static str, params: Json) -> gtk::Button {
    let button = gtk::Button::builder().icon_name(icon).tooltip_text(tooltip).build();
    button.add_css_class("flat");
    let weak = Rc::downgrade(ui);
    button.connect_clicked(move |_| {
        if let Some(ui) = weak.upgrade() {
            ui.run(id, params.clone());
        }
    });
    button
}

fn menu_button(icon: &str, tooltip: String) -> gtk::MenuButton {
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    content.append(&gtk::Image::from_icon_name(icon));
    content.append(&gtk::Image::from_icon_name("pan-up-symbolic"));
    let button = gtk::MenuButton::builder().child(&content).tooltip_text(&tooltip).direction(gtk::ArrowType::Up).build();
    button.update_property(&[gtk::accessible::Property::Label(&tooltip)]);
    button.add_css_class("flat");
    button
}

fn popover(rows: &[&gtk::Widget]) -> gtk::Popover {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 9);
    for m in [gtk::Box::set_margin_top, gtk::Box::set_margin_bottom, gtk::Box::set_margin_start, gtk::Box::set_margin_end] {
        m(&content, 6);
    }
    rows.iter().for_each(|w| content.append(*w));
    gtk::Popover::builder().child(&content).build()
}

fn row(widgets: &[&gtk::Widget]) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 3);
    widgets.iter().for_each(|w| {
        w.set_hexpand(true);
        row.append(*w)
    });
    row
}

fn heading(text: String) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).css_classes(["heading"]).build()
}

impl Bar {
    pub fn new(ui: &Rc<Ui>) -> Rc<Bar> {
        // Formato de número.
        let format = gtk::Label::builder().width_chars(10).max_width_chars(10).ellipsize(gtk::pango::EllipsizeMode::End).build();
        let format_child = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        format_child.append(&format);
        format_child.append(&gtk::Image::from_icon_name("pan-up-symbolic"));
        let formats = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
        formats.add_css_class("navigation-sidebar");
        for (name, _) in self::formats() {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 18);
            line.append(&gtk::Label::builder().label(name).xalign(0.0).hexpand(true).build());
            line.append(&gtk::Label::builder().css_classes(["dim-label", "numeric"]).build());
            line.set_margin_top(6);
            line.set_margin_bottom(6);
            formats.append(&line);
        }
        let decimals = row(&[
            push("stem-decimal-less-symbolic", t!("Fewer Decimals"), ui, "home.decreaseDecimal", json!({})).upcast_ref(),
            push("stem-decimal-more-symbolic", t!("More Decimals"), ui, "home.increaseDecimal", json!({})).upcast_ref(),
        ]);
        let format_button = gtk::MenuButton::builder()
            .child(&format_child)
            .direction(gtk::ArrowType::Up)
            .tooltip_text(t!("Number Format"))
            .popover(&popover(&[formats.upcast_ref(), gtk::Separator::new(gtk::Orientation::Horizontal).upcast_ref(), decimals.upcast_ref()]))
            .build();

        // Texto.
        let bold = toggle("format-text-bold-symbolic", t!("Bold"));
        let italic = toggle("format-text-italic-symbolic", t!("Italic"));
        let underline = toggle("format-text-underline-symbolic", t!("Underline"));
        let strike = toggle("format-text-strikethrough-symbolic", t!("Strikethrough"));
        let mut fonts: Vec<String> = ui.window.pango_context().list_families().iter().map(|f| f.name().to_string()).collect();
        fonts.sort_by_key(|f| f.to_lowercase());
        fonts.dedup();
        let model = gtk::StringList::new(&[]);
        model.append("");
        fonts.iter().for_each(|f| model.append(f));
        let font = gtk::DropDown::builder()
            .model(&model)
            .enable_search(true)
            .expression(gtk::PropertyExpression::new(gtk::StringObject::static_type(), gtk::Expression::NONE, "string"))
            .search_match_mode(gtk::StringFilterMatchMode::Substring)
            .build();
        let size = gtk::SpinButton::with_range(1.0, 409.0, 1.0);
        let size_label = gtk::Label::builder().width_chars(3).css_classes(["numeric"]).build();
        let size_child = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        size_child.append(&size_label);
        size_child.append(&gtk::Image::from_icon_name("pan-up-symbolic"));
        let sizes = gtk::Grid::builder().row_spacing(3).column_spacing(3).column_homogeneous(true).build();
        for (i, points) in [8, 9, 10, 11, 12, 14, 16, 18, 20, 24, 28, 36].into_iter().enumerate() {
            let button = push("", String::new(), ui, "home.fontSize", json!({"size": points}));
            button.set_label(&points.to_string());
            button.set_tooltip_text(None);
            button.connect_clicked(close);
            sizes.attach(&button, i as i32 % 4, i as i32 / 4, 1, 1);
        }
        let size_button = gtk::MenuButton::builder()
            .child(&size_child)
            .direction(gtk::ArrowType::Up)
            .tooltip_text(t!("Font Size"))
            .css_classes(["flat"])
            .popover(&popover(&[size.upcast_ref(), sizes.upcast_ref()]))
            .build();
        let text_color = Self::palette(ui, t!("Automatic"), "home.fontColor", "color");
        let font_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        font.set_hexpand(true);
        font_row.append(&font);
        font_row.append(&strike);
        let text = menu_button("stem-text-color-symbolic", t!("Text"));
        text.set_popover(Some(&popover(&[
            font_row.upcast_ref(),
            heading(t!("Text Color")).upcast_ref(),
            text_color.root.upcast_ref(),
        ])));

        // Celda.
        let fill_color = Self::palette(ui, t!("No Fill"), "home.fillColor", "color");
        let fill = menu_button("stem-fill-symbolic", t!("Fill Color"));
        fill.set_popover(Some(&popover(&[fill_color.root.upcast_ref()])));

        let borders = menu_button("stem-borders-symbolic", t!("Borders"));
        let border_menu = gio::Menu::new();
        let border = |label: String, preset: &str| run_item(label, "run", "home.borders", json!({"preset": preset}));
        section(&border_menu, [border(t!("All Borders"), "all"), border(t!("Outline"), "outside"), border(t!("Thick Outline"), "thickOutside"), border(t!("Inside"), "inside")]);
        section(&border_menu, [border(t!("Top"), "top"), border(t!("Bottom"), "bottom"), border(t!("Left"), "left"), border(t!("Right"), "right")]);
        section(&border_menu, [border(t!("Double at Bottom"), "doubleBottom")]);
        section(&border_menu, [border(t!("No Borders"), "none")]);
        borders.set_menu_model(Some(&border_menu));

        let align_h = [
            toggle("format-justify-left-symbolic", t!("Align Left")),
            toggle("format-justify-center-symbolic", t!("Center")),
            toggle("format-justify-right-symbolic", t!("Align Right")),
        ];
        let align_v = [
            toggle("stem-align-top-symbolic", t!("Align Top")),
            toggle("stem-align-middle-symbolic", t!("Center Vertically")),
            toggle("stem-align-bottom-symbolic", t!("Align Bottom")),
        ];
        let wrap = toggle("stem-wrap-symbolic", t!("Wrap Text"));
        let merge = toggle("stem-merge-symbolic", t!("Merge Cells"));
        let align = menu_button("format-justify-left-symbolic", t!("Alignment"));
        let as_widgets = |b: &[gtk::ToggleButton; 3]| b.clone().map(|b| b.upcast::<gtk::Widget>());
        let (h, v) = (as_widgets(&align_h), as_widgets(&align_v));
        align.set_popover(Some(&popover(&[
            row(&[&h[0], &h[1], &h[2]]).upcast_ref(),
            row(&[&v[0], &v[1], &v[2]]).upcast_ref(),
            row(&[
                push("format-indent-less-symbolic", t!("Decrease Indent"), ui, "home.decreaseIndent", json!({})).upcast_ref(),
                push("format-indent-more-symbolic", t!("Increase Indent"), ui, "home.increaseIndent", json!({})).upcast_ref(),
                wrap.upcast_ref(),
                merge.upcast_ref(),
            ])
            .upcast_ref(),
        ])));

        // Una función sobre lo seleccionado.
        let sum = menu_button("stem-sum-symbolic", t!("Functions"));
        let sum_menu = gio::Menu::new();
        section(
            &sum_menu,
            [(t!("Sum"), "SUM"), (t!("Average"), "AVERAGE"), (t!("Count Numbers"), "COUNT"), (t!("Maximum"), "MAX"), (t!("Minimum"), "MIN")]
                .map(|(label, f)| run_item(label, "run", "formulas.autoSum", json!({"function": f}))),
        );
        sum.set_menu_model(Some(&sum_menu));

        // Resumen de la selección.
        let stat = gtk::Label::builder().css_classes(["stats"]).build();
        let grid = gtk::Grid::builder().column_spacing(18).row_spacing(6).build();
        let mut first: Option<gtk::CheckButton> = None;
        let stat_rows = [t!("Sum"), t!("Average"), t!("Count"), t!("Maximum"), t!("Minimum")].map(|name| {
            let check = gtk::CheckButton::builder().label(name).hexpand(true).build();
            check.set_group(first.as_ref());
            first.get_or_insert_with(|| check.clone());
            (check, gtk::Label::builder().xalign(1.0).selectable(true).css_classes(["numeric"]).build())
        });
        stat_rows[0].0.set_active(true);
        for (i, (check, value)) in stat_rows.iter().enumerate() {
            grid.attach(check, 0, i as i32, 1, 1);
            grid.attach(value, 1, i as i32, 1, 1);
        }
        let stats = gtk::MenuButton::builder().child(&stat).direction(gtk::ArrowType::Up).tooltip_text(t!("Selection Summary")).popover(&popover(&[grid.upcast_ref()])).build();
        stats.add_css_class("flat");

        let mut tools = Vec::new();
        for (widget, group, icon, label) in [
            (format_button.upcast::<gtk::Widget>(), Group::Always, "", t!("Number Format")),
            (bold.clone().upcast(), Group::Always, "", t!("Bold")),
            (italic.clone().upcast(), Group::Always, "", t!("Italic")),
            (underline.clone().upcast(), Group::Always, "", t!("Underline")),
            (text.upcast(), Group::Always, "", t!("Text")),
            (size_button.upcast(), Group::Text, "stem-size-symbolic", t!("Font Size")),
            (fill.upcast(), Group::Cells, "stem-fill-symbolic", t!("Fill Color")),
            (borders.upcast(), Group::Cells, "stem-borders-symbolic", t!("Borders")),
            (align.upcast(), Group::Cells, "format-justify-left-symbolic", t!("Alignment")),
            (sum.upcast(), Group::Cells, "stem-sum-symbolic", t!("Functions")),
        ] {
            tools.push(Tool { widget, icon, label, group, subject: None, only: false });
        }
        tools.extend(elements(ui));
        let toolbar = Toolbar::new(tools, &stats);

        let bar = Rc::new(Bar {
            toolbar,
            updating: Cell::new(false),
            format,
            formats,
            bold,
            italic,
            underline,
            strike,
            font,
            fonts,
            size,
            size_label,
            palettes: vec![text_color, fill_color],
            align_h,
            align_v,
            wrap,
            merge,
            stat,
            stat_rows,
        });
        bar.connect(ui);
        bar
    }

    fn palette(ui: &Rc<Ui>, automatic: String, id: &'static str, key: &'static str) -> Palette {
        let weak = Rc::downgrade(ui);
        Palette::new(ui, automatic, move |color| {
            if let Some(ui) = weak.upgrade() {
                ui.run(id, json!({key: color}));
            }
        })
    }

    fn connect(self: &Rc<Self>, ui: &Rc<Ui>) {
        let on_toggle = |button: &gtk::ToggleButton, run: Box<dyn Fn(&Ui, bool)>| {
            button.connect_toggled(glib::clone!(
                #[weak(rename_to = bar)]
                self,
                #[weak]
                ui,
                move |b| {
                    if !bar.updating.get() {
                        run(&ui, b.is_active());
                        // El botón enseña lo que hay en la celda, también si el motor no lo aceptó.
                        ui.update();
                    }
                }
            ));
        };
        for (button, id) in
            [(&self.bold, "home.bold"), (&self.italic, "home.italic"), (&self.underline, "home.underline"), (&self.strike, "home.strikethrough"), (&self.wrap, "home.wrapText")]
        {
            on_toggle(
                button,
                Box::new(move |ui, on| {
                    ui.run(id, json!({"on": on}));
                }),
            );
        }
        on_toggle(
            &self.merge,
            Box::new(|ui, on| {
                ui.run(if on { "home.mergeCenter" } else { "home.unmergeCells" }, json!({}));
            }),
        );
        let ids = ["home.alignLeft", "home.alignCenter", "home.alignRight", "home.alignTop", "home.alignMiddle", "home.alignBottom"];
        for (button, id) in self.align_h.iter().chain(&self.align_v).zip(ids) {
            on_toggle(
                button,
                Box::new(move |ui, _| {
                    ui.run(id, json!({}));
                }),
            );
        }
        self.font.connect_selected_notify(glib::clone!(
            #[weak(rename_to = bar)]
            self,
            #[weak]
            ui,
            move |d| {
                if let Some(name) = (d.selected() as usize).checked_sub(1).and_then(|i| bar.fonts.get(i)).filter(|_| !bar.updating.get()) {
                    ui.run("home.fontName", json!({"name": name}));
                }
            }
        ));
        self.size.connect_value_changed(glib::clone!(
            #[weak(rename_to = bar)]
            self,
            #[weak]
            ui,
            move |s| {
                if !bar.updating.get() {
                    ui.run("home.fontSize", json!({"size": s.value()}));
                }
            }
        ));
        self.formats.connect_row_activated(glib::clone!(
            #[weak]
            ui,
            move |list, row| {
                close(list);
                if let Some((_, code)) = formats().get(row.index() as usize) {
                    ui.run("home.numberFormat", json!({"code": code}));
                }
            }
        ));
        for (check, _) in &self.stat_rows {
            check.connect_toggled(glib::clone!(
                #[weak]
                ui,
                move |_| ui.update()
            ));
        }
    }

    pub fn update(&self, doc: &Document, object: Option<ObjRef>) {
        self.updating.set(true);
        let (wb, sheet, selection) = (doc.wb(), doc.sheet(), doc.selection());
        let c = selection.active;
        let style = wb.styles.get(sheet.style_id(c));
        let value = sheet.value(c);
        self.format.set_label(&format_name(style.num_fmt.as_str()));
        for (i, (_, code)) in formats().iter().enumerate() {
            let sample = if matches!(value, Value::Number(_)) { value.clone() } else { Value::Number(1234.5) };
            let label = self.formats.row_at_index(i as i32).and_then(|r| r.child()).and_then(|b| b.last_child()).and_downcast::<gtk::Label>();
            if let Some(label) = label {
                label.set_label(display::format(&sample, code, wb).text.trim());
            }
        }
        self.bold.set_active(style.font.bold);
        self.italic.set_active(style.font.italic);
        self.underline.set_active(style.font.underline != Underline::None);
        self.strike.set_active(style.font.strike);
        let index = self.fonts.iter().position(|f| f.eq_ignore_ascii_case(&style.font.name)).map_or(0, |i| i + 1);
        if index == 0
            && let Some(model) = self.font.model().and_downcast::<gtk::StringList>()
            && model.string(0).as_deref() != Some(&*style.font.name)
        {
            // Una letra que no está instalada se enseña por su nombre, sin poder elegirla.
            model.splice(0, 1, &[&style.font.name]);
        }
        self.font.set_selected(index as u32);
        self.size.set_value(style.font.size as f64);
        let points = style.font.size.to_string();
        self.size_label.set_label(&if stem::i18n::is_spanish() { points.replace('.', ",") } else { points });
        self.palettes.iter().for_each(|p| p.update(wb));
        let h = match style.align.h {
            HAlign::Left => Some(0),
            HAlign::Center => Some(1),
            HAlign::Right => Some(2),
            _ => None,
        };
        let v = match style.align.v {
            VAlign::Top => Some(0),
            VAlign::Center => Some(1),
            VAlign::Bottom => Some(2),
            _ => None,
        };
        self.align_h.iter().enumerate().for_each(|(i, b)| b.set_active(h == Some(i)));
        self.align_v.iter().enumerate().for_each(|(i, b)| b.set_active(v == Some(i)));
        self.wrap.set_active(style.align.wrap);
        let merged = sheet.merge_at(c).is_some();
        self.merge.set_active(merged);
        self.merge.set_sensitive(merged || !selection.is_single_cell());

        let stats = display::stats(sheet, &selection.ranges);
        let subject = match object.map(|o| o.kind) {
            Some(ObjKind::Chart) => Subject::Chart,
            Some(ObjKind::Image) => Subject::Image,
            Some(_) => Subject::Other,
            None if sheet.table_at(c).is_some() => Subject::Table,
            None => Subject::Cells,
        };
        self.toolbar.follow(subject, object.is_none() && stats.count > 1);
        let shown = |n: f64| {
            let code = if matches!(value, Value::Number(_)) { style.num_fmt.as_str() } else { "General" };
            display::format(&Value::Number(n), code, wb).text.trim().to_string()
        };
        let any = stats.numeric > 0;
        let number = |n: f64| if any { shown(n) } else { "–".to_string() };
        let values = [number(stats.sum), number(stats.average.unwrap_or(0.0)), stats.count.to_string(), number(stats.max), number(stats.min)];
        for ((_, label), value) in self.stat_rows.iter().zip(&values) {
            label.set_label(value);
        }
        // Sin números no hay suma: se dice cuántas celdas tienen algo.
        let picked = if any { self.stat_rows.iter().position(|(c, _)| c.is_active()).unwrap_or(0) } else { 2 };
        let name = self.stat_rows[picked].0.label().unwrap_or_default();
        self.stat.set_label(&format!("{name}: {}", values[picked]));
        self.updating.set(false);
    }
}

/// Un submenú que se ve en gris cuando la acción no está disponible.
fn submenu(label: String, action: &str, items: impl IntoIterator<Item = gio::MenuItem>) -> gio::MenuItem {
    let menu = gio::Menu::new();
    items.into_iter().for_each(|i| menu.append_item(&i));
    let item = gio::MenuItem::new_submenu(Some(&label), &menu);
    item.set_action_and_target_value(Some(&format!("win.{action}")), None);
    item
}

/// Un menú por elemento, para añadirlo y editarlo, y las herramientas que trae al seleccionarlo.
fn elements(ui: &Rc<Ui>) -> Vec<Tool> {
    let mut tools = Vec::new();
    let mut add = |widget: gtk::Widget, icon, label, subject, only| tools.push(Tool { widget, icon, label, group: Group::Elements, subject, only });
    let menu = |icon: &str, label: String, model: gio::Menu| {
        let button = menu_button(icon, label);
        button.set_menu_model(Some(&model));
        button.upcast::<gtk::Widget>()
    };
    let list = |items: Vec<gio::MenuItem>| {
        let menu = gio::Menu::new();
        section(&menu, items);
        menu
    };
    let act = |button: gtk::Button, action: &str| {
        button.set_action_name(Some(action));
        button.upcast::<gtk::Widget>()
    };
    let with = |button: gtk::Button, action: &str, id: &str| {
        button.set_action_target_value(Some(&(id, "{}").to_variant()));
        act(button, action)
    };
    let plain = |icon: &str, label: String| gtk::Button::builder().icon_name(icon).tooltip_text(label).css_classes(["flat"]).build();

    let table = menu_button("stem-table-symbolic", t!("Table"));
    table.set_popover(Some(&table_menu(ui)));
    add(table.upcast(), "stem-table-symbolic", t!("Table"), Some(Subject::Table), false);
    let style = menu_button("stem-table-style-symbolic", t!("Table Style"));
    style.set_popover(Some(&popover(&[table_styles(ui).upcast_ref()])));
    add(style.upcast(), "stem-table-style-symbolic", t!("Table Style"), Some(Subject::Table), true);
    let total = "stem-table-total-symbolic";
    add(act(toggle(total, t!("Total Row")).upcast(), "win.table-total"), total, t!("Total Row"), Some(Subject::Table), true);

    add(menu("stem-chart-symbolic", t!("Chart"), chart_menu()), "stem-chart-symbolic", t!("Chart"), Some(Subject::Chart), false);
    add(menu("stem-chart-type-symbolic", t!("Chart Type"), list(chart_types())), "stem-chart-type-symbolic", t!("Chart Type"), Some(Subject::Chart), true);
    add(menu("stem-chart-elements-symbolic", t!("Chart Elements"), list(chart_elements())), "stem-chart-elements-symbolic", t!("Chart Elements"), Some(Subject::Chart), true);
    let swap = "stem-swap-symbolic";
    add(with(plain(swap, t!("Swap Rows and Columns")), "win.run-chart", "chart.switchRowColumn"), swap, t!("Swap Rows and Columns"), Some(Subject::Chart), true);

    add(menu("insert-image-symbolic", t!("Image"), image_menu()), "insert-image-symbolic", t!("Image"), Some(Subject::Image), false);
    add(menu("stem-position-symbolic", t!("Image Position"), list(image_positions())), "stem-position-symbolic", t!("Image Position"), Some(Subject::Image), true);
    let delete = "user-trash-symbolic";
    add(with(plain(delete, t!("Delete Image")), "win.run-image", "object.delete"), delete, t!("Delete Image"), Some(Subject::Image), true);

    let note = gio::Menu::new();
    section(&note, [item(t!("Edit Note…"), "win.note-edit"), run_item(t!("Delete Note"), "run-note", "review.deleteComment", json!({}))]);
    section(&note, [item(t!("Insert Note…"), "win.note-add")]);
    add(menu("stem-note-symbolic", t!("Note"), note), "stem-note-symbolic", t!("Note"), None, false);
    let link = gio::Menu::new();
    section(&link, [item(t!("Edit Link…"), "win.link-edit"), run_item(t!("Remove Link"), "run-link", "edit.clearHyperlinks", json!({}))]);
    section(&link, [item(t!("Insert Link…"), "win.link-add")]);
    add(menu("stem-link-symbolic", t!("Link"), link), "stem-link-symbolic", t!("Link"), None, false);
    tools
}

fn table_menu(ui: &Rc<Ui>) -> gtk::PopoverMenu {
    let menu = gio::Menu::new();
    let styles = gio::MenuItem::new(None, None);
    styles.set_attribute_value("custom", Some(&"styles".to_variant()));
    section(
        &menu,
        [
            submenu(t!("Style"), "in-table", [styles]),
            submenu(
                t!("Rows and Columns"),
                "in-table",
                [
                    item(t!("Header Row"), "win.table-header"),
                    item(t!("Total Row"), "win.table-total"),
                    item(t!("First Column"), "win.table-first"),
                    item(t!("Last Column"), "win.table-last"),
                    item(t!("Banded Rows"), "win.table-rows"),
                    item(t!("Banded Columns"), "win.table-cols"),
                ],
            ),
            run_item(t!("Convert to Normal Cells"), "run-table", "table.convertToRange", json!({})),
        ],
    );
    section(&menu, [run_item(t!("Insert Table"), "run-no-table", "insert.table", json!({}))]);
    let popover = gtk::PopoverMenu::from_model(Some(&menu));
    popover.add_child(&table_styles(ui), "styles");
    popover
}

/// Muestras de los estilos de tabla de Excel: claros, medios y oscuros, uno por color del tema.
fn table_styles(ui: &Rc<Ui>) -> gtk::Grid {
    let grid = gtk::Grid::builder().row_spacing(6).column_spacing(4).margin_top(6).build();
    for (row, family) in ["Light", "Medium", "Dark"].into_iter().enumerate() {
        for col in 0..7u8 {
            let area = gtk::DrawingArea::builder().content_width(38).content_height(28).build();
            let weak = Rc::downgrade(ui);
            area.set_draw_func(move |_, cr, w, h| {
                let theme = weak.upgrade().and_then(|ui| ui.page()).map(|p| p.doc.borrow().wb().theme.clone()).unwrap_or_default();
                let index = if col == 0 { 1 } else { col + 3 };
                let tone = |tint| stem::model::Color::Theme(index, tint).resolve(&theme).unwrap_or([128; 3]).map(|v| v as f64 / 255.0);
                let (w, h) = (w as f64, h as f64);
                let paint = |[r, g, b]: [f64; 3], y: f64, height: f64| {
                    cr.set_source_rgb(r, g, b);
                    cr.rectangle(0.0, y, w, height);
                    let _ = cr.fill();
                };
                let line = h / 4.0;
                paint([1.0; 3], 0.0, h);
                match family {
                    "Light" => {
                        paint(tone(800), line, line);
                        paint(tone(800), line * 3.0, line);
                        paint(tone(0), 0.0, 1.5);
                        paint(tone(0), line - 0.7, 1.5);
                        paint(tone(0), h - 1.5, 1.5);
                    }
                    "Medium" => {
                        paint(tone(0), 0.0, line);
                        paint(tone(800), line, line);
                        paint(tone(800), line * 3.0, line);
                    }
                    _ => {
                        paint(tone(0), 0.0, h);
                        paint([0.1; 3], 0.0, line);
                        paint(tone(-250), line, line);
                        paint(tone(-250), line * 3.0, line);
                    }
                }
            });
            let name = format!("TableStyle{family}{}", col + 1);
            let button = gtk::Button::builder().child(&area).build();
            button.add_css_class("flat");
            button.add_css_class("swatch");
            button.set_overflow(gtk::Overflow::Hidden);
            button.set_action_name(Some("win.run-table"));
            button.set_action_target_value(Some(&("table.style", json!({"style": name}).to_string()).to_variant()));
            button.connect_clicked(close);
            grid.attach(&button, col as i32, row as i32, 1, 1);
        }
    }
    let none = gtk::Button::builder().label(t!("No Style")).build();
    none.add_css_class("flat");
    none.set_action_name(Some("win.run-table"));
    none.set_action_target_value(Some(&("table.style", json!({"style": "none"}).to_string()).to_variant()));
    none.connect_clicked(close);
    grid.attach(&none, 0, 3, 7, 1);
    grid
}

fn chart_types() -> Vec<gio::MenuItem> {
    [
        (t!("Column"), "column"),
        (t!("Bar"), "bar"),
        (t!("Line"), "line"),
        (t!("Area"), "area"),
        (t!("Pie"), "pie"),
        (t!("Doughnut"), "doughnut"),
        (t!("Scatter"), "scatter"),
    ]
    .map(|(label, kind)| run_item(label, "run-chart", "chart.changeType", json!({"type": kind})))
    .into()
}

fn chart_elements() -> Vec<gio::MenuItem> {
    vec![
        item(t!("Title…"), "win.chart-title"),
        item(t!("Legend"), "win.chart-legend"),
        item(t!("Data Labels"), "win.chart-labels"),
        item(t!("Grid Lines"), "win.chart-grid"),
    ]
}

fn chart_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    section(
        &menu,
        [
            submenu(t!("Type"), "in-chart", chart_types()),
            submenu(t!("Elements"), "in-chart", chart_elements()),
            run_item(t!("Swap Rows and Columns"), "run-chart", "chart.switchRowColumn", json!({})),
            run_item(t!("Delete Chart"), "run-chart", "object.delete", json!({})),
        ],
    );
    section(&menu, [run_item(t!("Insert Chart"), "run-cells", "insert.recommendedCharts", json!({}))]);
    menu
}

fn image_positions() -> Vec<gio::MenuItem> {
    [(t!("Move and Resize with Cells"), "moveAndSize"), (t!("Move with Cells"), "moveOnly"), (t!("Fixed"), "absolute")]
        .map(|(label, mode)| run_item(label, "run-image", "object.setAnchorMode", json!({"mode": mode})))
        .into()
}

fn image_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    section(&menu, [submenu(t!("Position"), "in-image", image_positions()), run_item(t!("Delete Image"), "run-image", "object.delete", json!({}))]);
    section(&menu, [item(t!("Insert Image…"), "win.picture")]);
    menu
}
