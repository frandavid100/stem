//! `STEM_CHECK=lista.txt stem`: abre cada libro de la lista, pinta todas sus hojas, escribe en una
//! celda, lo deshace y cierra. Para encontrar cierres y lentitud con archivos reales.
//! Con `STEM_CHECK_SHEETS=1` prueba además el menú de las hojas; GTK no debe quejarse de ningún
//! `GtkListBoxRow`.
use super::ui::Ui;
use gtk::glib;
use serde_json::json;
use std::{path::Path, rc::Rc, time::Instant};
use stem::{core::CellRef, document::Document};

fn settle() {
    let context = glib::MainContext::default();
    let start = Instant::now();
    // Dos fotogramas: uno para colocar los widgets y otro para pintarlos.
    while start.elapsed().as_millis() < 40 || context.pending() && start.elapsed().as_millis() < 5000 {
        context.iteration(false);
    }
}

pub fn run(ui: &Rc<Ui>, list: &str) {
    let files = std::fs::read_to_string(list).unwrap_or_default();
    for file in files.lines() {
        println!("ABRIR {file}");
        let start = Instant::now();
        let doc = match Document::open(Path::new(file), None) {
            Ok(doc) => doc,
            Err(e) => {
                println!("  NO SE ABRE {e:?}");
                continue;
            }
        };
        let opened = start.elapsed().as_millis();
        ui.add_page(doc);
        let Some(page) = ui.page() else { continue };
        settle();
        let sheets = page.doc.borrow().wb().sheets.len();
        for index in 0..sheets.min(12) {
            let start = Instant::now();
            ui.run("sheet.activate", json!({"sheet": index}));
            settle();
            if start.elapsed().as_millis() > 1000 {
                println!("  LENTA la hoja {index}: {} ms", start.elapsed().as_millis());
            }
        }
        let charts = page.grid.chart_sheets(&page.doc.borrow()).list.len();
        for index in 0..charts {
            ui.show_chart(index);
            settle();
            assert!(ui.try_run("edit.clearAll", json!({})).is_err(), "se cambian celdas que no se ven");
        }
        if charts > 0 {
            println!("  GRÁFICOS EN SU HOJA {charts}");
            ui.run("sheet.activate", json!({"sheet": 0}));
        }
        if std::env::var_os("STEM_CHECK_SHEETS").is_some() {
            super::sidebar::check(ui, settle);
        }
        let start = Instant::now();
        let index = page.doc.borrow().sheet_index();
        let result = page.doc.borrow_mut().enter(index, CellRef::new(0, 0), "=1+1", false, false);
        if let Err(e) = result {
            println!("  NO ESCRIBE {e}");
        }
        page.grid.refresh();
        settle();
        ui.run("edit.undo", json!({}));
        println!("  abrir {opened} ms, escribir {} ms, sucio {}", start.elapsed().as_millis(), page.doc.borrow().is_dirty());
        ui.pages.borrow_mut().retain(|p| !Rc::ptr_eq(p, &page));
        ui.tabs.close_page(&page.tab);
        settle();
    }
    println!("FIN");
    std::process::exit(0);
}
