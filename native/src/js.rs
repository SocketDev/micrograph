/// A number as JavaScript's `String(number)` writes it.
pub fn number(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    let magnitude = value.abs();
    if (1e-6..1e21).contains(&magnitude) {
        return format!("{value}");
    }
    let written = format!("{value:e}");
    match written.split_once('e') {
        Some((mantissa, exponent)) if !exponent.starts_with('-') => {
            format!("{mantissa}e+{exponent}")
        }
        _ => written,
    }
}

#[cfg(test)]
mod tests {
    use super::number;

    #[test]
    fn writes_numbers_as_javascript_does() {
        assert_eq!(number(100_000_000.0), "100000000");
        assert_eq!(number(0.5), "0.5");
        assert_eq!(number(1e-7), "1e-7");
        assert_eq!(number(1.5e21), "1.5e+21");
        assert_eq!(number(-3.0), "-3");
        assert_eq!(number(f64::INFINITY), "Infinity");
    }
}
