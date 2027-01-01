//! Las hojas que son solo un gráfico. El motor las conserva tal cual, así que se ven pero no se cambian.
use super::*;
use stem::model::sheet::Visibility;

pub struct ChartSheet {
    /// Cuántas hojas del libro van antes que ella.
    pub before: usize,
    pub name: String,
    pub color: Option<[u8; 3]>,
    pub hidden: bool,
}

#[derive(Default)]
pub struct ChartSheets {
    pub list: Vec<ChartSheet>,
    /// El libro del que han salido.
    from: Option<Arc<Workbook>>,
    /// Ese libro con ellas detrás de las suyas.
    all: Option<Arc<Workbook>>,
}

impl Grid {
    pub fn chart_sheets(&self, doc: &Document) -> Rc<ChartSheets> {
        let mut cache = self.imp().chart_sheets.borrow_mut();
        if cache.from.as_ref().is_none_or(|wb| !Arc::ptr_eq(wb, doc.wb())) {
            let wb = doc.wb();
            let all = gridcraft_xlsx::with_chart_sheets(wb).map(Arc::new);
            let places = if all.is_some() { gridcraft_xlsx::chart_sheets(wb) } else { Vec::new() };
            let list = places.into_iter().map(|c| ChartSheet {
                before: c.before,
                color: c.sheet.tab_color.as_ref().and_then(|color| color.resolve(&wb.theme)),
                hidden: c.visibility != Visibility::Visible,
                name: c.sheet.name,
            });
            *cache = Rc::new(ChartSheets { list: list.collect(), from: Some(wb.clone()), all });
        }
        cache.clone()
    }

    /// Una de esas hojas, entera y centrada en ese tamaño, o en el suyo.
    pub fn chart_sheet_picture(&self, doc: &Document, index: usize, size: Option<(f64, f64)>) -> Option<gdk::Paintable> {
        let sheets = self.chart_sheets(doc);
        let wb = sheets.all.as_ref()?;
        let si = doc.wb().sheets.len() + index;
        let sh = wb.sheet(si)?;
        let anchor = sh.charts.first()?.anchor;
        let (w, h) = (f64::from(anchor.width).max(1.0), f64::from(anchor.height).max(1.0));
        let (width, height) = size.unwrap_or((w, h));
        let z = (width / w).min(height / h);
        let g = Geometry {
            lines: Rc::new(Lines::new(wb, si, sh)),
            z,
            head: (0.0, 0.0),
            gutter: (0.0, 0.0),
            scroll: ((w * z - width) / 2.0, (h * z - height) / 2.0),
            frozen: (0, 0),
            size: (width, height),
        };
        let area = Rect::new(0.0, 0.0, width as f32, height as f32);
        let s = gtk::Snapshot::new();
        let p = self.palette();
        s.append_color(&p.paper, &area);
        let object = self.imp().object.take();
        s.push_clip(&area);
        self.paint_objects(&s, &g, &p, wb, si, sh, &area);
        s.pop();
        self.imp().object.set(object);
        s.to_paintable(Some(&gtk::graphene::Size::new(width as f32, height as f32)))
    }
}
