//! Errores, valores lógicos y listas de días y meses, como los enseña Excel en español. El libro
//! guarda siempre la forma estándar, en inglés.
use crate::i18n;
use gridcraft_core::{CellError, Value};

fn error(e: CellError) -> &'static str {
    match e {
        CellError::Null => "#¡NULO!",
        CellError::Div0 => "#¡DIV/0!",
        CellError::Value => "#¡VALOR!",
        CellError::Ref | CellError::UnavailableWorkbook => "#¡REF!",
        CellError::Name | CellError::UnavailableFunction => "#¿NOMBRE?",
        CellError::Num => "#¡NUM!",
        CellError::NA => "#N/D",
        CellError::GettingData => "#OBTENIENDO_DATOS",
        CellError::Spill => "#¡DESBORDAMIENTO!",
        CellError::Calc => "#¡CALC!",
        CellError::Blocked => "#¡BLOQUEADO!",
        other => other.as_str(),
    }
}

/// El texto de un error o un valor lógico en el idioma de la interfaz; los demás, ninguno.
pub fn value(v: &Value) -> Option<&'static str> {
    if !i18n::is_spanish() {
        return None;
    }
    match v {
        Value::Error(e) => Some(error(*e)),
        Value::Bool(true) => Some("VERDADERO"),
        Value::Bool(false) => Some("FALSO"),
        _ => None,
    }
}

/// Lo mismo, a partir de lo que enseña el motor.
pub fn shown(text: &str) -> &str {
    if !i18n::is_spanish() {
        return text;
    }
    match text {
        "TRUE" => "VERDADERO",
        "FALSE" => "FALSO",
        _ => CellError::ALL.iter().find(|e| e.as_str() == text).map_or(text, |e| error(*e)),
    }
}

/// El valor que se ha tecleado en español, en la forma del motor.
pub fn typed(text: &str) -> Option<&'static str> {
    let upper = text.trim().to_uppercase();
    match upper.as_str() {
        "VERDADERO" => Some("TRUE"),
        "FALSO" => Some("FALSE"),
        _ => CellError::ALL.iter().find(|e| error(**e) == upper).map(|e| e.as_str()),
    }
}

/// Cambia los errores escritos en una fórmula, menos los que están entre comillas.
fn replace(body: &str, pairs: impl Iterator<Item = (&'static str, &'static str)>) -> String {
    let pairs: Vec<_> = pairs.filter(|(from, to)| from != to).collect();
    let (mut out, mut rest, mut quote) = (String::with_capacity(body.len()), body, None);
    while let Some(c) = rest.chars().next() {
        let found = pairs.iter().find(|(from, _)| quote.is_none() && c == '#' && rest.get(..from.len()).is_some_and(|t| t.to_uppercase() == *from));
        if let Some((from, to)) = found {
            out.push_str(to);
            rest = &rest[from.len()..];
            continue;
        }
        if c == '"' || c == '\'' {
            quote = if quote.is_none() { Some(c) } else { quote.filter(|q| *q != c) };
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

pub fn formula_to_spanish(body: &str) -> String {
    replace(body, CellError::ALL.iter().map(|e| (e.as_str(), error(*e))))
}
pub fn formula_from_spanish(body: &str) -> String {
    replace(body, CellError::ALL.iter().map(|e| (error(*e), e.as_str())))
}

/// Las series que sigue el relleno. `capital`: el modelo empieza por mayúscula, y lo que sigue también.
pub fn lists(capital: bool) -> Vec<Vec<String>> {
    if !i18n::is_spanish() {
        return Vec::new();
    }
    [
        "lun mar mié jue vie sáb dom",
        "lunes martes miércoles jueves viernes sábado domingo",
        "ene feb mar abr may jun jul ago sep oct nov dic",
        "enero febrero marzo abril mayo junio julio agosto septiembre octubre noviembre diciembre",
    ]
    .iter()
    .map(|list| {
        let word = |w: &str| if capital { w[..1].to_uppercase() + &w[1..] } else { w.to_string() };
        list.split(' ').map(word).collect()
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_in_formulas_change_language_outside_quotes() {
        let en = "IFERROR(A1,#N/A)&\"#N/A\"&#DIV/0!";
        let es = "IFERROR(A1,#N/D)&\"#N/A\"&#¡DIV/0!";
        assert_eq!(formula_to_spanish(en), es);
        assert_eq!(formula_from_spanish(es), en);
        assert_eq!(typed("#¡valor!"), Some("#VALUE!"));
        assert_eq!(typed("Verdadero"), Some("TRUE"));
        assert_eq!(typed("hola"), None);
    }
}
