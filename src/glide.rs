//! El borde de la selección se desliza hasta su nueva celda en vez de aparecer en ella, como el
//! cursor de Leaf. Solo se retrasa el dibujo: la selección, el ratón y el editor ya están allí.
//!
//! Se guarda lo que le falta a cada lado para llegar, no por dónde va. Así, si la hoja se desplaza
//! a la vez, el borde va con ella.

/// Lo que dura, en microsegundos: lo mismo que en Leaf.
const DURATION: i64 = 100_000;
/// Cuánto puede quedar fuera de la vista el principio o el final.
const SLACK: f64 = 48.0;

/// Izquierda, arriba, derecha y abajo.
pub type Edges = [f64; 4];

/// `K` es lo que se señala: la hoja y el rango.
pub struct Glide<K> {
    last: Option<K>,
    target: Edges,
    left: Edges,
    start: i64,
    moving: bool,
}

impl<K> Default for Glide<K> {
    fn default() -> Self {
        Glide { last: None, target: [0.0; 4], left: [0.0; 4], start: 0, moving: false }
    }
}

impl<K: PartialEq> Glide<K> {
    /// Lo que hay que sumar a `target` para dibujarlo en este momento.
    /// `same_place` dice si entre lo señalado antes y lo de ahora se puede ir (la misma hoja).
    pub fn frame(&mut self, key: K, target: Edges, view: Edges, now: i64, animate: bool, same_place: impl Fn(&K, &K) -> bool) -> Edges {
        if self.last.as_ref() != Some(&key) {
            // Sale de donde se ve ahora mismo, aunque todavía no hubiera llegado.
            let offset = self.offset(now);
            let from: Edges = std::array::from_fn(|i| self.target[i] + offset[i]);
            let go = self.last.as_ref().is_some_and(|last| same_place(last, &key)) && seen(from, view) && seen(target, view);
            // El final de una columna entera está lejísimos: no se sale de más allá de una vista.
            let limit = [view[2] - view[0], view[3] - view[1]];
            self.left = if go { std::array::from_fn(|i| (from[i] - target[i]).clamp(-limit[i % 2], limit[i % 2])) } else { [0.0; 4] };
            self.start = now;
            self.last = Some(key);
        }
        self.target = target;
        if !animate {
            self.left = [0.0; 4];
        }
        self.moving = self.left != [0.0; 4] && now - self.start < DURATION;
        self.offset(now)
    }

    /// No se dibuja: la próxima vez aparecerá en su sitio.
    pub fn hide(&mut self) {
        *self = Self::default();
    }

    pub fn is_moving(&self) -> bool {
        self.moving
    }

    fn offset(&self, now: i64) -> Edges {
        let left = 1.0 - ((now - self.start) as f64 / DURATION as f64).clamp(0.0, 1.0);
        self.left.map(|edge| edge * left.powi(3))
    }
}

fn seen(r: Edges, view: Edges) -> bool {
    r[0] < view[2] + SLACK && r[2] > view[0] - SLACK && r[1] < view[3] + SLACK && r[3] > view[1] - SLACK
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: Edges = [0.0, 0.0, 1000.0, 600.0];

    fn at(x: f64) -> Edges {
        [x, 0.0, x + 64.0, 20.0]
    }
    /// Dónde se dibuja la celda `x` de la hoja `sheet` en el instante `now`.
    fn draw(g: &mut Glide<(u32, i64)>, sheet: u32, x: f64, now: i64, animate: bool) -> f64 {
        x + g.frame((sheet, x as i64), at(x), VIEW, now, animate, |a, b| a.0 == b.0)[0]
    }

    #[test]
    fn a_held_arrow_moves_without_stopping_and_arrives() {
        let mut g = Glide::default();
        assert_eq!(draw(&mut g, 1, 0.0, 0, true), 0.0);
        let (mut last, mut x) = (0.0, 0.0);
        // Una pulsación cada dos fotogramas: en todos se tiene que mover.
        for frame in 1..20 {
            if frame % 2 == 1 {
                x += 64.0;
            }
            let now = draw(&mut g, 1, x, frame * 16_000, true);
            assert!(frame == 1 || now > last, "se para en el fotograma {frame}");
            assert!(now <= x);
            last = now;
        }
        assert!(g.is_moving());
        assert_eq!(draw(&mut g, 1, x, 500_000, true), x);
        assert!(!g.is_moving());
    }

    #[test]
    fn it_follows_its_cell_when_the_sheet_scrolls() {
        let mut g = Glide::default();
        let same = |_: &i32, _: &i32| true;
        g.frame(1, at(0.0), VIEW, 0, true, same);
        g.frame(2, at(64.0), VIEW, 0, true, same);
        let before = g.frame(2, at(64.0), VIEW, 40_000, true, same);
        // La misma celda, en otro sitio de la pantalla: lo que falta no cambia.
        assert_eq!(g.frame(2, at(300.0), VIEW, 40_000, true, same), before);
    }

    #[test]
    fn it_jumps_between_sheets_without_animations_and_from_out_of_sight() {
        let mut g = Glide::default();
        draw(&mut g, 1, 0.0, 0, true);
        assert_eq!(draw(&mut g, 2, 64.0, 0, true), 64.0);
        assert_eq!(draw(&mut g, 2, 128.0, 0, false), 128.0);
        draw(&mut g, 2, 5000.0, 0, true);
        assert_eq!(draw(&mut g, 2, 0.0, 0, true), 0.0);
        assert!(!g.is_moving());
        g.hide();
        assert_eq!(draw(&mut g, 2, 64.0, 0, true), 64.0);
    }
}
