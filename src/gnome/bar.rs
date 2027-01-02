//! La barra inferior: el formato de la celda y un menú por cada cosa que puede haber en la hoja.
use super::{
    hear,
    ui::{Ui, close, item, run_item, section},
};
use adw::prelude::*;
use gtk::{gio, glib};
use posy_ui::{
    Color, ElementMenu, Group, LazyMenu, Page, Palette, Placement, Tool, Toolbar, icons,
    menu::{fill_when_opened, set_lazy_menu_model},
};
use serde_json::{Value as Json, json};
use std::{
    cell::Cell,
    rc::Rc,
};
use stem::{
    core::Value,
    document::Document,
    engine::display,
    model::{HAlign, ObjKind, ObjRef, PatternType, Underline, VAlign, VertAlign},
    shapes,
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
    superscript: gtk::ToggleButton,
    subscript: gtk::ToggleButton,
    font: gtk::DropDown,
    fonts: Vec<String>,
    size: gtk::SpinButton,
    /// Las que no hacen nada con un gráfico, una imagen o una forma.
    cells: Vec<gtk::Widget>,
    /// Las que cambian las celdas o la forma elegida.
    looks: Vec<gtk::Widget>,
    palettes: Vec<Palette>,
    align_h: [gtk::ToggleButton; 3],
    align_v: [gtk::ToggleButton; 3],
    wrap: gtk::ToggleButton,
    /// Hacia arriba y hacia abajo.
    turns: [gtk::ToggleButton; 2],
    angle: gtk::SpinButton,
    merge: gtk::ToggleButton,
    stat: gtk::Label,
    stat_rows: [(gtk::CheckButton, gtk::Label); 5],
}

/// Nombre, código y ejemplo de cada formato de número.
pub fn formats() -> Vec<(String, String)> {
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

/// Quien personalizó la barra cuando «Combinar celdas» estaba dentro de Alineación la encuentra a su
/// lado: en ⋮ si Alineación está allí, y si no, en la barra mientras haya sitio.
fn with_merge(saved: &str) -> String {
    if saved.split(';').any(|entry| entry.starts_with("merge=")) {
        return saved.to_string();
    }
    let entries = saved.split(';').flat_map(|entry| {
        let merge = entry.strip_prefix("align=").map(|place| if place == "more" { "merge=more" } else { "merge=room" });
        std::iter::once(entry).chain(merge)
    });
    entries.collect::<Vec<_>>().join(";")
}

/// Los ángulos de los dos botones, en grados, y el número con que Excel apunta las letras apiladas.
const TURNS: [i16; 2] = [90, -90];
const STACKED: i16 = 255;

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
    gtk::Popover::builder().child(&padded(rows)).build()
}

fn padded(rows: &[&gtk::Widget]) -> gtk::Box {
    let content = gtk::Box::new(gtk::Orientation::Vertical, 9);
    for m in [gtk::Box::set_margin_top, gtk::Box::set_margin_bottom, gtk::Box::set_margin_start, gtk::Box::set_margin_end] {
        m(&content, 6);
    }
    rows.iter().for_each(|w| content.append(*w));
    content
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

fn menu_buttons(root: &gtk::Widget) -> Vec<gtk::MenuButton> {
    if let Some(button) = root.downcast_ref::<gtk::MenuButton>() {
        return vec![button.clone()];
    }
    std::iter::successors(root.first_child(), |w| w.next_sibling()).flat_map(|w| menu_buttons(&w)).collect()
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
            line.append(&gtk::Label::builder().label(&name).xalign(0.0).hexpand(true).build());
            line.append(&gtk::Label::builder().css_classes(["dim-label", "numeric"]).build());
            line.set_margin_top(6);
            line.set_margin_bottom(6);
            formats.append(&hear::row(&line, &name, ""));
        }
        let custom = gtk::Label::builder().label(t!("Custom…")).xalign(0.0).margin_top(6).margin_bottom(6).build();
        formats.append(&hear::row(&custom, &t!("Custom…"), ""));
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
        let superscript = toggle("stem-superscript-symbolic", t!("Superscript"));
        let subscript = toggle("stem-subscript-symbolic", t!("Subscript"));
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
        size.set_digits(1);
        size.update_property(&[gtk::accessible::Property::Label(&t!("Font Size"))]);
        font.update_property(&[gtk::accessible::Property::Label(&t!("Font"))]);
        size.connect_input(|s| Some(s.text().trim().replace(',', ".").parse().map_err(|_| ())));
        size.connect_output(|s| {
            // Los decimales solo se ven cuando los hay.
            let text = s.value().to_string();
            s.set_text(&if stem::i18n::is_spanish() { text.replace('.', ",") } else { text });
            glib::Propagation::Stop
        });
        let text_color = Self::palette(ui, t!("Automatic"), "home.fontColor");
        let font_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        font.set_hexpand(true);
        font_row.append(&font);
        [&strike, &superscript, &subscript].into_iter().for_each(|b| font_row.append(b));
        let text = menu_button(icons::TEXT, t!("Text"));
        text.set_popover(Some(&popover(&[
            font_row.upcast_ref(),
            heading(t!("Text Color")).upcast_ref(),
            text_color.root.upcast_ref(),
        ])));

        // Celda.
        let fill_color = Self::palette(ui, t!("No Fill"), "home.fillColor");
        let fill = menu_button(icons::FILL, t!("Fill Color"));
        let rules = gtk::Button::builder().label(t!("Color Rules…")).action_name("win.color-rules").css_classes(["flat", "menu-row"]).build();
        rules.connect_clicked(close);
        fill.set_popover(Some(&popover(&[fill_color.root.upcast_ref(), gtk::Separator::new(gtk::Orientation::Horizontal).upcast_ref(), rules.upcast_ref()])));

        let borders = menu_button("stem-borders-symbolic", t!("Borders"));
        let border_menu = gio::Menu::new();
        let border = |label: String, preset: &str| run_item(label, "run", "home.borders", json!({"preset": preset}));
        section(&border_menu, [border(t!("All Borders"), "all"), border(t!("Outline"), "outside"), border(t!("Thick Outline"), "thickOutside"), border(t!("Inside"), "inside")]);
        section(&border_menu, [border(t!("Top"), "top"), border(t!("Bottom"), "bottom"), border(t!("Left"), "left"), border(t!("Right"), "right")]);
        section(&border_menu, [border(t!("Double at Bottom"), "doubleBottom")]);
        section(&border_menu, [border(t!("No Borders"), "none")]);
        set_lazy_menu_model(&borders, &border_menu);

        let align_h = [
            toggle("format-justify-left-symbolic", t!("Align Left")),
            toggle("format-justify-center-symbolic", t!("Center")),
            toggle("format-justify-right-symbolic", t!("Align Right")),
        ];
        let align_v = [
            toggle(icons::ALIGN_TOP, t!("Align Top")),
            toggle(icons::ALIGN_MIDDLE, t!("Center Vertically")),
            toggle(icons::ALIGN_BOTTOM, t!("Align Bottom")),
        ];
        let wrap = toggle("stem-wrap-symbolic", t!("Wrap Text"));
        let merge = toggle(icons::MERGE, t!("Merge Cells"));
        let turns = [toggle("stem-text-up-symbolic", t!("Rotate Text Up")), toggle("stem-text-down-symbolic", t!("Rotate Text Down"))];
        let angle = gtk::SpinButton::with_range(-90.0, 90.0, 15.0);
        angle.set_tooltip_text(Some(&t!("Text Angle")));
        angle.set_width_chars(4);
        // Si no, no dejaría escribir el signo de grado.
        angle.set_numeric(false);
        angle.connect_input(|s| Some(s.text().trim().trim_end_matches('°').trim().parse().map_err(|_| ())));
        angle.connect_output(|s| {
            s.set_text(&format!("{}°", s.value()));
            glib::Propagation::Stop
        });
        angle.update();
        let align = menu_button("format-justify-left-symbolic", t!("Alignment"));
        let as_widgets = |b: &[gtk::ToggleButton; 3]| b.clone().map(|b| b.upcast::<gtk::Widget>());
        let (h, v) = (as_widgets(&align_h), as_widgets(&align_v));
        let indents = row(&[
            push("format-indent-less-symbolic", t!("Decrease Indent"), ui, "home.decreaseIndent", json!({})).upcast_ref(),
            push("format-indent-more-symbolic", t!("Increase Indent"), ui, "home.increaseIndent", json!({})).upcast_ref(),
            wrap.upcast_ref(),
        ]);
        let turning = row(&[turns[0].upcast_ref(), turns[1].upcast_ref(), angle.upcast_ref()]);
        align.set_popover(Some(&popover(&[
            row(&[&h[0], &h[1], &h[2]]).upcast_ref(),
            row(&[&v[0], &v[1], &v[2]]).upcast_ref(),
            indents.upcast_ref(),
            turning.upcast_ref(),
        ])));

        // Una función sobre lo seleccionado.
        let sum = menu_button("stem-sum-symbolic", t!("Functions"));
        let sum_menu = gio::Menu::new();
        section(
            &sum_menu,
            [(t!("Sum"), "SUM"), (t!("Average"), "AVERAGE"), (t!("Count Numbers"), "COUNT"), (t!("Maximum"), "MAX"), (t!("Minimum"), "MIN")]
                .map(|(label, f)| run_item(label, "run", "formulas.autoSum", json!({"function": f}))),
        );
        section(&sum_menu, [gio::MenuItem::new(Some(&t!("All Functions…")), Some("win.functions"))]);
        set_lazy_menu_model(&sum, &sum_menu);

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

        // El ancho mínimo evita que las herramientas bailen al seleccionar.
        stats.set_width_request(120);

        let always = |id, icon, label: String, widget: &gtk::ToggleButton| Tool::new(id, icon, &label, widget).placed(Placement::Always);
        let cells = [format_button.upcast_ref::<gtk::Widget>(), borders.upcast_ref(), sum.upcast_ref(), indents.upcast_ref(), turning.upcast_ref(), superscript.upcast_ref(), subscript.upcast_ref()].map(Clone::clone).into();
        let looks = [bold.upcast_ref::<gtk::Widget>(), italic.upcast_ref(), underline.upcast_ref(), size.upcast_ref(), text.upcast_ref(), fill.upcast_ref(), align.upcast_ref()].map(Clone::clone).into();
        let toolbar = Toolbar::new(
            vec![
                Group::new(
                    &t!("Text"),
                    vec![
                        Tool::new("format", "stem-number-format-symbolic", &t!("Number Format"), &format_button).placed(Placement::Always),
                        always("bold", "format-text-bold-symbolic", t!("Bold"), &bold),
                        always("italic", "format-text-italic-symbolic", t!("Italic"), &italic),
                        always("underline", "format-text-underline-symbolic", t!("Underline"), &underline),
                        Tool::new("size", icons::FONT_SIZE, &t!("Font Size"), &size),
                        Tool::new("text", icons::TEXT, &t!("Text"), &text),
                    ],
                ),
                Group::new(
                    &t!("Cells"),
                    vec![
                        Tool::new("align", "format-justify-left-symbolic", &t!("Alignment"), &align),
                        Tool::new("merge", icons::MERGE, &t!("Merge Cells"), &merge),
                        Tool::new("fill", icons::FILL, &t!("Fill Color"), &fill),
                        Tool::new("borders", "stem-borders-symbolic", &t!("Borders"), &borders),
                        Tool::new("functions", "stem-sum-symbolic", &t!("Functions"), &sum).hidden_first(),
                    ],
                ),
                Group::new(&t!("Elements"), elements(ui)),
            ],
            Some(Tool::new("summary", "", &t!("Selection Summary"), &stats)),
        );

        toolbar.set_customizable(&with_merge(&super::recent::setting("toolbar")), |now| super::recent::set("toolbar", now));

        let bar = Rc::new(Bar {
            toolbar,
            updating: Cell::new(false),
            format,
            formats,
            bold,
            italic,
            underline,
            strike,
            superscript,
            subscript,
            font,
            fonts,
            size,
            cells,
            looks,
            palettes: vec![text_color, fill_color],
            align_h,
            align_v,
            wrap,
            turns,
            angle,
            merge,
            stat,
            stat_rows,
        });
        bar.connect(ui);
        for button in menu_buttons(&bar.toolbar.root) {
            if let Some(popover) = button.popover() {
                popover.connect_closed(glib::clone!(
                    #[weak]
                    ui,
                    move |_| ui.back_to_sheet()
                ));
            }
        }
        bar
    }

    /// Los colores del tema se guardan por su índice, para que cambien con él.
    fn palette(ui: &Rc<Ui>, none: String, id: &'static str) -> Palette {
        let weak = Rc::downgrade(ui);
        Palette::new(none.as_str(), move |color| {
            let color = match color {
                Color::None => json!("auto"),
                Color::Theme(index) => json!({"theme": index}),
                Color::Fixed(c) => {
                    let [r, g, b] = [c.red(), c.green(), c.blue()].map(|v| (v * 255.0).round() as u8);
                    json!(format!("#{r:02X}{g:02X}{b:02X}"))
                }
            };
            if let Some(ui) = weak.upgrade() {
                ui.run(id, json!({"color": color}));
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
            [(&self.bold, "home.bold"), (&self.italic, "home.italic"), (&self.underline, "home.underline"), (&self.strike, "home.strikethrough"), (&self.superscript, "home.superscript"), (&self.subscript, "home.subscript"), (&self.wrap, "home.wrapText")]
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
        for (button, angle) in self.turns.iter().zip(TURNS) {
            on_toggle(
                button,
                Box::new(move |ui, on| {
                    ui.run("home.orientation", json!({"angle": if on { angle } else { 0 }}));
                }),
            );
        }
        self.angle.connect_value_changed(glib::clone!(
            #[weak(rename_to = bar)]
            self,
            #[weak]
            ui,
            move |s| {
                if !bar.updating.get() {
                    ui.run("home.orientation", json!({"angle": s.value()}));
                }
            }
        ));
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
        // Al aceptar el tamaño se vuelve a la hoja. La señal del propio control no llega si cambia el valor.
        if let Some(text) = self.size.delegate().and_downcast::<gtk::Text>() {
            text.connect_activate(glib::clone!(
                #[weak(rename_to = size)]
                self.size,
                #[weak]
                ui,
                move |_| {
                    size.update();
                    // Puede estar dentro de ⋮.
                    close(&size);
                    if let Some(page) = ui.page() {
                        page.grid.grab_focus();
                    }
                }
            ));
        }
        self.formats.connect_row_activated(glib::clone!(
            #[weak]
            ui,
            move |list, row| {
                close(list);
                if let Some((_, code)) = formats().get(row.index() as usize) {
                    ui.run("home.numberFormat", json!({"code": code}));
                } else {
                    super::dialogs::number_format(&ui);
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
        let shape = object.filter(|o| o.kind == ObjKind::Shape).and_then(|o| shapes::find(doc, o.id)).filter(|s| shapes::has_inside(s));
        let drawn = shape.map(shapes::style);
        let style = drawn.as_ref().unwrap_or_else(|| wb.styles.get(sheet.style_id(c)));
        let value = sheet.value(c);
        self.format.set_label(&format_name(style.num_fmt.as_str()));
        for (i, (_, code)) in formats().iter().enumerate() {
            let sample = if matches!(value, Value::Number(_)) { value.clone() } else { Value::Number(1234.5) };
            let Some(row) = self.formats.row_at_index(i as i32) else { continue };
            if let Some(label) = row.child().and_then(|b| b.last_child()).and_downcast::<gtk::Label>() {
                let shown = display::format(&sample, code, wb).text;
                label.set_label(shown.trim());
                row.update_property(&[gtk::accessible::Property::Description(shown.trim())]);
            }
        }
        self.bold.set_active(style.font.bold);
        self.italic.set_active(style.font.italic);
        self.underline.set_active(style.font.underline != Underline::None);
        self.strike.set_active(style.font.strike);
        self.superscript.set_active(style.font.vert == VertAlign::Superscript);
        self.subscript.set_active(style.font.vert == VertAlign::Subscript);
        let index = self.fonts.iter().position(|f| f.eq_ignore_ascii_case(&style.font.name)).map_or(0, |i| i + 1);
        if index == 0
            && let Some(model) = self.font.model().and_downcast::<gtk::StringList>()
            && model.string(0).as_deref() != Some(&*style.font.name)
        {
            // Una letra que no está instalada se enseña por su nombre, sin poder elegirla.
            model.splice(0, 1, &[&style.font.name]);
        }
        self.font.set_selected(index as u32);
        // Aunque sea el mismo, ponerlo vuelve a escribir el número.
        if self.size.value() != style.font.size as f64 {
            self.size.set_value(style.font.size as f64);
        }
        let theme = std::array::from_fn(|i| {
            let [r, g, b] = stem::model::Color::Theme(i as u8, 0).resolve(&wb.theme).unwrap_or([0; 3]).map(|v| v as f32 / 255.0);
            gtk::gdk::RGBA::new(r, g, b, 1.0)
        });
        self.palettes.iter().for_each(|p| p.set_theme(&theme));
        // El color de la celda, para marcarlo. Un tono claro u oscuro de un color del tema no está en la paleta.
        let filled = style.fill.pattern == PatternType::Solid;
        for (palette, color) in self.palettes.iter().zip([style.font.color, if filled { style.fill.fg } else { stem::model::Color::Auto }]) {
            palette.set_current(match color {
                stem::model::Color::Auto => Some(Color::None),
                stem::model::Color::Theme(index, 0) if index < 10 => Some(Color::Theme(index as _)),
                stem::model::Color::Theme(..) => None,
                stem::model::Color::Rgb(_) => {
                    let [r, g, b] = color.resolve(&wb.theme).unwrap_or([0; 3]).map(|v| v as f32 / 255.0);
                    Some(Color::Fixed(gtk::gdk::RGBA::new(r, g, b, 1.0)))
                }
            });
        }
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
        self.turns.iter().zip(TURNS).for_each(|(b, angle)| b.set_active(style.align.rotation == angle));
        // Las letras una debajo de otra no son un ángulo.
        self.angle.set_value(if style.align.rotation == STACKED { 0.0 } else { style.align.rotation.into() });
        let merged = sheet.merge_at(c).is_some();
        self.merge.set_active(merged);
        self.merge.set_sensitive(object.is_none() && (merged || !selection.is_single_cell()));

        let stats = display::stats(sheet, &selection.ranges);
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
        self.cells.iter().for_each(|w| w.set_sensitive(object.is_none()));
        self.looks.iter().for_each(|w| w.set_sensitive(object.is_none() || shape.is_some()));
        self.toolbar.show_end(object.is_none() && stats.count > 1);
        self.toolbar.follow(match object.map(|o| o.kind) {
            Some(ObjKind::Chart) => Some("chart"),
            Some(ObjKind::Image) => Some("image"),
            Some(ObjKind::Shape) => Some("shape"),
            Some(_) => None,
            None => sheet.table_at(c).map(|_| "table"),
        });
        self.updating.set(false);
    }
}

/// Una orden del motor en un menú de elemento.
fn command(page: &Page, label: String, action: &str, id: &str, params: Json) {
    page.command_with(&label, &format!("win.{action}"), Some(&(id, params.to_string()).to_variant()));
}

/// Un menú por elemento, para añadirlo y editarlo, y las herramientas que trae al seleccionarlo.
fn elements(ui: &Rc<Ui>) -> Vec<Tool> {
    let menu = |id, icon, label: String, items: Vec<gio::MenuItem>| {
        let (button, model) = (menu_button(icon, label.clone()), gio::Menu::new());
        section(&model, items);
        set_lazy_menu_model(&button, &model);
        Tool::new(id, icon, &label, &button)
    };
    let engine = |id, icon, label: String, action: &str, command: &str| {
        let button = gtk::Button::builder().icon_name(icon).css_classes(["flat"]).build();
        button.set_action_name(Some(action));
        button.set_action_target_value(Some(&(command, "{}").to_variant()));
        Tool::new(id, icon, &label, &button)
    };
    let style = menu_button("stem-table-style-symbolic", t!("Table Style"));
    let (styles, weak) = (gtk::Popover::new(), Rc::downgrade(ui));
    fill_when_opened(&styles, move |styles| {
        if let Some(ui) = weak.upgrade() {
            styles.set_child(Some(&padded(&[table_styles(&ui).upcast_ref()])));
        }
    });
    style.set_popover(Some(&styles));
    let types = chart_types().map(|(label, kind)| run_item(label, "run-chart", "chart.changeType", json!({"type": kind}))).collect();
    let parts = std::iter::once(item(t!("Title…"), "win.chart-title")).chain(chart_elements().map(|(label, action)| item(label, action))).chain([item(t!("Trendline…"), "win.chart-trendline"), item(t!("Error Bars…"), "win.chart-errors")]).collect();
    let positions = image_positions().map(|(label, mode)| run_item(label, "run-image", "object.setAnchorMode", json!({"mode": mode}))).into();

    let options = gtk::Button::builder().icon_name("document-properties-symbolic").css_classes(["flat"]).action_name("win.shape-options").build();

    // Se crean al abrirlos: son más de la mitad de lo que cuesta la barra al arrancar.
    let weak = Rc::downgrade(ui);
    let table = LazyMenu::new(&t!("Table"), move |menu| {
        if let Some(ui) = weak.upgrade() {
            fill_table_menu(menu, &ui);
        }
    });
    let note = LazyMenu::new(&t!("Note"), |note| {
        note.home().command(&t!("Edit Note…"), "win.note-edit");
        command(note.home(), t!("Delete Note"), "run-note", "review.deleteComment", json!({}));
        note.insert().command(&t!("Insert Note…"), "win.note-add");
    });
    let link = LazyMenu::new(&t!("Link"), |link| {
        link.home().command(&t!("Edit Link…"), "win.link-edit");
        command(link.home(), t!("Remove Link"), "run-link", "edit.clearHyperlinks", json!({}));
        link.insert().command(&t!("Insert Link…"), "win.link-add");
    });

    let symbol = gtk::Button::builder().icon_name("face-smile-symbolic").action_name("win.symbols").css_classes(["flat"]).build();

    vec![
        Tool::lazy_menu("table", icons::TABLE, &table).of("table"),
        Tool::new("table-style", "stem-table-style-symbolic", &t!("Table Style"), &style).only_of("table"),
        Tool::toggle("table-total", "stem-table-total-symbolic", &t!("Total Row"), "win.table-total").only_of("table"),
        Tool::lazy_menu("chart", icons::CHART, &LazyMenu::new(&t!("Chart"), fill_chart_menu)).of("chart"),
        menu("chart-type", "stem-chart-type-symbolic", t!("Chart Type"), types).only_of("chart"),
        menu("chart-elements", "stem-chart-elements-symbolic", t!("Chart Elements"), parts).only_of("chart"),
        engine("chart-swap", "stem-swap-symbolic", t!("Swap Rows and Columns"), "win.run-chart", "chart.switchRowColumn").only_of("chart"),
        Tool::lazy_menu("image", icons::IMAGE, &LazyMenu::new(&t!("Image"), fill_image_menu)).of("image"),
        menu("image-position", icons::IMAGE_POSITION, t!("Image Position"), positions).only_of("image"),
        engine("image-delete", "user-trash-symbolic", t!("Delete Image"), "win.run-image", "object.delete").only_of("image"),
        Tool::lazy_menu("shape", icons::SHAPE, &LazyMenu::new(&t!("Text Box or Shape"), fill_shape_menu)).of("shape"),
        Tool::new("shape-options", "document-properties-symbolic", &t!("Shape Options…"), &options).only_of("shape"),
        engine("shape-delete", "user-trash-symbolic", t!("Delete Shape"), "win.run-object", "object.delete").only_of("shape"),
        Tool::lazy_menu("note", icons::COMMENT, &note).placed(Placement::More),
        Tool::lazy_menu("link", icons::LINK, &link).placed(Placement::More),
        Tool::new("symbol", "face-smile-symbolic", &t!("Symbols and Emoji…"), &symbol).placed(Placement::More),
    ]
}

fn fill_table_menu(menu: &ElementMenu, ui: &Rc<Ui>) {
    menu.submenu(&t!("Style")).widget(&table_styles(ui));
    let rows = menu.submenu(&t!("Rows and Columns"));
    for (label, action) in [
        (t!("Header Row"), "win.table-header"),
        (t!("Total Row"), "win.table-total"),
        (t!("First Column"), "win.table-first"),
        (t!("Last Column"), "win.table-last"),
        (t!("Banded Rows"), "win.table-rows"),
        (t!("Banded Columns"), "win.table-cols"),
    ] {
        rows.switch(&label, action);
    }
    // Solo en una tabla con datos de otros archivos.
    for (label, action) in [(t!("Update Data"), "data-refresh"), (t!("Change the Source of the Data…"), "data-change")] {
        let entry = menu.home().command(&label, &format!("win.{action}"));
        if let Some(action) = ui.window.lookup_action(action) {
            action.bind_property("enabled", &entry, "visible").sync_create().build();
        }
    }
    command(menu.home(), t!("Convert to Normal Cells"), "run-table", "table.convertToRange", json!({}));
    command(menu.insert(), t!("Insert Table"), "run-no-table", "insert.table", json!({}));
    menu.insert().command(&t!("Data from Other Files…"), "win.data-insert");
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

const CHART_TYPES: [&str; 7] = ["column", "bar", "line", "area", "pie", "doughnut", "scatter"];

fn chart_types() -> impl Iterator<Item = (String, &'static str)> {
    [t!("Column"), t!("Bar"), t!("Line"), t!("Area"), t!("Pie"), t!("Doughnut"), t!("Scatter")].into_iter().zip(CHART_TYPES)
}

/// Lo que se ve o se quita en un gráfico, además del título.
fn chart_elements() -> [(String, &'static str); 3] {
    [(t!("Legend"), "win.chart-legend"), (t!("Data Labels"), "win.chart-labels"), (t!("Grid Lines"), "win.chart-grid")]
}

fn fill_chart_menu(menu: &ElementMenu) {
    let types = menu.submenu(&t!("Type"));
    chart_types().for_each(|(label, kind)| command(&types, label, "run-chart", "chart.changeType", json!({"type": kind})));
    let elements = menu.submenu(&t!("Elements"));
    elements.command(&t!("Title…"), "win.chart-title");
    chart_elements().iter().for_each(|(label, action)| {
        elements.switch(label, action);
    });
    elements.command(&t!("Trendline…"), "win.chart-trendline");
    elements.command(&t!("Error Bars…"), "win.chart-errors");
    command(menu.home(), t!("Swap Rows and Columns"), "run-chart", "chart.switchRowColumn", json!({}));
    command(menu.home(), t!("Delete Chart"), "run-chart", "object.delete", json!({}));
    command(menu.insert(), t!("Insert Chart"), "run-cells", "insert.recommendedCharts", json!({}));
}

fn image_positions() -> [(String, &'static str); 3] {
    [(t!("Move and Resize with Cells"), "moveAndSize"), (t!("Move with Cells"), "moveOnly"), (t!("Fixed"), "absolute")]
}

fn fill_image_menu(menu: &ElementMenu) {
    let position = menu.submenu(&t!("Position"));
    for (label, mode) in image_positions() {
        command(&position, label, "run-image", "object.setAnchorMode", json!({"mode": mode}));
    }
    command(menu.home(), t!("Delete Image"), "run-image", "object.delete", json!({}));
    menu.insert().command(&t!("Insert Image…"), "win.picture");
}

pub fn shape_flips() -> [(String, &'static str); 2] {
    [(t!("Flip Horizontally"), "horizontal"), (t!("Flip Vertically"), "vertical")]
}

fn fill_shape_menu(menu: &ElementMenu) {
    menu.home().command(&t!("Edit Text"), "win.shape-text");
    menu.home().command(&t!("Shape Options…"), "win.shape-options");
    for (label, way) in shape_flips() {
        command(menu.home(), label, "run-shape", "shape.edit", json!({"flip": way}));
    }
    command(menu.home(), t!("Delete Shape"), "run-object", "object.delete", json!({}));
    let names = [t!("Arrow"), t!("Straight Line"), t!("Rectangle"), t!("Rounded Rectangle"), t!("Ellipse"), t!("Block Arrow")];
    for (label, kind) in std::iter::once((t!("Text Box"), "textBox")).chain(names.into_iter().zip(shapes::KINDS)) {
        menu.insert().command_with(&label, "win.insert-shape", Some(&kind.to_variant()));
    }
}

#[cfg(test)]
mod tests {
    use super::with_merge;

    #[test]
    fn a_customized_toolbar_keeps_its_order() {
        assert_eq!(with_merge(""), "");
        assert_eq!(with_merge("fill=room;align=always;borders=more"), "fill=room;align=always;merge=room;borders=more");
        assert_eq!(with_merge("align=more;fill=room"), "align=more;merge=more;fill=room");
        assert_eq!(with_merge("merge=always;align=room"), "merge=always;align=room");
    }
}
