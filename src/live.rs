//! La sesión de un libro que se enseña con los resultados de su archivo mientras se calcula aparte.
//! Calcular cientos de miles de fórmulas tarda medio segundo, y casi siempre da lo que ya estaba
//! guardado. Mirar el libro no espera; lo primero que lo cambie, sí: nada se hace sobre un libro a medio calcular.
use gridcraft_calc::Calc;
use gridcraft_engine::{Session, graph::TextWidth};
use gridcraft_model::{Value, Workbook};
use std::{ops::{Deref, DerefMut}, sync::Arc, thread::{self, JoinHandle}};

/// Con menos fórmulas no se nota lo que tarda.
const MANY: usize = 20_000;

pub struct Live {
    session: Session,
    calculating: Option<JoinHandle<(Workbook, Calc)>>,
}

impl From<Session> for Live {
    fn from(session: Session) -> Live {
        Live { session, calculating: None }
    }
}

impl Deref for Live {
    type Target = Session;
    fn deref(&self) -> &Session {
        &self.session
    }
}

impl DerefMut for Live {
    fn deref_mut(&mut self) -> &mut Session {
        self.settle();
        &mut self.session
    }
}

/// El archivo trae el resultado de todas sus fórmulas, y son tantas que merece la pena enseñarlo ya.
pub fn has_results(wb: &Workbook) -> bool {
    let mut count = 0;
    !wb.recalc_on_open
        && wb.sheets.iter().flat_map(|sheet| sheet.cells.iter()).filter(|(_, cell)| cell.formula.is_some()).all(|(_, cell)| {
            count += 1;
            cell.value != Value::Empty
        })
        && count >= MANY
}

impl Live {
    /// Empieza a calcular el libro que se acaba de abrir en `session`.
    pub fn calculating(session: Session) -> Live {
        let calculating = session.active().and_then(|state| {
            let mut wb = Workbook::clone(&state.wb);
            // Como los hilos de GLib, para las fórmulas que dependen de muchas otras.
            thread::Builder::new().name("stem-calculate".into()).stack_size(8 << 20).spawn(move || {
                let mut calc = Calc::new();
                calc.recalc_opened(&mut wb);
                (wb, calc)
            }).ok()
        });
        let mut live = Live { session, calculating };
        if live.calculating.is_none() {
            live.calculate();
        }
        live
    }

    /// Se sigue calculando, y todavía no ha acabado.
    pub fn is_calculating(&self) -> bool {
        self.calculating.as_ref().is_some_and(|c| !c.is_finished())
    }

    /// Espera al cálculo, si lo hay, y pone sus resultados.
    pub fn settle(&mut self) {
        match self.calculating.take().map(JoinHandle::join) {
            None => {}
            Some(Ok((wb, calc))) => self.put(wb, calc),
            Some(Err(_)) => self.calculate(),
        }
    }

    /// Cómo se mide el texto no depende de los resultados.
    pub fn measure_with(&mut self, width: TextWidth) {
        self.session.text_width = Some(width);
    }

    fn calculate(&mut self) {
        let Some(mut wb) = self.session.active().map(|state| Workbook::clone(&state.wb)) else { return };
        let mut calc = Calc::new();
        calc.recalc_opened(&mut wb);
        self.put(wb, calc);
    }

    fn put(&mut self, wb: Workbook, calc: Calc) {
        if let Some(state) = self.session.active_mut() {
            state.wb = Arc::new(wb);
            state.saved = state.wb.clone();
            state.calc = calc;
            state.revision += 1;
        }
    }
}
