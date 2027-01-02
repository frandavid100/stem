//! `STEM_CHECK_LARGE=filas stem`: hace una hoja con esas filas y mide cuánto deja parada la ventana
//! cada cosa que se puede hacer con ella. Con `STEM_CHECK_ONLY=texto`, solo lo que lleve ese texto;
//! con `STEM_CHECK_BOOK=libro`, en la primera hoja de ese libro.
//!
//! Cada línea dice los milisegundos de la acción, los de la peor espera que viene después (pintar,
//! las miniaturas, las comprobaciones) y los de deshacerla.
use super::{check::settle, ui::Ui};
use adw::prelude::*;
use gtk::{gdk, glib};
use serde_json::{Value as Json, json};
use std::{cell::RefCell, path::Path, rc::Rc, time::Instant};
use stem::{
    core::{CellRef, RangeRef},
    document::Document,
    engine::cf::CfCache,
    limits, rules, search, subtotals,
};

/// Doce columnas como las de una lista de ventas: textos, números, fechas y dos fórmulas por fila.
fn book(rows: u32) -> Document {
    let mut text = String::from("Pedido,Cliente,Zona,Nombre,Unidades,Precio,Importe,Descuento,Fecha,Código,Nota,Estado\n");
    let mut dice = 12345u32;
    let mut throw = |n: u32| {
        dice = dice.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (dice >> 8) % n
    };
    for i in 2..=rows + 1 {
        text += &format!(
            "{},Cliente {},Zona {:05},\"Pérez {}, Ana\",{},{}.25,=E{i}*F{i},\"=IF(G{i}>500,G{i}*0.1,0)\",2026-{:02}-{:02},A{:06},texto de prueba {},{}\n",
            throw(rows * 4), throw(500), i / 10, throw(3000), throw(90), throw(40), 1 + throw(12), 1 + throw(28), throw(900_000), throw(rows), ["abierto", "cerrado", "pagado"][throw(3) as usize],
        );
    }
    Document::from_bytes(Path::new("Grande.csv"), text.as_bytes(), None).expect("se lee")
}

/// La vuelta más larga del programa mientras hay algo que hacer: lo que se notaría parado.
fn worst(ms: u128) -> u128 {
    let (context, start) = (glib::MainContext::default(), Instant::now());
    let mut worst = 0;
    while start.elapsed().as_millis() < ms {
        let turn = Instant::now();
        if context.iteration(false) {
            worst = worst.max(turn.elapsed().as_millis());
        } else {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }
    worst
}

pub fn run(ui: &Rc<Ui>, rows: &str) {
    let rows: u32 = rows.parse().unwrap_or(10_000);
    let only = std::env::var("STEM_CHECK_ONLY").unwrap_or_default();
    let doc = match std::env::var_os("STEM_CHECK_BOOK") {
        Some(path) => Document::open(Path::new(&path), None).expect("se abre"),
        None => {
            // Como un libro recién abierto, con sus resultados ya guardados.
            let path = std::env::temp_dir().join(format!("stem-grande-{}.xlsx", std::process::id()));
            book(rows).save(&path).expect("se guarda");
            Document::open(&path, None).expect("se abre")
        }
    };
    ui.add_page(doc);
    let page = ui.page().expect("hay libro");
    worst(2000);
    let used = page.doc.borrow().sheet().used_range().expect("hay datos");
    let (last, middle) = (used.end.row, used.end.row / 2);
    println!("{} filas", last + 1);
    let at = |text: &str| CellRef::parse(text).unwrap();
    let column = |c: u32| RangeRef::new(CellRef::new(1, c), CellRef::new(last, c));
    let select = |range: RangeRef| page.doc.borrow_mut().select(&[range], range.start);
    let one = |row: u32, col: u32| RangeRef::cell(CellRef::new(row, col));
    let close = || {
        while let Some(dialog) = ui.window.visible_dialog() {
            dialog.force_close();
            settle();
        }
    };
    // Lo que hay que dejar hecho para una acción, sin medirlo; después, la acción.
    let measure = |name: &str, before: &dyn Fn(), work: &dyn Fn() -> Result<(), String>| {
        if !name.contains(&only) {
            return;
        }
        let first = page.doc.borrow().state().undo.len();
        before();
        page.grid.refresh();
        ui.update();
        worst(150);
        let had = page.doc.borrow().state().undo.len();
        let start = Instant::now();
        let done = work();
        let action = start.elapsed().as_millis();
        let after = worst(700.max(action / 4).min(4000));
        close();
        let steps = page.doc.borrow().state().undo.len().saturating_sub(had);
        let start = Instant::now();
        if steps > 0 {
            ui.run("edit.undo", json!({"steps": steps}));
        }
        let undo = start.elapsed().as_millis();
        let start = Instant::now();
        if steps > 0 {
            ui.run("edit.redo", json!({"steps": steps}));
        }
        let redo = start.elapsed().as_millis();
        let all = page.doc.borrow().state().undo.len().saturating_sub(first);
        if all > 0 {
            ui.run("edit.undo", json!({"steps": all}));
        }
        let slow = if action.max(after).max(undo).max(redo) > 1000 { "LENTO" } else { "     " };
        println!("{slow} {name:<34} {action:>7} {after:>7} {undo:>7} {redo:>7}{}", done.err().map_or_else(String::new, |e| format!("  (no: {e})")));
        worst(100);
    };
    let nothing = || ();
    println!("      {:<34} {:>7} {:>7} {:>7} {:>7}", "", "acción", "después", "deshace", "rehace");
    let run = |id: &str, params: Json| ui.try_run(id, params).map(|_| ());
    let in_doc = |work: &dyn Fn(&mut Document) -> Result<(), String>| {
        let done = work(&mut page.doc.borrow_mut());
        ui.refresh(&page);
        done
    };
    let whole = || page.doc.borrow().block().expect("hay lista");

    measure("escribir un número", &|| select(one(middle, 4)), &|| {
        page.grid.select_cell(CellRef::new(middle, 4));
        page.grid.start_edit(super::grid::Mode::Enter, true);
        page.grid.buffer().set_text("77");
        if page.grid.commit(false) { Ok(()) } else { Err("no se escribe".into()) }
    });
    measure("elegir la hoja entera", &nothing, &|| run("edit.selectAll", json!({})));
    measure("elegir una columna", &nothing, &|| {
        in_doc(&|doc| {
            doc.select(&[RangeRef::cols(4, 4)], CellRef::new(0, 4));
            Ok(())
        })
    });
    for (name, dialog) in [
        ("ventana de ordenar", super::tidy::sort as fn(&Rc<Ui>)),
        ("ventana de duplicados", super::tidy::duplicates),
        ("ventana de subtotales", super::subtotals::edit),
        ("ventana de reglas de color", super::rules::show),
        ("ventana de valores permitidos", super::limits::edit),
        ("ventana de preparar página", super::printing::page_setup),
    ] {
        measure(name, &|| select(one(middle, 2)), &|| {
            dialog(ui);
            Ok(())
        });
    }
    measure("ventana de separar texto", &|| select(column(3)), &|| {
        super::tidy::split(ui);
        Ok(())
    });
    measure("ordenar por un texto", &|| select(one(middle, 1)), &|| run("data.sortAscending", json!({})));
    measure("ordenar por dos columnas", &|| select(one(middle, 1)), &|| {
        let block = whole();
        in_doc(&|doc| doc.sort(block.range, block.header, &[(1, false), (4, true)]))
    });
    measure("poner el filtro", &|| select(one(middle, 1)), &|| run("data.filter", json!({})));
    let filtered = || {
        select(one(middle, 1));
        ui.run("data.filter", json!({}));
    };
    let rect = gdk::Rectangle::new(100, 20, 60, 20);
    measure("menú del filtro, 500 valores", &filtered, &|| {
        super::dialogs::filter(ui, at("B1"), rect);
        Ok(())
    });
    measure("menú del filtro, muchos valores", &filtered, &|| {
        super::dialogs::filter(ui, at("A1"), rect);
        Ok(())
    });
    page.grid.grab_focus();
    let by = |column: &str, value: &str| json!({"column": column, "values": [value]});
    measure("filtrar por un valor", &filtered, &|| {
        ui.filter(at("L1"), by("L", "pagado"));
        Ok(())
    });
    measure("quitar el filtro", &|| {
        filtered();
        ui.filter(at("L1"), by("L", "pagado"));
    }, &|| run("data.filter", json!({})));
    measure("quitar duplicados", &|| select(one(middle, 1)), &|| {
        let block = whole();
        in_doc(&|doc| doc.drop_duplicates(block.range, block.header, &[1, 4]).map(|_| ()))
    });
    measure("separar texto en columnas", &|| select(column(3)), &|| in_doc(&|doc| doc.split_texts(",")));
    let put = || {
        select(one(middle, 2));
        in_doc(&|doc| {
            let list = subtotals::list(doc).ok_or("no hay lista")?;
            doc.put_subtotals(&subtotals::Choice { range: list.range, by: 2, function: subtotals::Function::Sum, columns: vec![4, 6] })
        })
    };
    measure("poner subtotales", &nothing, &put);
    measure("volver a poner subtotales", &|| drop(put()), &put);
    measure("quitar subtotales", &|| drop(put()), &|| {
        in_doc(&|doc| {
            let list = subtotals::list(doc).ok_or("no hay lista")?;
            doc.remove_subtotals(list.range)
        })
    });
    measure("cerrar los grupos", &|| drop(put()), &|| run("data.showLevels", json!({"rows": 2})));
    measure("abrir los grupos", &|| {
        drop(put());
        ui.run("data.showLevels", json!({"rows": 2}));
    }, &|| run("data.showLevels", json!({"rows": 3})));
    measure("agrupar mil filas", &nothing, &|| run("data.group", json!({"rows": "101:1100"})));
    for (name, rule) in [("regla: escala de color", rules::scales()[0].1.clone()), ("regla: barras", rules::bars()[0].1.clone()), ("regla: puntos", rules::dots(false))] {
        measure(name, &|| select(column(4)), &|| in_doc(&|doc| doc.add_rule(vec![column(4)], rule.clone())));
    }
    for (name, when) in [("regla: mayor que", rules::When::Is(stem::model::CfOperator::Greater)), ("regla: repetidos", rules::When::Repeated)] {
        measure(name, &|| select(column(1)), &|| {
            in_doc(&|doc| {
                let choice = rules::Choice { when, values: ["50".into(), String::new()], count: 10, period: "today".into(), style: rules::styles()[0].1.clone() };
                let rule = doc.rule_of(&choice, CellRef::new(1, 1), &[column(1)], None)?;
                doc.add_rule(vec![column(1)], rule)
            })
        });
    }
    measure("escribir con reglas puestas", &|| {
        drop(in_doc(&|doc| doc.add_rule(vec![column(4)], rules::scales()[0].1.clone())));
        select(one(middle, 4));
    }, &|| run("cell.set", json!({"cell": CellRef::new(middle, 4).a1(), "input": "55"})));
    measure("valores permitidos", &|| select(column(4)), &|| {
        in_doc(&|doc| {
            let was = limits::start(doc.sheet(), &[column(4)], CellRef::new(1, 4));
            let mut form = limits::Form::of(doc.wb(), 0, &was);
            (form.kind, form.op, form.first, form.second) = (stem::model::ValidationKind::Whole, stem::model::CfOperator::Between, "1".into(), "100".into());
            let new = form.read(doc.wb(), 0, &was)?;
            doc.set_limit(&was, new)
        })
    });
    measure("copiar una columna", &|| select(column(4)), &|| run("edit.copy", json!({})));
    measure("copiar la hoja entera", &|| select(used), &|| run("edit.copy", json!({})));
    let copied = || {
        select(used);
        ui.run("edit.copy", json!({}));
        select(one(0, 14));
    };
    measure("pegar la hoja entera", &copied, &|| run("edit.paste", json!({})));
    measure("pegar solo los valores", &copied, &|| run("edit.pasteSpecial", json!({"what": "values"})));
    let foreign = RefCell::new(String::new());
    measure("pegar texto de fuera", &|| {
        foreign.replace((0..=last).map(|i| format!("{i}\ttexto {i}\t{},5\n", i % 97)).collect());
        select(one(0, 14));
    }, &|| run("edit.paste", json!({"text": foreign.borrow().as_str()})));
    measure("insertar una fila", &|| select(one(5, 0)), &|| run("home.insertRows", json!({"rows": "6"})));
    measure("insertar mil filas", &nothing, &|| run("home.insertRows", json!({"rows": "6:1005"})));
    measure("insertar una columna", &nothing, &|| run("home.insertColumns", json!({"cols": "C"})));
    measure("borrar una fila", &nothing, &|| run("home.deleteRows", json!({"rows": "6"})));
    measure("borrar la mitad de las filas", &nothing, &|| run("home.deleteRows", json!({"rows": format!("6:{middle}")})));
    measure("borrar las filas que se ven", &|| {
        filtered();
        ui.filter(at("L1"), by("L", "pagado"));
        select(RangeRef::rows(1, last));
    }, &|| run("home.deleteRows", json!({})));
    measure("borrar una columna", &nothing, &|| run("home.deleteColumns", json!({"cols": "D"})));
    measure("vaciar una columna", &|| select(column(4)), &|| run("edit.clearContents", json!({})));
    measure("rellenar hacia abajo", &|| select(one(1, 12)), &|| {
        in_doc(&|doc| {
            doc.run("cell.set", json!({"cell": "M2", "input": "=E2+F2"}))?;
            doc.auto_fill(one(1, 12), column(12)).map(|_| ())
        })
    });
    measure("negrita en una columna", &|| select(RangeRef::cols(4, 4)), &|| run("home.bold", json!({"on": true})));
    measure("negrita en la hoja entera", &|| select(used), &|| run("home.bold", json!({"on": true})));
    measure("bordes en la hoja entera", &|| select(used), &|| run("home.borders", json!({"preset": "all"})));
    measure("formato de número", &|| select(RangeRef::cols(4, 7)), &|| run("home.numberFormat", json!({"code": "#,##0.00"})));
    measure("ajustar el ancho", &|| select(RangeRef::cols(0, 11)), &|| run("home.autofitColumnWidth", json!({})));
    measure("ajustar el texto", &|| select(RangeRef::cols(10, 10)), &|| run("home.wrapText", json!({"on": true})));
    measure("ocultar filas", &nothing, &|| run("home.hideRows", json!({"rows": format!("6:{middle}")})));
    measure("convertir en tabla", &|| select(one(middle, 1)), &|| run("insert.table", json!({})));
    measure("gráfico de dos columnas", &|| select(RangeRef::new(at("D1"), CellRef::new(last, 4))), &|| run("insert.recommendedCharts", json!({})));
    measure("nota en una celda", &|| select(one(5, 1)), &|| run("review.newNote", json!({"cell": "B6", "text": "una nota", "author": "Stem"})));
    measure("duplicar la hoja", &nothing, &|| run("sheet.move", json!({"sheet": 0, "to": 1, "copy": true})));
    measure("cambiar el nombre de la hoja", &nothing, &|| run("sheet.rename", json!({"sheet": 0, "name": "Otra"})));
    let query = |text: &str, replacing: bool| search::Query { text: text.into(), replacing, ..Default::default() };
    measure("buscar lo que no está", &nothing, &|| {
        println!("      encontrado {}", search::find(page.doc.borrow().wb(), &query("zzzz", false)).len());
        Ok(())
    });
    measure("buscar en la barra lateral", &|| ui.show_sidebar(), &|| {
        ui.sidebar.get().ok_or("no hay barra")?.start_search(false);
        settle();
        let text = gtk::prelude::GtkWindowExt::focus(&ui.window).and_downcast::<gtk::Text>().ok_or("no hay dónde escribir")?;
        text.set_text("prueba");
        Ok(())
    });
    // Buscarlo se hace en segundo plano.
    let (replacing, found) = (query("prueba", true), RefCell::new(Vec::new()));
    let find = || *found.borrow_mut() = search::find(page.doc.borrow().wb(), &replacing);
    measure("reemplazar en todas las filas", &find, &|| {
        ui.replace(&replacing, &found.borrow(), "ensayo");
        Ok(())
    });
    measure("revisar el libro", &nothing, &|| {
        ui.show_review(0);
        Ok(())
    });
    measure("nombrar un rango", &|| select(column(4)), &|| in_doc(&|doc| stem::names::name_selection(doc, "unidades_todas").map(|_| ())));
    measure("proteger la hoja", &nothing, &|| in_doc(&|doc| stem::protect::protect(doc, 0, Some(&[column(4)]), "")));
    measure("colores de las reglas, calcular", &|| drop(in_doc(&|doc| doc.add_rule(vec![column(4)], rules::scales()[0].1.clone()))), &|| {
        let doc = page.doc.borrow();
        let _ = CfCache::default();
        let _ = doc.sheet().cond_formats.len();
        Ok(())
    });
    if "guardar y copia".contains(&only) {
        ui.run("cell.set", json!({"cell": "E5", "input": "3"}));
        println!("      la copia de recuperación deja parada la ventana {} ms", worst(20_000));
        let path = page.doc.borrow().path.clone();
        super::files::save(ui);
        println!("      guardar {:?} la deja {} ms", path, worst(15_000));
    }
    println!("FIN");
    std::process::exit(0);
}
