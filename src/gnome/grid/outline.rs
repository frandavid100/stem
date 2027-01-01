//! Los grupos de filas y de columnas: una línea junto a los números o las letras que abarca cada
//! uno, y un botón para cerrarlo o abrirlo. Solo ocupan sitio si la hoja tiene grupos.
use super::{Geometry, Grid, paint::Palette, rect};
use gtk::{gdk, graphene::Rect, prelude::*};
use serde_json::json;
use stem::{
    core::{MAX_COLS, MAX_ROWS, RangeRef},
    engine::outline::{OutlineGroup, groups_with, max_level, summary_before},
    model::Sheet,
};

/// Lo que ocupa cada nivel.
const LANE: f64 = 18.0;
const BUTTON: f64 = 13.0;

/// Los grupos de una hoja.
#[derive(Default)]
pub(in crate::gnome) struct Outline {
    pub rows: Vec<OutlineGroup>,
    pub cols: Vec<OutlineGroup>,
    /// Cuántos niveles hay en filas y en columnas.
    levels: (u8, u8),
}

/// Qué abre o cierra un botón.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Toggle {
    Group { rows: bool, group: OutlineGroup },
    /// Todos los grupos de un nivel; están abiertos si `open`.
    Level { rows: bool, level: u8, open: bool },
}

impl Outline {
    pub fn new(sheet: &Sheet) -> Outline {
        if !sheet.show_outline_symbols {
            return Outline::default();
        }
        let levels = (max_level(&sheet.rows), max_level(&sheet.cols));
        let find = |rows: bool, lines, level| if level == 0 { Vec::new() } else { groups_with(lines, summary_before(sheet, rows)) };
        Outline { rows: find(true, &sheet.rows, levels.0), cols: find(false, &sheet.cols, levels.1), levels }
    }
    /// Ancho a la izquierda de los números y alto encima de las letras.
    pub fn size(&self) -> (f64, f64) {
        let of = |levels: u8| if levels == 0 { 0.0 } else { f64::from(levels) * LANE + 4.0 };
        (of(self.levels.0), of(self.levels.1))
    }
    fn list(&self, rows: bool) -> &[OutlineGroup] {
        if rows { &self.rows } else { &self.cols }
    }
    fn levels(&self, rows: bool) -> u8 {
        if rows { self.levels.0 } else { self.levels.1 }
    }
    /// Si la línea está dentro de un grupo cerrado que se puede abrir.
    pub fn closes(&self, rows: bool, line: u32) -> bool {
        self.list(rows).iter().any(|g| g.collapsed && g.has_summary() && g.contains(line))
    }
    fn is_open(&self, rows: bool, level: u8) -> bool {
        self.list(rows).iter().any(|g| g.level == level && !g.collapsed)
    }
}

/// El centro de la franja de un nivel; el primero es el de fuera.
fn lane(level: u8) -> f64 {
    2.0 + (f64::from(level) - 0.5) * LANE
}

fn level_at(at: f64, levels: u8) -> Option<u8> {
    let level = ((at - 2.0) / LANE).floor() as i64 + 1;
    u8::try_from(level).ok().filter(|l| (1..=levels).contains(l))
}

/// Un rectángulo dado a lo largo y a lo ancho de las líneas, para filas o para columnas.
fn place(rows: bool, along: f64, across: f64, length: f64, width: f64) -> Rect {
    if rows { rect(across, along, width, length) } else { rect(along, across, length, width) }
}

fn button(s: &gtk::Snapshot, rows: bool, along: f64, across: f64, size: f64, open: bool, p: &Palette) {
    let size = size.round();
    let (a, b) = ((along - size / 2.0).round(), (across - size / 2.0).round());
    let r = place(rows, a, b, size, size);
    let round = gtk::gsk::RoundedRect::from_rect(r, 3.5);
    s.push_rounded_clip(&round);
    s.append_color(&p.paper, &r);
    s.pop();
    s.append_border(&round, &[1.0; 4], &[p.head_text; 4]);
    let (x, y) = (f64::from(r.x()), f64::from(r.y()));
    let middle = (size / 2.0 - 0.5).floor();
    let length = size - 6.0;
    if length >= 3.0 {
        s.append_color(&p.ink, &rect(x + 3.0, y + middle, length, 1.0));
        if !open {
            s.append_color(&p.ink, &rect(x + middle, y + 3.0, 1.0, length));
        }
    }
}

impl Geometry {
    /// Dónde empieza y acaba una línea, a lo largo.
    fn span(&self, rows: bool, line: u32) -> (f64, f64) {
        if rows { (self.y(line), self.y_end(line)) } else { (self.x(line), self.x_end(line)) }
    }
}

impl Grid {
    pub(super) fn paint_outline(&self, s: &gtk::Snapshot, g: &Geometry, p: &Palette) {
        let outline = &g.lines.outline;
        let stroke = gdk::RGBA::new(p.head_text.red(), p.head_text.green(), p.head_text.blue(), p.head_text.alpha() * 0.6);
        for rows in [true, false] {
            let (gutter, head, count) = if rows { (g.gutter.0, g.head.1, MAX_ROWS) } else { (g.gutter.1, g.head.0, MAX_COLS) };
            if gutter == 0.0 {
                continue;
            }
            for (area, r, c) in g.panes() {
                let lines = if rows { r } else { c };
                let (from, length) = if rows { (area.y() as f64, area.height() as f64) } else { (area.x() as f64, area.width() as f64) };
                // Cada panel pinta su parte una vez.
                if (if rows { c.0 } else { r.0 }) != 0 && (if rows { g.frozen.1 } else { g.frozen.0 }) > 0 {
                    continue;
                }
                s.push_clip(&place(rows, from, 0.0, length, gutter));
                for group in outline.list(rows) {
                    let (first, last) = if group.summary_before { (group.start.saturating_sub(1), group.end) } else { (group.start, group.end.saturating_add(1)) };
                    if last < lines.0 || first > lines.1 {
                        continue;
                    }
                    let across = lane(group.level);
                    let summary = Some(group.summary()).filter(|l| group.has_summary() && *l < count);
                    let (a, b) = (g.span(rows, group.start.max(lines.0)).0, g.span(rows, group.end.min(lines.1)).1);
                    if b - a > 1.0 {
                        // La línea llega hasta su botón.
                        let (mut a, mut b) = (a + 4.0, b - 4.0);
                        match summary.map(|l| (l, g.span(rows, l))) {
                            Some((l, (y0, y1))) if y1 > y0 && lines.0 <= l && l <= lines.1 => {
                                if group.summary_before { a = (y0 + y1) / 2.0 } else { b = (y0 + y1) / 2.0 }
                            }
                            Some((l, _)) if l > lines.1 && !group.summary_before => b += 4.0,
                            _ => {}
                        }
                        // Cortada por el borde del panel, sigue hasta él.
                        if group.start < lines.0 && !(group.summary_before && summary.is_some_and(|l| l >= lines.0)) { a -= 4.0 }
                        s.append_color(&stroke, &place(rows, a, across - 1.0, b - a, 2.0));
                    }
                    if let Some((y0, y1)) = summary.filter(|l| lines.0 <= *l && *l <= lines.1).map(|l| g.span(rows, l))
                        && y1 - y0 >= 6.0
                    {
                        button(s, rows, (y0 + y1) / 2.0, across, BUTTON.min(y1 - y0 - 2.0), !group.collapsed, p);
                    }
                }
                s.pop();
            }
            // En la esquina, uno por nivel para cerrar o abrir todos sus grupos.
            let (a, b) = if rows { (g.gutter.1, head) } else { (g.gutter.0, head) };
            if b - a >= BUTTON {
                for level in 1..=outline.levels(rows) {
                    button(s, rows, (a + b) / 2.0, lane(level), BUTTON, outline.is_open(rows, level), p);
                }
            }
        }
    }

    /// Agrupa o desagrupa las filas o las columnas seleccionadas; de unas celdas, sus filas.
    pub fn group_selection(&self, on: bool) {
        let Some((rows, ranges)) = self.read(|d| {
            let ranges = d.selection().ranges.clone();
            (!ranges.iter().all(|r| r.is_full_cols() && !r.is_full_rows()), ranges)
        }) else { return };
        let mut lines: Vec<(u32, u32)> = ranges.iter().map(|r| if rows { (r.start.row, r.end.row) } else { (r.start.col, r.end.col) }).collect();
        lines.sort_unstable();
        // Las seguidas son un solo grupo, y nada se agrupa dos veces.
        lines.dedup_by(|b, a| {
            let joined = b.0 <= a.1.saturating_add(1);
            if joined {
                a.1 = a.1.max(b.1);
            }
            joined
        });
        let list: Vec<String> = lines.iter().map(|(a, b)| if rows { RangeRef::rows(*a, *b) } else { RangeRef::cols(*a, *b) }.a1()).collect();
        self.run(if on { "data.group" } else { "data.ungroup" }, json!({(if rows { "rows" } else { "cols" }): list.join(",")}));
    }

    /// El botón que hay en un punto de las franjas; la línea de un grupo también lo cierra.
    pub(super) fn toggle_at(&self, g: &Geometry, x: f64, y: f64) -> Option<Toggle> {
        let rows = x < g.gutter.0;
        let (along, across, head, inner) = if rows { (y, x, g.head.1, g.gutter.1) } else { (x, y, g.head.0, g.gutter.0) };
        let outline = &g.lines.outline;
        let level = level_at(across, outline.levels(rows))?;
        if along < head {
            return (along >= inner && head - inner >= BUTTON).then(|| Toggle::Level { rows, level, open: outline.is_open(rows, level) });
        }
        let line = if rows { g.row_at(y) } else { g.col_at(x) };
        let mut here = outline.list(rows).iter().filter(|o| o.level == level);
        let group = here.clone().find(|o| o.has_summary() && o.summary() == line).or_else(|| here.find(|o| !o.collapsed && o.contains(line)))?;
        Some(Toggle::Group { rows, group: *group })
    }

    pub(super) fn toggle(&self, toggle: Toggle) {
        match toggle {
            Toggle::Group { rows, group } => {
                let lines = if rows { RangeRef::rows(group.start, group.end) } else { RangeRef::cols(group.start, group.end) };
                let id = if group.collapsed { "data.showDetail" } else { "data.hideDetail" };
                self.run(id, json!({(if rows { "rows" } else { "cols" }): lines.a1(), "level": group.level}));
            }
            Toggle::Level { rows, level, open } => {
                self.run("data.showLevels", json!({(if rows { "rows" } else { "cols" }): level + u8::from(!open)}));
            }
        }
    }
}
