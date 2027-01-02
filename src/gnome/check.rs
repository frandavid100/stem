//! `STEM_CHECK=lista.txt stem`: abre cada libro de la lista, pinta todas sus hojas, escribe en una
//! celda, lo deshace y cierra. Para encontrar cierres y lentitud con archivos reales.
//! Con `STEM_CHECK_SHEETS=1` prueba además el menú de las hojas; GTK no debe quejarse de ningún
//! `GtkListBoxRow`.
//! `STEM_CHECK_PICTURES=carpeta STEM_CHECK_BOOK=libro stem` hace las capturas para una tienda.
//!
//! `STEM_CHECK_PACKAGE=carpeta stem` comprueba el paquete ya montado, lejos de donde se compiló:
//! que encuentra lo suyo y que guarda, exporta y recupera. Deja allí una imagen de la ventana.
use super::ui::Ui;
use adw::prelude::*;
use gtk::glib;
use serde_json::json;
use std::{path::Path, rc::Rc, time::Instant};
use stem::{core::CellRef, document::Document, recovery};

pub fn settle() {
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

fn shoot(ui: &Ui, path: &Path, scale: u16) -> Option<()> {
    shoot_widget(&ui.window, &ui.window, path, scale)
}

pub fn shoot_widget(window: &adw::ApplicationWindow, widget: &impl IsA<gtk::Widget>, path: &Path, scale: u16) -> Option<()> {
    let (w, h) = (widget.width(), widget.height());
    let snapshot = gtk::Snapshot::new();
    snapshot.scale(scale.into(), scale.into());
    gtk::WidgetPaintable::new(Some(widget)).snapshot(&snapshot, w.into(), h.into());
    let texture = window.renderer()?.render_texture(snapshot.to_node()?, None);
    texture.save_to_png(path).ok()
}

/// Las capturas de la ficha de una tienda, al doble de tamaño, con el libro de `STEM_CHECK_BOOK`:
/// el del huerto, el mismo que enseña la web. La ventana, maximizada: sin marco ni esquinas redondeadas.
pub fn pictures(ui: &Rc<Ui>, folder: &Path) {
    let book = std::env::var_os("STEM_CHECK_BOOK").expect("falta STEM_CHECK_BOOK");
    ui.add_page(Document::open(Path::new(&book), None).unwrap());
    ui.window.maximize();
    ui.window.present();
    let wait = || {
        let start = Instant::now();
        while start.elapsed().as_millis() < 1500 {
            settle();
        }
    };
    wait();
    println!("ventana de {} x {}", ui.window.width(), ui.window.height());
    let grid = ui.page().unwrap().grid.clone();
    // Así cabe el gráfico entero.
    grid.set_zoom(106.0);
    grid.select_cell(CellRef::parse("F6").unwrap());
    wait();
    shoot(ui, &folder.join("main.png"), 2).unwrap();
    grid.set_zoom(130.0);
    grid.select_cell(CellRef::parse("F12").unwrap());
    grid.start_edit(super::grid::Mode::Enter, true);
    let (name, separator) = if stem::i18n::is_spanish() { ("SUMA", ";") } else { ("SUM", ",") };
    for letter in format!("={name}(C6:C11{separator}E6:E11").chars() {
        grid.buffer().insert_at_cursor(&letter.to_string());
        settle();
    }
    wait();
    shoot(ui, &folder.join("formula.png"), 2).unwrap();
    grid.cancel();
    ui.run("sheet.activate", json!({"sheet": 1}));
    grid.set_zoom(130.0);
    grid.select_cell(CellRef::parse("D8").unwrap());
    wait();
    shoot(ui, &folder.join("sheets.png"), 2).unwrap();
    // Una versión anterior del mismo libro, para compararla.
    let (old, title) = if stem::i18n::is_spanish() { ("Copia de julio.xlsx", "El huerto") } else { ("July copy.xlsx", "Our garden") };
    let old = folder.join(old);
    let mut version = Document::open(Path::new(&book), None).unwrap();
    for (cell, input) in [("B2", title), ("E6", "16"), ("D7", "10"), ("E8", "9")] {
        version.run("cell.set", json!({"cell": cell, "input": input})).unwrap();
    }
    version.save(&old).unwrap();
    ui.run("sheet.activate", json!({"sheet": 0}));
    grid.set_zoom(106.0);
    grid.select_cell(CellRef::parse("E6").unwrap());
    let version = Document::read_version(&old, None).unwrap();
    ui.page().unwrap().doc.borrow_mut().compare_with(old.file_name().unwrap().to_string_lossy().into_owned(), version);
    ui.fill_sidebar();
    ui.sidebar.get().unwrap().panel.show(posy_ui::sidebar::View::Review);
    wait();
    shoot(ui, &folder.join("compare.png"), 2).unwrap();
    println!("CAPTURAS_BIEN");
    std::process::exit(0);
}

/// Con «Reducir movimiento», la selección salta a su celda. El ajuste es de GTK 4.22.
fn motion(ui: &Ui) {
    let Some(page) = ui.page() else { return };
    let glides = |cell| {
        page.grid.select_cell(CellRef::parse(cell).unwrap());
        let start = Instant::now();
        let mut seen = false;
        while start.elapsed().as_millis() < 300 {
            glib::MainContext::default().iteration(false);
            seen |= page.grid.is_gliding();
        }
        seen
    };
    println!("la selección se desliza: {}", glides("B3"));
    let name = "gtk-interface-reduced-motion";
    let settings = page.grid.settings();
    let Some(property) = settings.find_property(name) else { return };
    let before = settings.property_value(name);
    let values = glib::EnumClass::with_type(property.value_type()).unwrap();
    settings.set_property_from_value(name, &values.to_value_by_nick("reduce").unwrap());
    assert!(!glides("A4"), "la selección se mueve aunque se pida menos movimiento");
    settings.set_property_from_value(name, &before);
    println!("con menos movimiento, salta");
}

/// El menú del clic derecho en una celda enseña todas sus opciones. Se abre arriba del todo, para que
/// quepa entero en la pantalla de los Mac de GitHub, que es pequeña: si no cabe, GTK lo recorta.
fn cell_menu(ui: &Rc<Ui>) {
    let Some(page) = ui.page() else { return };
    ui.context_menu(120.0, 10.0);
    let start = Instant::now();
    while start.elapsed().as_millis() < 600 {
        settle();
    }
    let menu = std::iter::successors(page.grid.first_child(), |w| w.next_sibling()).filter_map(|w| w.downcast::<gtk::PopoverMenu>().ok()).last().expect("el menú se abre");
    let (_, needs, ..) = menu.measure(gtk::Orientation::Vertical, -1);
    println!("el menú de la celda mide {} de {needs}", menu.height());
    assert!(menu.height() >= needs, "el menú de la celda no enseña su última opción");
    menu.popdown();
    settle();
}

/// Lo que cambia de un sistema a otro: el papel, los diccionarios y «Preparar página».
fn what_the_system_says(ui: &Rc<Ui>, folder: &Path) {
    let region = stem::i18n::region_tag();
    let paper = stem::printing::usual_paper();
    println!("papel {paper}, en pulgadas {}, región {region}", stem::printing::in_inches());
    assert_eq!(Document::blank("Papel.xlsx".into()).sheet().print.paper, paper, "un libro nuevo no lleva el papel de la región");
    let start = Instant::now();
    for (good, bad, wrong) in [
        ("The quarterly report shows our income and expenses", "Every customer recieved the invoice", "recieved"),
        ("El informe trimestral recoge los ingresos y los gastos", "Cada cliente ha rezibido la factura", "rezibido"),
    ] {
        let mut doc = Document::blank("Palabras.xlsx".into());
        doc.run("cell.set", json!({"cell": "A1", "input": good})).unwrap();
        doc.run("cell.set", json!({"cell": "A2", "input": bad})).unwrap();
        let found = stem::spelling::Checker::default().check(doc.wb(), &Default::default(), true);
        let seen = |cell| stem::spelling::mistakes_in(doc.wb(), &found, 0, CellRef::parse(cell).unwrap());
        assert_eq!((seen("A1"), seen("A2")), (vec![], vec![wrong.to_string()]), "la ortografía no da con la falta");
    }
    println!("ortografía en los dos idiomas, {} ms", start.elapsed().as_millis());
    super::printing::page_setup(ui);
    let start = Instant::now();
    while start.elapsed().as_millis() < 1000 {
        settle();
    }
    shoot(ui, &folder.join("preparar.png"), 1);
    let dialog = ui.window.visible_dialog().expect("se abre «Preparar página»");
    dialog.force_close();
    settle();
}

/// Un fallo corta el programa: quien lo llama espera ver `PAQUETE_BIEN`.
pub fn package(ui: &Rc<Ui>, folder: &Path) {
    let display = gtk::gdk::Display::default().expect("hay pantalla");
    let icons = gtk::IconTheme::for_display(&display);
    for name in [super::APP_ID, "stem-borders-symbolic", "posy-chart-symbolic", "open-menu-symbolic", "document-open-symbolic"] {
        assert!(icons.has_icon(name), "falta el icono {name}");
    }
    let icon = icons.lookup_icon(super::APP_ID, &[], 128, 1, gtk::TextDirection::Ltr, gtk::IconLookupFlags::empty());
    println!("icono {:?}", icon.file().and_then(|f| f.path()));
    println!("español {}, región {}, idiomas {:?}", stem::i18n::is_spanish(), stem::i18n::region_tag(), glib::language_names());
    println!("preferencias {:?}, recuperación {:?}, plantillas {:?}", glib::user_config_dir(), recovery::root(), posy_ui::start::templates_folder());
    println!("GTK {}.{}, dibuja {:?}", gtk::major_version(), gtk::minor_version(), ui.window.renderer().map(|r| r.type_()));
    for font in ["Calibri", "Aptos Narrow", "Arial", "Times New Roman", "No existe"] {
        println!("letra {font}: {}", super::grid::shown_family(font));
    }
    // La letra de Excel desde 2023. Con Segoe UI, más ancha, los números no caben en sus columnas.
    assert!(!cfg!(windows) || &*super::grid::shown_family("Aptos Narrow") != "Segoe UI", "Aptos Narrow se ve con una letra más ancha");

    let path = folder.join("Cuentas del año 2027 – ñandú.xlsx");
    let mut doc = Document::blank("Cuentas.xlsx".into());
    let cells = [("A1", "Concepto"), ("B1", "Importe"), ("A2", "Alquiler"), ("B2", "650"), ("A3", "Año nuevo – ñ €"), ("B3", "24"), ("A4", "Total"), ("B4", "=SUM(B2:B3)")];
    for (cell, input) in cells {
        doc.run("cell.set", json!({"cell": cell, "input": input})).unwrap();
    }
    doc.save(&path).unwrap();
    let mut doc = Document::open(&path, None).unwrap();
    doc.run("cell.set", json!({"cell": "B3", "input": "100"})).unwrap();
    doc.save(&path).unwrap();
    let mut doc = Document::open(&path, None).unwrap();
    assert_eq!(doc.sheet().value(CellRef::parse("B4").unwrap()).as_f64(), Some(750.0));
    let pdf = folder.join("Año.pdf");
    let made = doc.to_print(stem::printing::What::Workbook).pdf().unwrap();
    stem::document::write_pdf(&pdf, &made.bytes).unwrap();
    assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF-"));
    println!("guarda, vuelve a abrir y exporta");

    let root = recovery::root();
    let copy = recovery::Copy::new(&root).unwrap();
    copy.write(doc.wb(), doc.title(), Some(&path), None, &[]).unwrap();
    drop(copy);
    let found = recovery::list(&root).into_iter().find(|r| r.origin.as_deref() == Some(&path)).expect("la copia se ofrece");
    let (_, copy) = recovery::recover(&root, &found.id, None).unwrap();
    copy.discard();
    assert!(recovery::list(&root).iter().all(|r| r.id != found.id));
    super::recent::set("check", "ñ");
    assert_eq!(super::recent::setting("check"), "ñ");
    super::recent::remember(&path);
    println!("recupera y recuerda");

    ui.add_page(doc);
    ui.window.present();
    settle();
    settle();
    let shot = |name: &str| shoot(ui, &folder.join(name), 1);
    // Sin tarjeta gráfica, el primer dibujo puede tardar varios segundos.
    let start = Instant::now();
    while shot("ventana.png").is_none() {
        assert!(start.elapsed().as_secs() < 20, "la ventana no se pinta");
        settle();
    }
    if let Some(page) = ui.page() {
        page.grid.select_cell(CellRef::parse("A2").unwrap());
        settle();
        settle();
        shot("ventana-A2.png");
    }
    motion(ui);
    cell_menu(ui);
    what_the_system_says(ui, folder);
    // Para saber qué ha llegado de cada tecla que se prueba.
    let keys = gtk::EventControllerKey::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
    keys.connect_key_pressed(|_, key, code, state| {
        println!("tecla {:?} {code} {state:?}", key.name());
        glib::Propagation::Proceed
    });
    ui.window.add_controller(keys);
    println!("PAQUETE_BIEN");
    // Quien lo prueba puede querer mirar la ventana y teclear en ella.
    if std::env::var_os("STEM_CHECK_STAY").is_none() {
        std::process::exit(0);
    }
}
