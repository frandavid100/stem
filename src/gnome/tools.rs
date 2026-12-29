//! Cómo se reparte la barra inferior: qué se ve siempre, qué se ve si hay sitio y qué espera en ⋮.
//! Lo que hace cada herramienta está en `bar.rs`; aquí solo se colocan, a la espera de la pieza
//! común con Leaf y Petal.
use adw::prelude::*;
use gtk::glib;
use std::{
    cell::{Cell, OnceCell},
    rc::Rc,
};
use stem::t;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    Cells,
    Table,
    Chart,
    Image,
    Other,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// Siempre a la vista; si no cabe, la barra se desplaza.
    Always,
    Text,
    Cells,
    Elements,
}

pub struct Tool {
    pub widget: gtk::Widget,
    pub icon: &'static str,
    pub label: String,
    pub group: Group,
    /// Lo que hay que seleccionar para que pase delante.
    pub subject: Option<Subject>,
    /// Solo aparece con su elemento seleccionado.
    pub only: bool,
}

pub struct Toolbar {
    pub root: gtk::Overlay,
    tools: Vec<Tool>,
    boxes: [(gtk::Box, gtk::Separator); 4],
    stats: gtk::MenuButton,
    more: gtk::MenuButton,
    menu: gtk::Popover,
    list: gtk::Box,
    width: Cell<i32>,
    subject: Cell<Subject>,
    summary: Cell<bool>,
    costs: OnceCell<Vec<i32>>,
}

const GROUPS: [Group; 4] = [Group::Always, Group::Text, Group::Cells, Group::Elements];
const GAP: i32 = 3;
/// Sitio que se guarda para el resumen, para que las herramientas no bailen al seleccionar.
const SUMMARY: i32 = 120;

impl Toolbar {
    pub fn new(tools: Vec<Tool>, stats: &gtk::MenuButton) -> Rc<Toolbar> {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, GAP);
        let boxes = GROUPS.map(|group| {
            let separator = gtk::Separator::new(gtk::Orientation::Vertical);
            separator.set_visible(!matches!(group, Group::Always | Group::Text));
            line.append(&separator);
            let content = gtk::Box::new(gtk::Orientation::Horizontal, GAP);
            tools.iter().filter(|t| t.group == group).for_each(|t| content.append(&t.widget));
            line.append(&content);
            (content, separator)
        });
        let scrolled =
            gtk::ScrolledWindow::builder().child(&line).hexpand(true).vscrollbar_policy(gtk::PolicyType::Never).hscrollbar_policy(gtk::PolicyType::External).build();
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        let menu = gtk::Popover::new();
        // GTK no abre un menú más alto que el sitio que tiene.
        let rows = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).propagate_natural_width(true).build();
        menu.set_child(Some(&rows));
        let more = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .direction(gtk::ArrowType::Up)
            .popover(&menu)
            .tooltip_text(t!("More Tools"))
            .css_classes(["flat"])
            .build();
        let row = gtk::Box::new(gtk::Orientation::Horizontal, GAP);
        row.add_css_class("tool-bar");
        row.append(&scrolled);
        row.append(stats);
        row.append(&more);
        // Una capa vacía dice el ancho que hay, sea cual sea el de las herramientas.
        let ruler = gtk::DrawingArea::builder().can_target(false).build();
        let root = gtk::Overlay::builder().child(&row).build();
        root.add_overlay(&ruler);
        let bar = Rc::new(Toolbar {
            root,
            tools,
            boxes,
            stats: stats.clone(),
            more,
            menu,
            list,
            width: Cell::new(0),
            subject: Cell::new(Subject::Cells),
            summary: Cell::new(false),
            costs: OnceCell::new(),
        });
        let weak = Rc::downgrade(&bar);
        ruler.connect_resize(move |_, width, _| {
            // Durante el reparto del espacio no se puede cambiar lo que se ve.
            let weak = weak.clone();
            glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
                if let Some(bar) = weak.upgrade()
                    && bar.width.replace(width) != width
                {
                    bar.layout();
                }
                glib::ControlFlow::Break
            });
        });
        let weak = Rc::downgrade(&bar);
        // Se llena antes de abrirse, para que el teclado encuentre la primera fila.
        bar.more.set_create_popup_func(move |_| {
            if let Some(bar) = weak.upgrade() {
                bar.fill();
            }
        });
        bar
    }

    /// Sigue a la selección: una tabla, un gráfico o una imagen traen sus herramientas.
    pub fn follow(&self, subject: Subject, summary: bool) {
        let object = !matches!(subject, Subject::Cells | Subject::Table);
        self.tools.iter().filter(|t| t.group != Group::Elements).for_each(|t| t.widget.set_sensitive(!object));
        let changed = self.subject.replace(subject) != subject;
        if self.summary.replace(summary) != summary || changed {
            self.layout();
        }
    }

    fn layout(&self) {
        if self.width.get() == 0 {
            return;
        }
        let costs = self.costs.get_or_init(|| {
            self.tools
                .iter()
                .map(|t| {
                    t.widget.set_visible(true);
                    t.widget.measure(gtk::Orientation::Horizontal, -1).1 + GAP
                })
                .collect()
        });
        let subject = self.subject.get();
        let own = |t: &Tool| t.subject == Some(subject);
        let candidate = |t: &Tool| !t.only || own(t);
        // Los márgenes, las líneas entre grupos y el botón ⋮; cada grupo cuenta un hueco de más.
        let mut available = self.width.get() - 12 - 2 * (7 + 2 * GAP) - 40 + 2 * GAP;
        for (tool, cost) in self.tools.iter().zip(costs) {
            available -= if tool.group == Group::Always { *cost } else { 0 };
        }
        let room = available >= SUMMARY;
        available -= if room { SUMMARY } else { 0 };
        let mut turns: Vec<usize> = (0..self.tools.len()).filter(|i| self.tools[*i].group != Group::Always && candidate(&self.tools[*i])).collect();
        // Primero lo de la selección, luego las celdas y el tamaño de letra, y al final los demás elementos.
        turns.sort_by_key(|i| (!own(&self.tools[*i]), [Group::Cells, Group::Text].iter().position(|g| *g == self.tools[*i].group).unwrap_or(2)));
        let mut shown = vec![false; self.tools.len()];
        for i in turns {
            if costs[i] > available {
                // Las siguientes esperan también, para que la barra se llene siempre en el mismo orden.
                break;
            }
            available -= costs[i];
            shown[i] = true;
        }
        for (group, (content, separator)) in GROUPS.into_iter().zip(&self.boxes) {
            let mut order: Vec<usize> = (0..self.tools.len()).filter(|i| self.tools[*i].group == group).collect();
            order.sort_by_key(|i| !own(&self.tools[*i]));
            let mut previous: Option<&gtk::Widget> = None;
            for i in &order {
                let widget = &self.tools[*i].widget;
                content.reorder_child_after(widget, previous);
                previous = Some(widget);
                widget.set_visible(group == Group::Always || shown[*i]);
            }
            separator.set_visible(!matches!(group, Group::Always | Group::Text) && order.iter().any(|i| shown[*i]));
        }
        self.stats.set_visible(self.summary.get() && room);
        self.more.set_visible(self.waiting().next().is_some() || self.summary.get() && !room);
    }

    fn waiting(&self) -> impl Iterator<Item = &Tool> {
        let subject = self.subject.get();
        self.tools.iter().filter(move |t| (!t.only || t.subject == Some(subject)) && !t.widget.get_visible())
    }

    /// Lo que no cabe, con una sección por grupo.
    fn fill(self: &Rc<Self>) {
        if let Some(rows) = self.menu.child().and_downcast::<gtk::ScrolledWindow>() {
            rows.set_max_content_height((self.root.root().map_or(780, |w| w.height()) - 130).max(120));
        }
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        let summary = (self.summary.get() && !self.stats.get_visible()).then(|| self.stats.child().and_downcast::<gtk::Label>()).flatten();
        for (group, title) in [(Group::Text, t!("Text")), (Group::Cells, t!("Cells")), (Group::Elements, t!("Elements"))] {
            let mut rows: Vec<gtk::Button> = self.waiting().filter(|t| t.group == group).map(|t| self.row(&t.widget, Some(t.icon), &t.label)).collect();
            if let Some(label) = summary.as_ref().filter(|_| group == Group::Cells) {
                rows.push(self.row(self.stats.upcast_ref(), None, &label.label()));
            }
            if rows.is_empty() {
                continue;
            }
            if self.list.first_child().is_some() {
                self.list.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
            }
            self.list.append(&gtk::Label::builder().label(title).xalign(0.0).margin_start(10).margin_top(4).css_classes(["dim-label", "caption-heading"]).build());
            rows.iter().for_each(|r| self.list.append(r));
        }
    }

    fn row(self: &Rc<Self>, widget: &gtk::Widget, icon: Option<&str>, label: &str) -> gtk::Button {
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        if let Some(icon) = icon {
            line.append(&gtk::Image::from_icon_name(icon));
        }
        line.append(&gtk::Label::builder().label(label).xalign(0.0).hexpand(true).build());
        if widget.is::<gtk::MenuButton>() {
            line.append(&gtk::Image::from_icon_name("go-next-symbolic"));
        } else if widget.downcast_ref::<gtk::ToggleButton>().is_some_and(|b| b.is_active()) {
            line.append(&gtk::Image::from_icon_name("object-select-symbolic"));
        }
        let row = gtk::Button::builder().child(&line).css_classes(["flat", "menu-row"]).sensitive(widget.get_sensitive()).build();
        let (weak, widget) = (Rc::downgrade(self), widget.clone());
        row.connect_clicked(move |_| {
            let Some(bar) = weak.upgrade() else { return };
            bar.menu.popdown();
            if let Some(button) = widget.downcast_ref::<gtk::MenuButton>() {
                bar.lend(button);
            } else if let Some(button) = widget.downcast_ref::<gtk::Button>()
                && let Some(action) = button.action_name()
            {
                let _ = bar.root.activate_action(&action, button.action_target_value().as_ref());
            }
        });
        row
    }

    /// Abre en ⋮ el menú de una herramienta que no está a la vista, y se lo devuelve al cerrarse.
    fn lend(&self, owner: &gtk::MenuButton) {
        let Some(menu) = owner.popover() else { return };
        owner.set_popover(gtk::Popover::NONE);
        self.more.set_popover(Some(&menu));
        let handler = Rc::new(Cell::new(None));
        let (more, own, owner, taken) = (self.more.clone(), self.menu.clone(), owner.clone(), handler.clone());
        handler.set(Some(menu.connect_closed(move |menu| {
            if let Some(id) = taken.take() {
                menu.disconnect(id);
            }
            let (more, own, owner, menu) = (more.clone(), own.clone(), owner.clone(), menu.clone());
            // La opción elegida se ejecuta después de cerrarse.
            glib::idle_add_local_once(move || {
                more.set_popover(Some(&own));
                owner.set_popover(Some(&menu));
            });
        })));
        self.more.popup();
        // Con el teclado se sigue dentro del menú que se acaba de abrir.
        if menu.focus_child().is_none() {
            menu.child_focus(gtk::DirectionType::TabForward);
        }
    }
}
