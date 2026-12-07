//! Decimal Number spelling for property keys and JSON.stringify.

pub(crate) fn spelling(n: f64) -> String {
    shortest(n, false)
}
pub(crate) fn scientific(n: f64) -> String {
    shortest(n, true)
}
fn shortest(n: f64, scientific: bool) -> String {
    if n == 0.0 {
        return if scientific { "0e+0" } else { "0" }.into();
    }
    if n.is_nan() {
        return "NaN".into();
    }
    if !n.is_finite() {
        return if n < 0.0 { "-Infinity" } else { "Infinity" }.into();
    }
    let s = serde_json::to_string(&n.abs()).expect("finite number");
    let (mantissa, exp) = s
        .split_once('e')
        .map_or((s.as_str(), 0), |(m, e)| (m, e.parse::<i32>().unwrap()));
    let digits = mantissa.replace('.', "");
    let significant = digits.trim_start_matches('0');
    let point = mantissa.find('.').unwrap_or(mantissa.len()) as i32 + exp
        - (digits.len() - significant.len()) as i32;
    let significant = significant.trim_end_matches('0');
    let mut out = if n < 0.0 {
        String::from("-")
    } else {
        String::new()
    };
    if scientific || !(-5..=21).contains(&point) {
        out.push_str(&significant[..1]);
        if significant.len() > 1 {
            out.push('.');
            out.push_str(&significant[1..]);
        }
        out.push_str(&format!("e{:+}", point - 1));
    } else if point <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-point) as usize));
        out.push_str(significant);
    } else if point as usize >= significant.len() {
        out.push_str(significant);
        out.extend(std::iter::repeat_n('0', point as usize - significant.len()));
    } else {
        out.push_str(&significant[..point as usize]);
        out.push('.');
        out.push_str(&significant[point as usize..]);
    }
    out
}

pub(crate) fn json(n: f64) -> String {
    if n.is_finite() {
        spelling(n)
    } else {
        "null".into()
    }
}
