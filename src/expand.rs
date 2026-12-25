//! Turns a macro's replacement template into the text to type.
//!
//! `{date}` is the date as YYYY-MM-DD, `{time}` the time as HHMMSS, and
//! `{date:FORMAT}` takes any strftime format. Anything else is typed as is.

use chrono::format::{Item, StrftimeItems};
use chrono::{DateTime, Local};
use std::fmt::Write;

fn format(now: &DateTime<Local>, fmt: &str) -> Result<String, String> {
    let items: Vec<Item> = StrftimeItems::new(fmt).collect();
    let bad = || format!("\"{fmt}\" is not a date format omamacro understands");
    if items.iter().any(|i| matches!(i, Item::Error)) {
        return Err(bad());
    }
    let mut out = String::new();
    // Some formats, such as %#z, can be read but not written.
    write!(out, "{}", now.format_with_items(items.iter())).map_err(|_| bad())?;
    Ok(out)
}

pub fn render(template: &str, now: &DateTime<Local>) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let tail = &rest[open..];
        if let Some(after) = tail.strip_prefix("{date}") {
            out.push_str(&format(now, "%Y-%m-%d")?);
            rest = after;
        } else if let Some(after) = tail.strip_prefix("{time}") {
            out.push_str(&format(now, "%H%M%S")?);
            rest = after;
        } else if let Some((fmt, after)) = tail
            .strip_prefix("{date:")
            .and_then(|body| body.split_once('}'))
        {
            out.push_str(&format(now, fmt)?);
            rest = after;
        } else {
            out.push('{');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 24, 16, 4, 12).unwrap()
    }

    #[test]
    fn a_format_that_cannot_be_written_is_an_error() {
        assert!(render("{date:%#z}", &at()).is_err());
    }

    #[test]
    fn rdate_format() {
        let text = render("{date:%Y-%m-%d %I%M %p} - ", &at()).unwrap();
        assert_eq!(text, "2026-12-24 0404 PM - ");
    }

    #[test]
    fn rdate_twelve_hour_edges() {
        let fmt = "{date:%Y-%m-%d %I%M %p} - ";
        let day = |h, m| Local.with_ymd_and_hms(2026, 12, 24, h, m, 0).unwrap();
        assert_eq!(render(fmt, &day(22, 5)).unwrap(), "2026-12-24 1005 PM - ");
        assert_eq!(render(fmt, &day(0, 7)).unwrap(), "2026-12-24 1207 AM - ");
        assert_eq!(render(fmt, &day(12, 0)).unwrap(), "2026-12-24 1200 PM - ");
    }

    #[test]
    fn short_forms() {
        assert_eq!(render("{date} {time}", &at()).unwrap(), "2026-12-24 160412");
    }

    #[test]
    fn plain_text_and_stray_braces_pass_through() {
        assert_eq!(
            render("Luke {Comment) {x} {", &at()).unwrap(),
            "Luke {Comment) {x} {"
        );
    }

    #[test]
    fn bad_format_is_an_error_not_a_crash() {
        assert!(render("{date:%Q-%!}", &at()).is_err());
    }
}
