//! Reads the `.ftl` files the core's texts are written in: a text a line, and texts with a form per number:
//!
//! ```text
//! req_sent = Sent to { $a1 }
//! status_downloads = { $a1 ->
//!     [one] { $a1 } download
//!    *[other] { $a1 } downloads
//! }
//! ```

use std::collections::HashMap;

#[derive(Debug, PartialEq, Eq)]
pub enum Text {
    Plain(Box<str>),
    /// The forms in the order of the language's plural rule, picked by argument `by` (from 0).
    Counted {
        by: usize,
        forms: Box<[Box<str>]>,
    },
}

/// The texts of `source`, or the line that can't be read.
pub fn parse(source: &str) -> Result<HashMap<Box<str>, Text>, usize> {
    let mut texts = HashMap::new();
    let mut lines = source.lines().enumerate();
    while let Some((i, line)) = lines.next() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line.split_once(" = ").ok_or(i + 1)?;
        let text = match value.strip_suffix("->") {
            None => Text::Plain(value.into()),
            Some(argument) => {
                let mut forms = Vec::new();
                for (i, line) in lines.by_ref() {
                    if line.trim() == "}" {
                        break;
                    }
                    let (_, form) = line.split_once("] ").ok_or(i + 1)?;
                    forms.push(form.into());
                }
                Text::Counted {
                    by: argument_index(argument.trim_start_matches('{')).ok_or(i + 1)?,
                    forms: forms.into(),
                }
            }
        };
        if texts.insert(key.into(), text).is_some() {
            return Err(i + 1);
        }
    }
    Ok(texts)
}

/// 0 for "$a1".
fn argument_index(name: &str) -> Option<usize> {
    name.trim().strip_prefix("$a")?.parse::<usize>().ok()?.checked_sub(1)
}

/// `pattern` with `{ $a1 }`, `{ $a2 }`, … replaced; what isn't an argument stays as it is.
pub fn fill(pattern: &str, args: &[String]) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut rest = pattern;
    while let Some((before, after)) = rest.split_once('{') {
        out.push_str(before);
        let filled = after
            .split_once('}')
            .and_then(|(name, tail)| Some((args.get(argument_index(name)?)?, tail)));
        if let Some((arg, tail)) = filled {
            out.push_str(arg);
            rest = tail;
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_plain_and_counted_texts() {
        let texts =
            parse("# A note\nhello = Hi { $a1 } = you\n\nn = { $a2 ->\n    [one] one\n   *[other] many\n}\n").unwrap();
        assert_eq!(texts["hello"], Text::Plain("Hi { $a1 } = you".into()));
        let forms: Box<[Box<str>]> = Box::new(["one".into(), "many".into()]);
        assert_eq!(texts["n"], Text::Counted { by: 1, forms });
        assert_eq!(parse("a = 1\nb"), Err(2));
        assert_eq!(parse("a = 1\nb = 2\na = 3"), Err(3), "a text defined twice");
    }

    #[test]
    fn arguments_go_where_the_text_wants_them() {
        let args = ["x".to_owned(), "{ $a1 }".to_owned()];
        assert_eq!(fill("{ $a2 }, then { $a1 }", &args), "{ $a1 }, then x");
        assert_eq!(fill("{ $a3 } {a} {", &args), "{ $a3 } {a} {");
    }
}
