//! Ediciones al azar de lo que llegó con la 0.2, para que el recorrido de `check_books` las mezcle con
//! las demás: ordenar, listas, reglas de color, grupos, formas, nombres, protección y consultas.
use super::{check_books::Dice, ui::{Page, Ui}};
use serde_json::{Value as Json, json};
use std::rc::Rc;
use stem::{
    core::{CellRef, RangeRef, addr::col_to_letters},
    document::Document,
    limits::{self, Form},
    model::{CfOperator, ValidationKind},
    names, protect, queries, rules, shapes, subtotals,
};

/// Hace algo en `range` y dice qué. `used` son las celdas con datos de la hoja.
pub(super) fn edit(ui: &Rc<Ui>, page: &Rc<Page>, dice: &mut Dice, range: RangeRef, used: RangeRef) -> String {
    let at = range.start;
    let run = |id: &str, params: Json| said(&format!("{} {id} {params}", range.a1()), ui.try_run(id, params.clone()).map(|_| ()));
    let choice = dice.below(30);
    let what = match choice {
        0 => run("home.superscript", json!({"on": true})),
        1 => run("home.orientation", json!({"angle": dice.of(&[90, -90, 45, 0])})),
        2 => run("home.numberFormat", json!({"code": dice.of(&["0.00\" kg\"", "[Red]-0;0", "d mmm yyyy"])})),
        3 | 4 => {
            let (rows, on) = (dice.below(3) > 0, dice.below(4) > 0);
            let lines = if rows { RangeRef::rows(range.start.row, range.end.row) } else { RangeRef::cols(range.start.col, range.end.col) };
            run(if on { "data.group" } else { "data.ungroup" }, json!({(if rows { "rows" } else { "cols" }): lines.a1()}))
        }
        5 => run("data.showLevels", json!({"rows": 1 + dice.below(2)})),
        6 => run("pageLayout.pageSetup", json!({"orientation": dice.of(&["landscape", "portrait"])})),
        7 => run("insert.link", json!({"cell": at.a1(), "url": "https://example.org/", "text": "enlace"})),
        _ => {
            let doc = &mut *page.doc.borrow_mut();
            // Para lo que necesita una lista, la celda ha de estar dentro de los datos.
            if matches!(choice, 8..=13) {
                let inside = CellRef::new(at.row.min(used.end.row), at.col.min(used.end.col));
                doc.select(&[RangeRef::cell(inside)], inside);
            }
            on_document(doc, dice, choice, range)
        }
    };
    page.grid.refresh();
    what
}

fn said(what: &str, done: Result<(), String>) -> String {
    match done {
        Ok(()) => what.to_string(),
        Err(e) => format!("{what} (no: {})", e.chars().take(60).collect::<String>()),
    }
}

fn on_document(doc: &mut Document, dice: &mut Dice, choice: usize, range: RangeRef) -> String {
    let (at, sheet) = (range.start, doc.sheet_index());
    match choice {
        8 | 9 => {
            let Some(block) = doc.block() else { return "ordenar: no hay datos".into() };
            let r = block.beside.unwrap_or(block.range);
            let mut col = || r.start.col + dice.below(r.width() as usize) as u32;
            let mut by = vec![(col(), false), (col(), true)];
            by.dedup_by_key(|(c, _)| *c);
            said(&format!("ordenar {} por {by:?}", r.a1()), doc.sort(r, block.header, &by))
        }
        10 => {
            let Some(block) = doc.block() else { return "duplicados: no hay datos".into() };
            let r = block.beside.unwrap_or(block.range);
            let col = r.start.col + dice.below(r.width() as usize) as u32;
            said(&format!("quitar duplicados de {} por {}", r.a1(), col_to_letters(col)), doc.drop_duplicates(r, block.header, &[col]).map(|_| ()))
        }
        11 | 12 => {
            let Some(list) = subtotals::list(doc) else { return "subtotales: no hay lista".into() };
            if list.now.is_some() && dice.below(2) == 0 {
                return said(&format!("quitar subtotales de {}", list.range.a1()), doc.remove_subtotals(list.range));
            }
            let columns: Vec<u32> = list.columns.iter().filter(|c| c.numbers).map(|c| c.index).take(3).collect();
            let choice = subtotals::Choice { range: list.range, by: dice.of(&list.columns).index, function: subtotals::Function::Sum, columns };
            said(&format!("subtotales {choice:?}"), doc.put_subtotals(&choice))
        }
        13 => {
            let region = doc.selection().active;
            let column = RangeRef::new(region, CellRef::new(region.row + 20, region.col));
            doc.select(&[column], region);
            said(&format!("separar textos de {}", column.a1()), doc.split_texts(" "))
        }
        14..=16 => {
            let wide = RangeRef::new(at, CellRef::new(at.row + 15, range.end.col));
            let rule = match dice.below(4) {
                0 => dice.of(&rules::scales()).1.clone(),
                1 => dice.of(&rules::bars()).1.clone(),
                2 => rules::dots(false),
                _ => {
                    let values = [dice.below(100).to_string(), String::new()];
                    let choice = rules::Choice { when: rules::When::Is(CfOperator::Greater), values, count: 10, period: "today".into(), style: dice.of(&rules::styles()).1.clone() };
                    match doc.rule_of(&choice, at, &[wide], None) {
                        Ok(rule) => rule,
                        Err(e) => return format!("regla (no: {e})"),
                    }
                }
            };
            said(&format!("regla de color en {}", wide.a1()), doc.add_rule(vec![wide], rule))
        }
        17 => {
            let many = doc.sheet().cond_formats.len();
            if many == 0 { "quitar regla: no hay".into() } else { said("quitar regla", doc.remove_rule(dice.below(many))) }
        }
        18..=20 => {
            let column = RangeRef::new(at, CellRef::new(at.row + 10, at.col));
            doc.select(&[column], at);
            let was = limits::start(doc.sheet(), &[column], at);
            let mut form = Form::of(doc.wb(), sheet, &was);
            if dice.below(2) == 0 {
                (form.kind, form.first) = (ValidationKind::List, "sí, no, quizá".into());
            } else {
                (form.kind, form.op, form.first, form.second) = (ValidationKind::Whole, CfOperator::Between, "1".into(), "100".into());
            }
            let done = form.read(doc.wb(), sheet, &was).and_then(|new| doc.set_limit(&was, new));
            said(&format!("límite {:?} en {}", form.kind, column.a1()), done)
        }
        21 | 22 => match doc.insert_shape(dice.of(&["textBox", "rectangle", "line", "ellipse"])) {
            Ok(id) if doc.sheet().shapes.iter().any(|s| s.id == id && !shapes::has_inside(s)) => format!("línea {id}"),
            Ok(id) => said(&format!("forma {id}"), doc.run("shape.edit", json!({"id": id, "text": "Un texto"})).map(|_| ())),
            Err(e) => format!("forma (no: {e})"),
        },
        23 => {
            let Some(shape) = doc.sheet().shapes.iter().find(|s| shapes::can_change(s)).cloned() else { return "aspecto de forma: no hay".into() };
            let old = shapes::look(doc, &shape);
            let new = shapes::Look { fill: Some([1, 2, 3]), rotation: 30.0, ..old.clone() };
            said(&format!("aspecto de la forma {}", shape.id), doc.set_shape_look(shape.id, &old, &new))
        }
        24 | 25 => {
            let name = format!("nombre_{}", dice.below(1000));
            said(&format!("llamar {name} a {}", range.a1()), names::name_selection(doc, &name).map(|_| ()))
        }
        26 => {
            let ours: Vec<usize> = doc.wb().names.iter().enumerate().filter(|(_, n)| n.name.starts_with("nombre_")).map(|(i, _)| i).collect();
            if ours.is_empty() { "quitar nombre: no hay".into() } else { said("quitar nombre", names::delete(doc, *dice.of(&ours))) }
        }
        27 => said(&format!("proteger menos {}", range.a1()), protect::protect(doc, sheet, Some(&[range]), "")),
        28 => said("desproteger", protect::unprotect(doc, sheet, "")),
        _ => {
            let file = std::env::temp_dir().join(format!("stem-mezcla-{}.csv", std::process::id()));
            let _ = std::fs::write(&file, "Mes,Importe\nenero,12.5\nfebrero,7\nmarzo,3\n");
            let look = match queries::look(doc.wb(), &queries::Choice::new(file, false)) {
                Ok(look) => look,
                Err(e) => return format!("consulta (no: {e})"),
            };
            doc.session.query_sources = look.read.clone();
            let params = json!({"source": look.source, "steps": look.steps(), "sheet": doc.sheet().name, "cell": at.a1()});
            let done = doc.insert_data("query.create", params, &look.arranged.amounts);
            doc.session.query_sources = Vec::new();
            said(&format!("consulta en {}", at.a1()), done.map(|_| ()))
        }
    }
}
