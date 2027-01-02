//! `STEM_CHECK_BOOKS=lista.txt STEM_CHECK_OUT=carpeta stem`: el recorrido entero de cada libro, con la
//! aplicación de verdad. Lo abre, lo pinta, lo guarda sin cambios, vuelve a escribir lo que ya había
//! en algunas celdas, lo edita al azar, deshace y rehace todo, lo guarda editado y lo vuelve a abrir.
//! Cada vez que algo no sale como debía escribe una línea `FALLO`. Quita de la carpeta lo que deja,
//! salvo con `STEM_CHECK_KEEP`. `STEM_CHECK_PDF` exporta el libro entero y dice cómo se reparte. `STEM_CHECK_CHARTS` cambia solo los gráficos, cada cosa en una copia, y
//! `STEM_CHECK_TIDY` solo ordena, quita duplicados y separa textos. `STEM_CHECK_TELL` escribe siempre
//! las ediciones y `STEM_CHECK_STEPS_LOG`, lo que tarda cada una. `STEM_CHECK_SEED` las cambia y
//! `STEM_CHECK_STEPS`, cuántas.
//! `STEM_CHECK_SESSION=minutos` trabaja sin parar con los libros de la lista, varios abiertos a la vez,
//! y dice lo que ocupa la aplicación cada vez que los ha cerrado todos.
use super::{check::settle, ui::{Page, Ui}};
use adw::prelude::*;
use serde_json::{Value as Json, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    rc::Rc,
    time::Instant,
};
use stem::{
    core::{CellRef, CellError, RangeRef, Value},
    document::Document,
    model::{Cell, CfRule, CfValueKind, Color, LineInfo, Sheet, Style, StyleId, Workbook},
};

/// Números al azar que se pueden repetir.
pub(super) struct Dice(u64);

impl Dice {
    pub(super) fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
    pub(super) fn of<'a, T>(&mut self, list: &'a [T]) -> &'a T {
        &list[self.below(list.len())]
    }
}

pub fn run(ui: &Rc<Ui>, list: &str, out: &Path) {
    let files = std::fs::read_to_string(list).unwrap_or_default();
    if std::env::var_os("STEM_CHECK_KILL").is_some() {
        return files.lines().for_each(|file| keep_writing(ui, Path::new(file)));
    }
    if let Some(minutes) = std::env::var("STEM_CHECK_SESSION").ok().and_then(|m| m.parse().ok()) {
        session(ui, &files.lines().map(PathBuf::from).collect::<Vec<_>>(), out, minutes);
        println!("FIN");
        std::process::exit(0);
    }
    for file in files.lines() {
        println!("ABRIR {file}");
        let start = Instant::now();
        match Document::open(Path::new(file), None) {
            Ok(doc) if std::env::var_os("STEM_CHECK_RECOVER").is_some() => recovered(&doc, Path::new(file)),
            Ok(doc) if std::env::var_os("STEM_CHECK_LOOK").is_some() => look(ui, doc, Path::new(file), out),
            Ok(doc) if std::env::var_os("STEM_CHECK_CHARTS").is_some() => charts(doc, Path::new(file), out),
            Ok(doc) if std::env::var_os("STEM_CHECK_TIDY").is_some() => super::check_tidy::run(doc, Path::new(file), out),
            Ok(doc) if std::env::var_os("STEM_CHECK_PAGE").is_some() => page_setup(doc, Path::new(file), out),
            Ok(doc) if std::env::var_os("STEM_CHECK_PDF").is_some() => pdf(doc, Path::new(file), out),
            Ok(doc) if std::env::var_os("STEM_CHECK_OUTLINE").is_some() => outlines(ui, doc, Path::new(file), out),
            Ok(doc) => book(ui, doc, Path::new(file), out),
            Err(e) => println!("  NO SE ABRE {e:?}"),
        }
        println!("  HECHO {} ms", start.elapsed().as_millis());
    }
    println!("FIN");
    std::process::exit(0);
}

/// Una jornada de trabajo: abre los libros de uno en uno y deja tres abiertos, edita el que toca, deshace,
/// rehace, guarda por el camino de siempre, comprueba lo guardado y cierra el más antiguo. Al acabar
/// la lista cierra todo, apunta la memoria y empieza otra vez.
fn session(ui: &Rc<Ui>, files: &[PathBuf], out: &Path, minutes: f64) {
    const OPEN: usize = 3;
    let seed = std::env::var("STEM_CHECK_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1u64);
    let steps = std::env::var("STEM_CHECK_STEPS").ok().and_then(|s| s.parse().ok()).unwrap_or(40);
    let mut dice = Dice(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let (begin, mut edits, mut saves) = (Instant::now(), 0u32, 0u32);
    let over = || begin.elapsed().as_secs_f64() > minutes * 60.0;
    memory("al empezar");
    let mut all: Vec<(String, gtk::glib::WeakRef<super::grid::Grid>, std::rc::Weak<std::cell::RefCell<Document>>, std::sync::Weak<Workbook>)> = Vec::new();
    for lap in 1.. {
        let mut open: Vec<Rc<Page>> = Vec::new();
        for (number, file) in files.iter().enumerate() {
            println!("ABRIR {}", file.display());
            let doc = match Document::open(file, None) {
                Ok(doc) => doc,
                Err(e) => {
                    println!("  NO SE ABRE {e:?}");
                    continue;
                }
            };
            ui.add_page(doc);
            let Some(page) = ui.page() else { return };
            settle();
            // A partir de aquí tiene su propio archivo, y se guarda encima como cualquiera.
            let name = file.file_stem().unwrap_or_default().to_string_lossy();
            let path = out.join(format!("{number}-{name}.xlsx"));
            if let Err(e) = page.doc.borrow_mut().save(&path) {
                println!("  FALLO no se guarda al empezar: {e}");
            }
            all.push((format!("{lap}/{number}"), page.grid.downgrade(), Rc::downgrade(&page.doc), std::sync::Arc::downgrade(page.doc.borrow().wb())));
            open.push(page);
            for _ in 0..steps {
                let page = dice.of(&open).clone();
                ui.tabs.set_selected_page(&page.tab);
                let what = edit(ui, &page, &mut dice);
                edits += 1;
                // Nadie contesta a los avisos, como el de un valor que no se admite, y mientras tanto retienen su libro.
                if let Some(dialog) = ui.window.visible_dialog() {
                    dialog.force_close();
                    settle();
                }
                match dice.below(20) {
                    0..=2 => drop(ui.run("edit.undo", json!({"steps": 1 + dice.below(6)}))),
                    3 => drop(ui.run("edit.redo", json!({"steps": 1 + dice.below(6)}))),
                    4 => page.grid.set_zoom(*dice.of(&[50.0, 100.0, 170.0])),
                    5 => page.grid.scroll_to(CellRef::new(dice.below(5000) as u32, dice.below(80) as u32)),
                    6 => {
                        saves += 1;
                        keep(ui, &page, &what);
                    }
                    _ => {}
                }
                if dice.below(3) == 0 {
                    settle();
                }
            }
            if open.len() > OPEN {
                let page = open.remove(0);
                keep(ui, &page, "antes de cerrar");
                close(ui, &page);
            }
            println!("  HECHO");
            if over() {
                break;
            }
        }
        // Sin ninguna pestaña la ventana se cerraría: queda un libro en blanco, que deja su sitio al siguiente.
        let last = open.len().saturating_sub(1);
        for (i, page) in open.drain(..).enumerate() {
            if i == last {
                ui.new_document();
                settle();
            }
            keep(ui, &page, "antes de cerrar");
            close(ui, &page);
        }
        // El segundo que espera la aplicación para devolver la memoria, y algo más.
        let wait = Instant::now();
        while wait.elapsed().as_millis() < 3000 {
            settle();
        }
        let alive = all.iter().filter(|a| a.1.upgrade().is_some()).count();
        let books = all.iter().filter(|a| a.3.strong_count() > 0).count();
        for a in all.iter().filter(|a| a.1.upgrade().is_some() || a.2.strong_count() > 0 || a.3.strong_count() > 0) {
            println!("  QUEDA {} hoja {} documento {} libro {}", a.0, a.1.upgrade().is_some_and(|g| { println!("   refs {}", g.ref_count()); true }), a.2.strong_count(), a.3.strong_count());
        }
        memory(&format!("vuelta {lap}, {} min, quedan {alive} pestañas y {books} libros cerrados, {edits} ediciones, {saves} guardados", begin.elapsed().as_secs() / 60));
        if over() {
            return;
        }
    }
}

fn close(ui: &Rc<Ui>, page: &Rc<Page>) {
    page.backup.discard();
    ui.pages.borrow_mut().retain(|p| !Rc::ptr_eq(p, page));
    ui.tabs.close_page(&page.tab);
    settle();
}

/// Guarda como al pulsar Ctrl+S, y compara lo guardado. Si fuera a preguntar por lo que se pierde, lo
/// guarda sin preguntar.
fn keep(ui: &Rc<Ui>, page: &Rc<Page>, what: &str) {
    ui.tabs.set_selected_page(&page.tab);
    let Some(path) = page.doc.borrow().path.clone() else { return println!("  FALLO sin archivo") };
    if !page.doc.borrow().losses().is_empty() {
        let _ = page.doc.borrow_mut().save(&path);
    } else if page.doc.borrow().is_dirty() {
        super::files::save(ui);
        let start = Instant::now();
        while page.doc.borrow().is_dirty() && start.elapsed().as_secs() < 60 {
            settle();
        }
        if page.doc.borrow().is_dirty() {
            return println!("  FALLO no se guarda con Ctrl+S tras {what}");
        }
    }
    let wrong = match Document::open(&path, None) {
        Ok(again) => differences(page.doc.borrow().wb(), again.wb(), false),
        Err(e) => vec![format!("no se vuelve a abrir: {e:?}")],
    };
    tell("sesión", &wrong, &[what.to_string()]);
}

/// Lo que está pedido de verdad: lo demás que ocupa el proceso es espacio suelto entre medias.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn in_use() -> usize {
    /// Por orden: arena, ordblks, smblks, hblks, hblkhd, usmblks, fsmblks, uordblks, fordblks y keepcost.
    #[repr(C)]
    struct Info([usize; 10]);
    unsafe extern "C" {
        fn mallinfo2() -> Info;
    }
    // SAFETY: mallinfo2 solo lee las cuentas de glibc, y devuelve esos diez números seguidos.
    let Info(info) = unsafe { mallinfo2() };
    (info[7] + info[4]) >> 20
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn in_use() -> usize {
    0
}

/// Lo que ocupa el proceso, en MB.
fn memory(when: &str) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let of = |key: &str| status.lines().find_map(|l| l.strip_prefix(key)).and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0) / 1024;
    println!("MEMORIA {} MB (en uso {}, máximo {}): {when}", of("VmRSS:"), in_use(), of("VmHWM:"));
}

/// Con `STEM_CHECK_KILL` abre los libros de la lista y no para de escribir en ellos un número cada vez
/// mayor, con las copias de recuperación en marcha, hasta que alguien mate el proceso.
fn keep_writing(ui: &Rc<Ui>, file: &Path) {
    let doc = match Document::open(file, None) {
        Ok(doc) => doc,
        Err(e) => return println!("  NO SE ABRE {e:?}"),
    };
    ui.add_page(doc);
    let Some(page) = ui.page() else { return };
    let name = file.display().to_string();
    let mut count = 0u32;
    let ui = ui.clone();
    gtk::glib::timeout_add_local(std::time::Duration::from_millis(150), move || {
        count += 1;
        let (index, at) = mark(&page.doc.borrow());
        let done = page.doc.borrow_mut().enter(index, at, &count.to_string(), false, true);
        ui.update();
        match done {
            Ok(_) => println!("ESCRITO {count} {name}"),
            Err(e) => println!("  NO SE ESCRIBE {name}: {e}"),
        }
        gtk::glib::ControlFlow::Continue
    });
}

/// Con `STEM_CHECK_PDF` deja el PDF del libro entero y una línea por cada zona: en qué páginas se parte,
/// para compararlo con otro programa.
fn pdf(mut doc: Document, file: &Path, out: &Path) {
    use stem::{engine::cmd::print::{PrintOptions, layouts, printed_workbook}, printing::What};
    super::ui::prepare(&mut doc);
    let options = PrintOptions { all_sheets: true, ..Default::default() };
    let wb = printed_workbook(doc.wb(), &options);
    for l in layouts(&wb, &options) {
        let bands = |list: &[(u32, u32)]| json!(list);
        let name = &wb.sheets[l.sheet].name;
        println!("  ZONA {}", json!({"sheet": name, "area": l.area.a1(), "scale": l.scale, "stretch": l.stretch, "page": [l.page_w, l.page_h], "margins": l.margins, "rows": bands(&l.row_bands), "cols": bands(&l.col_bands), "pages": l.pages.len(), "manual": l.manual_breaks, "fit": l.settings.fit_to}));
    }
    match doc.to_print(What::Workbook).pdf() {
        Ok(made) => std::fs::write(out.join(format!("{}.pdf", file.file_stem().unwrap_or_default().to_string_lossy())), made.bytes).expect("se escribe el PDF"),
        Err(e) => println!("  NO SE IMPRIME {e}"),
    }
}

/// Con `STEM_CHECK_PAGE` prepara la página de cada hoja, guarda y compara. Con `STEM_CHECK_KEEP` deja
/// también el libro guardado sin tocar, para comparar los archivos.
fn page_setup(mut doc: Document, file: &Path, out: &Path) {
    use stem::{model::Orientation, printing::{self, Fit, What}};
    let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let _ = doc.save(&out.join(format!("{name}.igual.xlsx")));
    let original = doc.wb().clone();
    for (i, sheet) in original.sheets.iter().enumerate().take(40) {
        if !super::printing::keeps(&sheet.print, printing::kept_area(&original, i)) {
            println!("  FALLO aceptar sin tocar cambia la hoja {}: {:?}", sheet.name, sheet.print);
        }
        let mut new = sheet.print.clone();
        new.orientation = if new.orientation == Orientation::Landscape { Orientation::Portrait } else { Orientation::Landscape };
        Fit::Columns.apply(&mut new, 100);
        new.title_rows = Some((0, 0));
        let mut texts = printing::header_texts(&new.footer);
        texts[1] += " Stem & 1";
        new.footer = printing::header(&new.footer, &texts);
        if printing::header_texts(&new.footer) != texts {
            println!("  FALLO el pie {texts:?} queda en {:?}", new.footer);
        }
        let Some(mut params) = printing::changes(&sheet.print, &new, false) else { continue };
        params["sheet"] = i.into();
        match doc.run("pageLayout.pageSetup", params) {
            Ok(_) if doc.wb().sheets[i].print == new => {}
            Ok(_) => println!("  FALLO la hoja {} queda en {:?} y no en {new:?}", sheet.name, doc.wb().sheets[i].print),
            Err(e) => println!("  NO SE PUEDE {}: {e}", sheet.name),
        }
    }
    let start = Instant::now();
    let pages = printing::count(doc.wb(), &doc.sheet().print, false);
    println!("  PÁGINAS {pages} en {} ms", start.elapsed().as_millis());
    for what in [What::Sheet, What::Workbook] {
        if let Err(e) = doc.to_print(what).pdf() {
            println!("  FALLO no se imprime: {e}");
        }
    }
    let path = out.join(format!("{name}.pagina.xlsx"));
    let changed = doc.wb().clone();
    if let Err(e) = doc.save(&path) {
        return println!("  FALLO no se guarda: {e}");
    }
    let wrong = match Document::open(&path, None) {
        Ok(again) => differences(&changed, again.wb(), false),
        Err(e) => vec![format!("no se vuelve a abrir: {e:?}")],
    };
    tell("página", &wrong, &[]);
    let steps = doc.state().undo.len();
    let _ = doc.run("edit.undo", json!({"steps": steps}));
    tell("deshacer la página", &differences(&original, doc.wb(), false), &[]);
}

/// Con `STEM_CHECK_OUTLINE` cierra y abre los grupos de cada hoja, pone subtotales donde se puede, los
/// quita, guarda y compara.
fn outlines(ui: &Rc<Ui>, doc: Document, file: &Path, out: &Path) {
    use stem::{engine::outline::{groups_with, max_level, summary_before}, subtotals::{self, Choice, Function}};
    let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    ui.add_page(doc);
    let Some(page) = ui.page() else { return };
    settle();
    let original = page.doc.borrow().wb().clone();
    let (mut closed, mut totals) = (0, 0);
    let save = |what: &str| {
        let wb = page.doc.borrow().wb().clone();
        let path = out.join(format!("{name}.{what}.xlsx"));
        let mut copy = page.doc.borrow_mut();
        let place = copy.path.clone();
        let wrong = match copy.save(&path) {
            Ok(()) => Document::open(&path, None).map_or_else(|e| vec![format!("no se vuelve a abrir: {e:?}")], |again| differences(&wb, again.wb(), false)),
            Err(e) => vec![format!("no se guarda: {e}")],
        };
        copy.path = place;
        tell(what, &wrong, &[]);
        let _ = std::fs::remove_file(&path);
    };
    for i in 0..original.sheets.len().min(12) {
        ui.run("sheet.activate", json!({"sheet": i}));
        let sheet = &original.sheets[i];
        if sheet.is_protected() {
            continue;
        }
        let (was, before) = (page.doc.borrow().wb().clone(), page.doc.borrow().state().undo.len());
        for rows in [true, false] {
            let (lines, key) = if rows { (&sheet.rows, "rows") } else { (&sheet.cols, "cols") };
            for group in groups_with(lines, summary_before(sheet, rows)).iter().take(20) {
                let all = if rows { RangeRef::rows(group.start, group.end) } else { RangeRef::cols(group.start, group.end) };
                for id in ["data.hideDetail", "data.showDetail"] {
                    if let Err(e) = ui.try_run(id, json!({key: all.a1(), "level": group.level})) {
                        println!("  NO SE PUEDE {id} {}: {e}", all.a1());
                    }
                    let doc = page.doc.borrow();
                    let lines = if rows { &doc.sheet().rows } else { &doc.sheet().cols };
                    let hidden = (group.start..=group.end).all(|l| lines.get(&l).is_some_and(|l| l.hidden));
                    if hidden != (id == "data.hideDetail") && group.level == lines[&group.start].outline {
                        println!("  FALLO {id} no hace nada en {} de {}", all.a1(), sheet.name);
                    }
                    closed += 1;
                }
            }
            for level in 1..=max_level(lines) {
                ui.run("data.showLevels", json!({key: level}));
            }
        }
        let steps = page.doc.borrow().state().undo.len() - before;
        // El motor guarda 100 pasos.
        if steps > 0 && before + steps < 100 {
            let _ = page.doc.borrow_mut().run("edit.undo", json!({"steps": steps}));
            tell("deshacer los grupos", &differences(&was, page.doc.borrow().wb(), false), &[]);
            let _ = page.doc.borrow_mut().run("edit.redo", json!({"steps": steps}));
        }
        let _ = page.doc.borrow_mut().session.active_mut().map(|d| d.undo.clear());
        settle();
    }
    if closed > 0 {
        save("grupos");
    }
    for i in 0..original.sheets.len().min(12) {
        ui.run("sheet.activate", json!({"sheet": i}));
        let Some(at) = original.sheets[i].used_range().map(|r| CellRef::new((r.start.row + r.end.row) / 2, r.start.col)) else { continue };
        page.grid.select_cell(at);
        let Some(list) = subtotals::list(&page.doc.borrow()) else { continue };
        let (Some(by), Some(sum)) = (list.columns.iter().find(|c| !c.numbers), list.columns.iter().rfind(|c| c.numbers)) else { continue };
        let choice = Choice { range: list.range, by: by.index, function: Function::ALL[i % 5], columns: vec![sum.index] };
        let before = page.doc.borrow().wb().clone();
        let sorts = subtotals::scattered(&before, &before.sheets[i], choice.range, choice.by);
        let start = Instant::now();
        let steps = page.doc.borrow().state().undo.len();
        let put = page.doc.borrow_mut().put_subtotals(&choice);
        if start.elapsed().as_millis() > 2000 {
            println!("  LENTO {} filas: {} ms", choice.range.height(), start.elapsed().as_millis());
        }
        if let Err(e) = put {
            println!("  NO SE PUEDE en {} {}: {e}", before.sheets[i].name, choice.range.a1());
            tell("rechazar los subtotales", &differences(&before, page.doc.borrow().wb(), false), &[]);
            continue;
        }
        page.grid.refresh();
        settle();
        totals += 1;
        let again = subtotals::list(&page.doc.borrow());
        // Sin ordenar y sin grupos anteriores, al quitarlos queda todo como estaba.
        match again.filter(|l| l.now.is_some()) {
            Some(again) if list.now.is_none() => {
                if let Err(e) = page.doc.borrow_mut().remove_subtotals(again.range) {
                    println!("  FALLO no se quitan: {e}");
                } else if !sorts && again.range.start == choice.range.start {
                    tell("quitar los subtotales", &differences(&before, page.doc.borrow().wb(), false), &[format!("{} {}", before.sheets[i].name, choice.range.a1())]);
                }
                let _ = page.doc.borrow_mut().run("edit.undo", json!({}));
            }
            Some(_) => {}
            None => println!("  FALLO no se reconocen los subtotales de {} {}", before.sheets[i].name, choice.range.a1()),
        }
        if page.doc.borrow().state().undo.len() > steps + 1 {
            println!("  FALLO son varios pasos");
        }
        let _ = page.doc.borrow_mut().run("edit.undo", json!({}));
        tell("deshacer los subtotales", &differences(&before, page.doc.borrow().wb(), false), &[]);
        let _ = page.doc.borrow_mut().run("edit.redo", json!({}));
    }
    if totals > 0 {
        save("subtotales");
    }
    println!("  GRUPOS {closed} SUBTOTALES {totals}");
    ui.pages.borrow_mut().retain(|p| !Rc::ptr_eq(p, &page));
    ui.tabs.close_page(&page.tab);
    settle();
}

/// Una celda vacía, lejos de los datos, en la primera hoja sin proteger.
fn mark(doc: &Document) -> (usize, CellRef) {
    let index = doc.wb().sheets.iter().position(|s| !s.is_protected()).unwrap_or(0);
    (index, CellRef::new(1_048_000, 0))
}

/// Con `STEM_CHECK_RECOVER`, después de matar a la que escribía: recupera el libro y dice hasta qué
/// número llegó y qué más ha cambiado respecto al original.
fn recovered(original: &Document, file: &Path) {
    use stem::recovery;
    let root = recovery::root();
    let mine: Vec<_> = recovery::list(&root).into_iter().filter(|r| r.origin.as_deref() == Some(file)).collect();
    if mine.len() != 1 {
        println!("  FALLO hay {} copias", mine.len());
    }
    for record in mine {
        match recovery::recover(&root, &record.id, None) {
            Ok((doc, copy)) => {
                let (index, at) = mark(original);
                println!("RECUPERADO {:?} {}", doc.wb().sheets[index].value(at).as_f64(), file.display());
                let wrong = differences(original.wb(), doc.wb(), false);
                if !wrong.is_empty() {
                    println!("  CAMBIA {}", wrong.join(" ; "));
                }
                copy.discard();
            }
            Err(e) => println!("  FALLO no se recupera: {e:?}"),
        }
    }
}

/// Con `STEM_CHECK_CHARTS`, lo que Stem deja cambiar en un gráfico, cada cosa en todos los del libro y en
/// una copia aparte. El archivo `igual` es el libro sin cambios: lo demás tiene que seguir como en él.
fn charts(mut doc: Document, file: &Path, out: &Path) {
    const MOST: usize = 40;
    let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let all: Vec<(usize, u32)> = doc.wb().sheets.iter().enumerate().filter(|(_, s)| !s.is_protected()).flat_map(|(i, s)| s.charts.iter().map(move |c| (i, c.id))).take(MOST).collect();
    let steps: [(&str, &str, Json); 14] = [
        ("igual", "", json!({})),
        ("titulo", "chart.set", json!({"title": "Un título nuevo"})),
        ("sin-titulo", "chart.set", json!({"title": ""})),
        ("leyenda", "chart.set", json!({"legend": "bottom"})),
        ("sin-leyenda", "chart.set", json!({"legend": "none"})),
        ("etiquetas", "chart.set", json!({"dataLabels": true})),
        ("sin-etiquetas", "chart.set", json!({"dataLabels": false})),
        ("cuadricula", "chart.set", json!({"gridlines": true})),
        ("sin-cuadricula", "chart.set", json!({"gridlines": false})),
        ("tipo", "chart.changeType", json!({"type": "line"})),
        ("girar", "chart.switchRowColumn", json!({})),
        ("tendencia", "chart.trendline", json!({"on": true, "type": "linear"})),
        ("error", "chart.addElement", json!({"element": "errorBars", "on": true, "type": "percentage", "value": 5.0})),
        ("mover", "object.move", json!({"kind": "chart", "dx": 20.0, "dy": 15.0})),
    ];
    let original = doc.wb().clone();
    println!("  GRAFICOS {} de {}", all.len(), doc.wb().sheets.iter().map(|s| s.charts.len()).sum::<usize>());
    for (what, id, params) in steps {
        let had = doc.state().undo.len();
        let mut refused = BTreeMap::new();
        for (sheet, chart) in all.iter().filter(|_| !id.is_empty()) {
            let _ = doc.run("sheet.activate", json!({"sheet": sheet}));
            let mut params = params.clone();
            params[if id == "object.move" { "id" } else { "chart" }] = (*chart).into();
            if let Err(e) = doc.run(id, params) {
                *refused.entry(e).or_insert(0) += 1;
            }
        }
        for (e, n) in refused {
            println!("  NO SE PUEDE {what} ×{n}: {e}");
        }
        let changed = doc.wb().clone();
        let path = out.join(format!("{name}.{what}.xlsx"));
        if let Err(e) = doc.save(&path) {
            println!("  FALLO {what}: no se guarda: {e}");
            continue;
        }
        let wrong = match Document::open(&path, None) {
            Ok(again) => differences(&changed, again.wb(), false),
            Err(e) => vec![format!("no se vuelve a abrir: {e:?}")],
        };
        tell(&format!("gráficos {what}"), &wrong, &[]);
        let count = doc.state().undo.len().saturating_sub(had);
        if count > 0 {
            let _ = doc.run("edit.undo", json!({"steps": count}));
        }
        tell(&format!("gráficos {what}, deshacer"), &differences(&original, doc.wb(), true), &[]);
    }
}

/// Con `STEM_CHECK_LOOK` solo deja una imagen del principio de la hoja que se ve al abrir cada libro,
/// para compararla con la de otro programa. Un número elige la hoja; `chart`, `shape`, `slicer` y `note`,
/// el primer gráfico del libro, la primera forma, el primer segmentador o la primera nota a la vista.
fn look(ui: &Rc<Ui>, doc: Document, file: &Path, out: &Path) {
    ui.window.set_default_size(1360, 860);
    ui.add_page(doc);
    let Some(page) = ui.page() else { return };
    settle();
    let which = std::env::var("STEM_CHECK_LOOK").unwrap_or_default();
    let sheet = which.parse::<usize>().ok();
    let place = page.doc.borrow().wb().sheets.iter().enumerate().find_map(|(i, s)| {
        let at = match which.as_str() {
            "chart" => s.charts.first()?.anchor.cell,
            "shape" => s.shapes.first()?.anchor.cell,
            "slicer" => s.kept_objects.iter().find(|o| o.slicer.is_some())?.anchor.cell,
            "note" => *s.comments.iter().find(|(_, c)| c.visible && !c.threaded)?.0,
            _ => return None,
        };
        (s.visibility == stem::model::Visibility::Visible).then_some((i, at))
    });
    if let Some(sheet) = sheet.filter(|s| *s > 0 && *s <= page.doc.borrow().wb().sheets.len()) {
        ui.run("sheet.activate", json!({"sheet": sheet - 1}));
    }
    let mut at = CellRef::new(0, 0);
    if let Some((sheet, cell)) = place {
        ui.run("sheet.activate", json!({"sheet": sheet}));
        at = CellRef::new(cell.row.saturating_sub(1), cell.col);
    }
    page.grid.set_zoom(100.0);
    page.grid.select_cell(at);
    page.grid.scroll_to(CellRef::new(at.row + 200, at.col + 60));
    settle();
    // Una celda inmovilizada siempre está a la vista: se busca la primera que se desplaza.
    let (rows, cols) = page.doc.borrow().sheet().freeze.unwrap_or_default();
    page.grid.scroll_to(CellRef::new(at.row.max(rows), at.col.max(cols)));
    for _ in 0..12 {
        settle();
    }
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    println!("  HOJA {}", page.doc.borrow().sheet().name);
    println!("  EN {} {}", at.row, at.col);
    super::check::shoot_widget(&ui.window, &page.grid, &out.join(format!("{name}.png")), 1);
    ui.pages.borrow_mut().retain(|p| !Rc::ptr_eq(p, &page));
    ui.tabs.close_page(&page.tab);
    settle();
}

fn book(ui: &Rc<Ui>, doc: Document, file: &Path, out: &Path) {
    ui.add_page(doc);
    let Some(page) = ui.page() else { return };
    settle();
    let first = page.doc.borrow().sheet_index();
    let sheets = page.doc.borrow().wb().sheets.len();
    for index in (0..sheets.min(8)).chain([first]) {
        let start = Instant::now();
        ui.run("sheet.activate", json!({"sheet": index}));
        settle();
        if start.elapsed().as_millis() > 1500 {
            println!("  LENTA la hoja {index}: {} ms", start.elapsed().as_millis());
        }
    }
    if page.doc.borrow().is_dirty() {
        println!("  FALLO sucio solo con abrirlo y mirarlo");
    }
    let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let macros = file.extension().is_some_and(|e| e.eq_ignore_ascii_case("xlsm") || e.eq_ignore_ascii_case("xltm"));
    let copy = |what: &str| out.join(format!("{name}.{what}.{}", if macros { "xlsm" } else { "xlsx" }));

    let original = page.doc.borrow().wb().clone();
    round(&page, &copy("igual"), "guardado sin cambios");
    let start = Instant::now();
    retype(&page, &original);
    slow(start, "reescribir");

    let seed = std::env::var("STEM_CHECK_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1u64);
    let steps = std::env::var("STEM_CHECK_STEPS").ok().and_then(|s| s.parse().ok()).unwrap_or(25);
    let mix = name.bytes().fold(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let mut dice = Dice(mix | 1);
    let before = page.doc.borrow().wb().clone();
    let had = page.doc.borrow().state().undo.len();
    let mut done = Vec::new();
    // El motor guarda hasta 100 pasos o 128 MB: en los libros grandes olvida los primeros.
    let mut forgotten = false;
    for _ in 0..steps {
        let start = Instant::now();
        let (wb, had, at) = (page.doc.borrow().wb().clone(), page.doc.borrow().state().undo.len(), page.doc.borrow().sheet_index());
        let what = edit(ui, &page, &mut dice);
        forgotten |= page.doc.borrow().state().undo.len() <= had && had > 0 && !std::sync::Arc::ptr_eq(&wb, page.doc.borrow().wb());
        slow(start, &what);
        if std::env::var_os("STEM_CHECK_STEPS_LOG").is_some() {
            println!("  paso {} ms: {what}", start.elapsed().as_millis());
        }
        if what.contains("(no") && !std::sync::Arc::ptr_eq(&wb, page.doc.borrow().wb()) {
            tell("no se hace, pero cambia", &differences(&wb, page.doc.borrow().wb(), true), &[what.clone()]);
        }
        // En una hoja protegida solo se cambian las celdas libres.
        let locked = wb.sheets.get(at).filter(|s| s.is_protected()).is_some();
        if locked && std::env::var_os("STEM_CHECK_TELL").is_some() && !std::sync::Arc::ptr_eq(&wb, page.doc.borrow().wb()) {
            println!("  PROTEGIDA {what}: {}", differences(&wb, page.doc.borrow().wb(), true).join(" ; "));
        }
        done.push(what);
        // Sin tocar lo que había antes: la comparación parte de ahí.
        if dice.below(8) == 0 && page.doc.borrow().state().undo.len() > had {
            ui.run("edit.undo", json!({}));
            if dice.below(2) == 0 {
                ui.run("edit.redo", json!({}));
            }
        }
        if dice.below(5) == 0 {
            settle();
        }
    }
    settle();
    let after = page.doc.borrow().wb().clone();
    let count = page.doc.borrow().state().undo.len().saturating_sub(had);
    ui.run("edit.undo", json!({"steps": count}));
    settle();
    if !forgotten {
        tell("deshacer todo", &differences(&before, page.doc.borrow().wb(), true), &done);
    }
    ui.run("edit.redo", json!({"steps": count}));
    settle();
    tell("rehacer todo", &differences(&after, page.doc.borrow().wb(), true), &done);
    if round(&page, &copy("editado"), "guardado con cambios") || std::env::var_os("STEM_CHECK_TELL").is_some() {
        println!("    ediciones: {}", done.join(" | "));
    }
    ui.pages.borrow_mut().retain(|p| !Rc::ptr_eq(p, &page));
    ui.tabs.close_page(&page.tab);
    settle();
}

fn slow(start: Instant, what: &str) {
    if start.elapsed().as_millis() > 1500 {
        println!("  LENTO {} ms: {}", start.elapsed().as_millis(), short(what));
    }
}

pub(super) fn tell(what: &str, wrong: &[String], done: &[String]) {
    if !wrong.is_empty() {
        println!("  FALLO {what}: {}", wrong.join(" ; "));
        println!("    ediciones: {}", done.join(" | "));
    }
}

/// Guarda, vuelve a abrir y compara. Dice si algo ha cambiado.
fn round(page: &Page, path: &PathBuf, what: &str) -> bool {
    // El libro conserva su sitio: se guarda una copia, como hacen las de recuperación.
    let mut doc = page.doc.borrow_mut();
    let (place, wb) = (doc.path.clone(), doc.wb().clone());
    let losses = doc.losses();
    let start = Instant::now();
    let saved = doc.save(path);
    slow(start, "guardar");
    if let Err(e) = saved {
        println!("  FALLO {what}: no se guarda: {e}");
        return true;
    }
    doc.path = place;
    let start = Instant::now();
    let again = Document::open(path, None);
    slow(start, "reabrir");
    let start = Instant::now();
    let wrong = match again {
        Ok(again) => differences(&wb, again.wb(), false),
        Err(e) => vec![format!("no se vuelve a abrir: {e:?}")],
    };
    slow(start, "comparar (de la prueba)");
    if std::env::var_os("STEM_CHECK_KEEP").is_none() {
        let _ = std::fs::remove_file(path);
    }
    if !wrong.is_empty() {
        println!("  FALLO {what}: {}", wrong.join(" ; "));
        if !losses.is_empty() {
            println!("    avisa de que se pierde: {losses:?}");
        }
    }
    !wrong.is_empty()
}

/// Volver a escribir lo que se lee al editar una celda la deja igual.
fn retype(page: &Page, wb: &Workbook) {
    let mut doc = page.doc.borrow_mut();
    let mut wrong = Vec::new();
    for (index, sheet) in wb.sheets.iter().enumerate().take(6) {
        if sheet.is_protected() {
            continue;
        }
        let _ = doc.run("sheet.activate", json!({"sheet": index}));
        let formulas: Vec<CellRef> = sheet.cells.iter().filter(|(_, c)| c.formula.is_some()).map(|(c, _)| c).collect();
        let others: Vec<CellRef> = sheet.cells.iter().filter(|(_, c)| c.formula.is_none() && c.has_content()).map(|(c, _)| c).take(4000).collect();
        for list in [formulas, others] {
            for cell in list.iter().step_by((list.len() / 12).max(1)).take(12) {
                let text = doc.edit_text(*cell);
                let Some(was) = wb.sheets[index].cell(*cell) else { continue };
                if text.is_empty() {
                    continue;
                }
                let had = doc.state().undo.len();
                if let Err(e) = doc.enter(index, *cell, &text, false, true) {
                    // Parte de una matriz, o un valor que la validación del libro no admite.
                    wrong.push(format!("{}!{} no admite «{}»: {e}", sheet.name, cell.a1(), short(&text)));
                } else if let Some(is) = doc.wb().sheets[index].cell(*cell)
                    && !(like(&was.value, &is.value) && formula(was) == formula(is))
                    // «May 2016» guardado como texto pasa a ser una fecha al corregirlo, como en Excel.
                    && !(matches!(was.value, Value::Text(_)) && matches!(is.value, Value::Number(_) | Value::Bool(_)) && formula(was).is_empty())
                {
                    wrong.push(format!("{}!{} {:?} -> {:?} «{}» {}", sheet.name, cell.a1(), was.value, is.value, short(&text), formula(is)));
                }
                let count = doc.state().undo.len().saturating_sub(had);
                if count > 0 {
                    let _ = doc.run("edit.undo", json!({"steps": count}));
                }
            }
        }
    }
    let _ = doc.run("sheet.activate", json!({"sheet": wb.active_sheet()}));
    if !wrong.is_empty() {
        println!("  FALLO al reescribir ({}): {}", wrong.len(), wrong.iter().take(4).map(|w| short(w)).collect::<Vec<_>>().join(" ; "));
    }
}

fn short(text: &str) -> String {
    text.chars().take(260).collect()
}

fn formula(cell: &Cell) -> String {
    cell.formula.as_ref().map(|f| f.text.to_string()).unwrap_or_default()
}

fn like(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(a), Value::Number(b)) => a == b || (a - b).abs() <= 1e-13 * a.abs().max(b.abs()) || a.is_nan() && b.is_nan(),
        _ => a == b,
    }
}

/// Cambia con la fecha, la hora o el azar, o depende de algo que cambia: no se compara su resultado.
fn volatile(wb: &Workbook) -> bool {
    let words = ["RAND", "NOW(", "TODAY(", "CELL(", "INFO("];
    wb.sheets.iter().any(|s| s.cells.iter().any(|(_, c)| c.formula.as_ref().is_some_and(|f| words.iter().any(|w| f.text.contains(w)))))
}

/// Lo que no es igual en dos libros, lo primero de cada clase. Con `exact` han de ser el mismo; si no,
/// uno viene del archivo del otro y sus estilos pueden tener otros números.
pub(super) fn differences(a: &Workbook, b: &Workbook, exact: bool) -> Vec<String> {
    let mut found: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut hit = |kind: &str, what: String| {
        let entry = found.entry(kind.to_string()).or_insert((0, String::new()));
        entry.0 += 1;
        if entry.0 <= 2 {
            entry.1 += &format!(" [{}]", short(&what));
        }
    };
    let names = |wb: &Workbook| wb.sheets.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
    if names(a) != names(b) {
        hit("hojas", format!("{:?} -> {:?}", names(a), names(b)));
    }
    let any = !exact && volatile(a);
    for (x, y) in a.sheets.iter().zip(&b.sheets) {
        if std::sync::Arc::ptr_eq(x, y) {
            continue;
        }
        let empty = Cell::default();
        let mut seen = 0usize;
        for (at, one) in x.cells.iter() {
            let other = y.cell(at).unwrap_or(&empty);
            seen += usize::from(y.cell(at).is_some());
            compare_cells(a, b, x, y, at, one, other, any, &mut hit);
        }
        if seen != y.cells.len() {
            for (at, other) in y.cells.iter().filter(|(at, _)| x.cell(*at).is_none()) {
                compare_cells(a, b, x, y, at, &empty, other, any, &mut hit);
            }
        }
        for (what, one, other) in [("filas", &x.rows, &y.rows), ("columnas", &x.cols, &y.cols)] {
            for i in one.keys().chain(other.keys().filter(|i| !one.contains_key(i))) {
                let style = |wb, lines: &BTreeMap<u32, LineInfo>| style_of(wb, lines.get(i).and_then(|l| l.style).unwrap_or_default());
                let (l, r) = (style(a, one), style(b, other));
                if l != r {
                    compare_json(&text_of(l), &text_of(r), "", &mut |path, l, r| hit(&format!("formato de {what} {}", kind(path)), format!("{}!{i} {l} -> {r}", x.name)));
                }
            }
        }
        let (left, right) = (rest(a, x, y), rest(b, y, x));
        compare_json(&left, &right, "", &mut |path, l, r| hit(&format!("hoja {}", kind(path)), format!("{}{path}: {l} -> {r}", x.name)));
    }
    let bare = |wb: &Workbook| {
        let mut wb = wb.clone();
        wb.sheets.clear();
        let mut json = serde_json::to_value(&wb).unwrap_or_default();
        if let Some(map) = json.as_object_mut() {
            for skip in ["styles", "active_sheet", "custom_lists"] {
                map.remove(skip);
            }
        }
        json
    };
    compare_json(&bare(a), &bare(b), "", &mut |path, l, r| hit(&format!("libro {}", kind(path)), format!("{path}: {l} -> {r}")));
    found.into_iter().map(|(kind, (n, what))| format!("{kind} ×{n}{what}")).collect()
}

fn style_of(wb: &Workbook, id: StyleId) -> &Style {
    wb.styles.get(id)
}

fn text_of(style: &Style) -> Json {
    serde_json::to_value(style).unwrap_or_default()
}

/// Una ruta sin los números, para juntar los fallos iguales.
fn kind(path: &str) -> String {
    path.split('.').filter(|p| !p.is_empty() && p.parse::<u32>().is_err()).take(4).collect::<Vec<_>>().join(".")
}

#[allow(clippy::too_many_arguments)]
fn compare_cells(a: &Workbook, b: &Workbook, x: &Sheet, y: &Sheet, at: CellRef, one: &Cell, other: &Cell, volatile: bool, hit: &mut impl FnMut(&str, String)) {
    let place = || format!("{}!{}", x.name, at.a1());
    if formula(one) != formula(other) {
        hit("fórmula", format!("{} {} -> {}", place(), formula(one), formula(other)));
    } else if !like(&one.value, &other.value) && !(volatile && one.formula.is_some()) && one.value != Value::Error(CellError::Circ) {
        let kind = if one.formula.is_some() { "resultado" } else { "valor" };
        hit(kind, format!("{} {} {:?} -> {:?}", place(), formula(one), one.value, other.value));
    }
    if a.styles.get(x.style_id(at)) != b.styles.get(y.style_id(at)) {
        let (l, r) = (text_of(a.styles.get(x.style_id(at))), text_of(b.styles.get(y.style_id(at))));
        compare_json(&l, &r, "", &mut |path, l, r| hit(&format!("formato {}", kind(path)), format!("{} {l} -> {r}", place())));
    }
    if one.rich_text().map(|r| r.spans().len()) != other.rich_text().map(|r| r.spans().len()) {
        hit("texto con formato", place());
    }
}

/// Una hoja sin sus celdas ni los estilos de sus filas y columnas, que se comparan aparte.
fn rest(wb: &Workbook, sheet: &Sheet, other: &Sheet) -> Json {
    let mut bare = sheet.clone();
    bare.cells = Default::default();
    // Los colores del tema se guardan en las formas como el color que se ve, y el tamaño de la letra
    // solo si hay letras.
    for shape in &mut bare.shapes {
        for color in [&mut shape.fill, &mut shape.line] {
            if let Some([r, g, b]) = color.resolve(&wb.theme) {
                *color = Color::Rgb(u32::from_be_bytes([0, r, g, b]));
            }
        }
        if shape.text.is_empty() {
            shape.format.font_size = None;
        }
    }
    // Unos iconos sin límites propios tienen los de siempre.
    for format in &mut bare.cond_formats {
        if let CfRule::IconSet { thresholds, .. } = &mut format.rule && thresholds.is_empty() {
            *thresholds = vec![CfValueKind::Percent(0.0), CfValueKind::Percent(33.0), CfValueKind::Percent(67.0)];
        }
    }
    // En un gráfico combinado, una serie sin tipo propio tiene el que le toca por su sitio.
    for chart in &mut bare.charts {
        for (series, kind) in chart.series_kinds().into_iter().enumerate() {
            chart.series[series].kind = Some(kind);
        }
    }
    let mut json = serde_json::to_value(&bare).unwrap_or_default();
    let Some(map) = json.as_object_mut() else { return json };
    for skip in ["cells", "name", "view_active", "view_top_left"] {
        map.remove(skip);
    }
    // Al guardar, los objetos se numeran de nuevo: cuenta cuál es de su hoja, no su número.
    map.insert("stacking".into(), json!(sheet.stacked().iter().map(|o| format!("{o:?}")).collect::<Vec<_>>()));
    let plain = LineInfo::default();
    for (key, lines, others) in [("rows", &sheet.rows, &other.rows), ("cols", &sheet.cols, &other.cols)] {
        // En una hoja que oculta las filas que no dicen nada, una sin alto está oculta aunque no lo diga.
        let unseen = |i: u32| key == "rows" && sheet.row_height(i) == 0.0;
        let list: BTreeMap<String, Json> = lines
            .keys()
            .chain(others.keys())
            .map(|i| {
                let line = lines.get(i).unwrap_or(&plain);
                (i.to_string(), json!({"hidden": line.hidden || unseen(*i), "outline": line.outline, "collapsed": line.collapsed}))
            })
            .collect();
        map.insert(key.into(), json!(list));
    }
    // Los tamaños que se ven: una fila sin alto propio puede traerlo ya medido al volver a abrirla.
    let sizes = |lines: &BTreeMap<u32, LineInfo>, others: &BTreeMap<u32, LineInfo>, size: &dyn Fn(u32) -> f32| lines.keys().chain(others.keys()).map(|i| (i.to_string(), json!(size(*i).round()))).collect::<BTreeMap<_, _>>();
    map.insert("widths".into(), json!(sizes(&sheet.cols, &other.cols, &|c| sheet.col_width(c))));
    map.insert("heights".into(), json!(sizes(&sheet.rows, &other.rows, &|r| sheet.row_height(r))));
    json
}

/// Lo que cambia sin que se note: pistas para elegir letra, números internos y lo que solo era del archivo.
const UNSEEN: [&str; 15] = ["family", "minor", "priority", "view_zooms", "query_table", "chart_sheets", "op", "note_box", "by_rows", "csv_delimiter", "csv_decimal", "csv_encoding", "source", "id", "scheme"];

fn compare_json(a: &Json, b: &Json, path: &str, hit: &mut dyn FnMut(&str, String, String)) {
    match (a, b) {
        (Json::Object(x), Json::Object(y)) => {
            for key in x.keys().chain(y.keys().filter(|k| !x.contains_key(*k))).filter(|k| !UNSEEN.contains(&k.as_str())) {
                compare_json(x.get(key).unwrap_or(&Json::Null), y.get(key).unwrap_or(&Json::Null), &format!("{path}.{key}"), hit);
            }
        }
        (Json::Array(x), Json::Array(y)) if x.len() == y.len() => {
            for (i, (l, r)) in x.iter().zip(y).enumerate() {
                compare_json(l, r, &format!("{path}.{i}"), hit);
            }
        }
        (Json::Number(x), Json::Number(y)) if (x.as_f64().unwrap_or(0.0) - y.as_f64().unwrap_or(1.0)).abs() <= 1e-6 * x.as_f64().unwrap_or(0.0).abs() || path.contains(".anchor.") && (x.as_f64().unwrap_or(0.0) - y.as_f64().unwrap_or(1.0)).abs() < 0.02 => {}
        _ if a == b => {}
        (Json::Array(x), Json::Array(y)) => hit(path, format!("{} elementos {}", x.len(), short(&a.to_string())), format!("{} elementos {}", y.len(), short(&b.to_string()))),
        _ => hit(path, short(&a.to_string()), short(&b.to_string())),
    }
}

/// Una edición cualquiera de las que se hacen con el ratón, los menús o el teclado.
fn edit(ui: &Rc<Ui>, page: &Rc<Page>, dice: &mut Dice) -> String {
    let (used, sheets) = {
        let doc = page.doc.borrow();
        (doc.sheet().used_range().unwrap_or(RangeRef::cell(CellRef::new(5, 5))), doc.wb().sheets.len())
    };
    let row = |dice: &mut Dice| used.start.row + dice.below((used.end.row - used.start.row + 3).min(400) as usize) as u32;
    let col = |dice: &mut Dice| used.start.col + dice.below((used.end.col - used.start.col + 3).min(60) as usize) as u32;
    let start = CellRef::new(row(dice).min(1_048_000), col(dice).min(16_300));
    let end = CellRef::new(start.row + dice.below(5) as u32, start.col + dice.below(3) as u32);
    let range = RangeRef::new(start, end);
    page.grid.clear_object();
    page.doc.borrow_mut().select(&[range], start);
    let run = |id: &str, params: Json| {
        let result = ui.try_run(id, params.clone());
        let no = result.err().map(|e| format!(" (no: {})", e.chars().take(60).collect::<String>()));
        format!("{} {id} {params}{}", range.a1(), no.unwrap_or_default())
    };
    if dice.below(2) == 0 {
        return super::check_mix::edit(ui, page, dice, range, used);
    }
    let color = |dice: &mut Dice| dice.of(&["#c01c28", "#26a269", "#1c71d8"]).to_string();
    match dice.below(44) {
        0..=9 => {
            let text = match dice.below(9) {
                0 => "texto nuevo".to_string(),
                1 => format!("{}", dice.below(100_000)),
                2 => "12.5".into(),
                3 => "2027-03-15".into(),
                4 => format!("={}*2", range.end.offset(1, 1).unwrap_or(start).a1()),
                5 => format!("=SUM({})", RangeRef::new(used.start, CellRef::new(used.start.row + 5, used.start.col)).a1()),
                6 => "10 €".into(),
                7 => String::new(),
                _ => "50%".into(),
            };
            // Por el editor de la celda, como al teclear.
            page.grid.select_cell(start);
            page.grid.start_edit(super::grid::Mode::Enter, true);
            page.grid.buffer().set_text(&text);
            if !page.grid.commit(false) {
                page.grid.cancel();
                return format!("{} escribir {text} (no)", start.a1());
            }
            format!("{} escribir {text}", start.a1())
        }
        10 => run("edit.clearContents", json!({})),
        11 => run("edit.clearAll", json!({})),
        12 => run("edit.clearFormats", json!({})),
        13 => run("home.bold", json!({"on": true})),
        14 => run("home.fillColor", json!({"color": color(dice)})),
        15 => run("home.fontColor", json!({"color": color(dice)})),
        16 => run("home.borders", json!({"preset": "all"})),
        17 => run("home.numberFormat", json!({"code": "#,##0.00"})),
        18 => run("home.fontSize", json!({"size": 14})),
        19 => run("home.insertRows", json!({})),
        20 => run("home.insertColumns", json!({})),
        21 => run("home.deleteRows", json!({})),
        22 => run("home.deleteColumns", json!({})),
        23 => run("home.insertCells", json!({"shift": dice.of(&["down", "right"])})),
        24 => run("home.deleteCells", json!({"shift": dice.of(&["up", "left"])})),
        25 => run("home.mergeCenter", json!({})),
        26 => run("home.unmergeCells", json!({})),
        27 => run("home.hideRows", json!({})),
        28 => run("home.unhideRows", json!({})),
        29 => run("home.autofitColumnWidth", json!({})),
        30 => run("home.columnWidth", json!({"cols": range.a1(), "width": 90})),
        31 => run(dice.of(&["data.sortAscending", "data.sortDescending"]), json!({})),
        32 => run("data.filter", json!({})),
        33 => run("formulas.autoSum", json!({"function": "SUM"})),
        34 => run("review.newNote", json!({"cell": start.a1(), "text": "una nota", "author": "Stem"})),
        35 => run("insert.table", json!({})),
        36 | 37 => {
            let copied = run(dice.of(&["edit.copy", "edit.cut"]), json!({}));
            let to = CellRef::new(row(dice).min(1_048_000), col(dice).min(16_300));
            page.doc.borrow_mut().select(&[RangeRef::cell(to)], to);
            let what = dice.of(&["", "values", "formats"]).to_string();
            let result = if what.is_empty() { ui.try_run("edit.paste", json!({})) } else { ui.try_run("edit.pasteSpecial", json!({"what": what})) };
            format!("{copied} -> pegar {what} {}{}", to.a1(), if result.is_err() { " (no)" } else { "" })
        }
        38 => {
            let target = RangeRef::new(range.start, CellRef::new(range.end.row + 4, range.end.col));
            let result = page.doc.borrow_mut().auto_fill(range, target);
            page.grid.refresh();
            format!("rellenar {} hasta {}{}", range.a1(), target.a1(), if result.is_err() { " (no)" } else { "" })
        }
        39 => {
            let to = CellRef::new(row(dice).min(1_048_000), col(dice).min(16_300));
            page.grid.move_cells(range, to, true);
            format!("mover {} a {}", range.a1(), to.a1())
        }
        40 => run("sheet.move", json!({"sheet": dice.below(sheets), "to": dice.below(sheets), "copy": dice.below(2) == 0})),
        41 => run("sheet.rename", json!({"sheet": dice.below(sheets), "name": format!("Hoja nueva {}", dice.below(1000))})),
        42 => run("insert.recommendedCharts", json!({})),
        _ => run("sheet.activate", json!({"sheet": dice.below(sheets)})),
    }
}
