//! El texto que llega de otra aplicación, leído como si se escribiera: `1.234,50`, `12,5 €` y
//! `05/01/2027` según la región, y las fórmulas con sus nombres en el idioma de la aplicación.

/// Las celdas de un texto separado por tabuladores, cada una con sus comillas si las lleva.
pub struct Cells<'a> {
    pub rows: Vec<Vec<&'a str>>,
}

impl<'a> Cells<'a> {
    pub fn read(text: &'a str) -> Self {
        let (mut rows, mut row, mut rest) = (Vec::new(), Vec::new(), text);
        loop {
            let end = quoted(rest).unwrap_or_else(|| rest.find(['\t', '\n', '\r']).unwrap_or(rest.len()));
            let (field, after) = rest.split_at(end);
            row.push(field);
            if let Some(next) = after.strip_prefix('\t') {
                rest = next;
                continue;
            }
            rows.push(std::mem::take(&mut row));
            rest = after.strip_prefix("\r\n").or_else(|| after.strip_prefix(['\n', '\r'])).unwrap_or(after);
            if rest.is_empty() {
                return Cells { rows };
            }
        }
    }

    /// El mismo texto con las celdas cambiadas. Lo que va entre comillas se queda como está.
    pub fn rewrite(&self, mut change: impl FnMut(usize, usize, &str) -> Option<String>) -> String {
        let mut out = String::new();
        for (r, row) in self.rows.iter().enumerate() {
            for (c, field) in row.iter().enumerate() {
                if c > 0 {
                    out.push('\t');
                }
                match change(r, c, field).filter(|_| !field.is_empty() && !field.starts_with('"')) {
                    Some(new) => out.push_str(&new),
                    None => out.push_str(field),
                }
            }
            out.push('\n');
        }
        out
    }
}

/// Dónde acaba una celda entre comillas, si al cerrarlas acaba la celda.
fn quoted(text: &str) -> Option<usize> {
    let mut at = text.strip_prefix('"').map(|_| 1)?;
    loop {
        at += text[at..].find('"')? + 1;
        match text[at..].chars().next() {
            Some('"') => at += 1,
            None | Some('\t' | '\n' | '\r') => return Some(at),
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unquoted_cells_change() {
        let text = "a\t1,5\r\n\"1,5\n\"\"x\"\t\"\"\n\"b\" c\t\n";
        let cells = Cells::read(text);
        assert_eq!(cells.rows, [vec!["a", "1,5"], vec!["\"1,5\n\"\"x\"", "\"\""], vec!["\"b\" c", ""]]);
        assert_eq!(cells.rewrite(|_, _, f| (f == "1,5").then(|| "1.5".into())), "a\t1.5\n\"1,5\n\"\"x\"\t\"\"\n\"b\" c\t\n");
    }
}
