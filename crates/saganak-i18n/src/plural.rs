//! Which plural form a number takes, by the `Plural-Forms` header every PO file has.

#[derive(Debug)]
enum Expr {
    N,
    Number(u64),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
}

#[derive(Debug)]
pub struct Rule {
    forms: usize,
    expr: Expr,
}

/// The binary operators, the loosest first; longer ones come before their own beginnings.
const LEVELS: [&[&str]; 5] = [&["||"], &["&&"], &["==", "!="], &["<=", ">=", "<", ">"], &["%"]];
const MAX_LENGTH: usize = 1000;

impl Rule {
    /// Reads "nplurals=2; plural=(n != 1);".
    pub fn parse(header: &str) -> Option<Self> {
        if header.len() > MAX_LENGTH {
            return None;
        }
        let compact: String = header.chars().filter(|c| !c.is_whitespace()).collect();
        let (forms, plural) = compact.strip_prefix("nplurals=")?.split_once(";plural=")?;
        let mut rest = plural.trim_end_matches(';');
        let expr = condition(&mut rest)?;
        let forms = forms.parse().ok().filter(|f| *f > 0)?;
        rest.is_empty().then_some(Self { forms, expr })
    }

    pub const fn forms(&self) -> usize {
        self.forms
    }

    /// The index of the form for `n`; the last one when the rule points outside.
    pub fn form(&self, n: u64) -> usize {
        usize::try_from(value(&self.expr, n)).map_or(self.forms - 1, |i| i.min(self.forms - 1))
    }
}

fn eat(rest: &mut &str, token: &str) -> bool {
    rest.strip_prefix(token).map(|r| *rest = r).is_some()
}

fn condition(rest: &mut &str) -> Option<Expr> {
    let test = binary(rest, 0)?;
    if !eat(rest, "?") {
        return Some(test);
    }
    let yes = condition(rest)?;
    if !eat(rest, ":") {
        return None;
    }
    let no = condition(rest)?;
    Some(Expr::If(Box::new(test), Box::new(yes), Box::new(no)))
}

fn binary(rest: &mut &str, level: usize) -> Option<Expr> {
    let Some(operators) = LEVELS.get(level) else {
        return atom(rest);
    };
    let mut left = binary(rest, level + 1)?;
    while let Some(op) = operators.iter().find(|op| eat(rest, op)) {
        let right = binary(rest, level + 1)?;
        left = Expr::Binary(op, Box::new(left), Box::new(right));
    }
    Some(left)
}

fn atom(rest: &mut &str) -> Option<Expr> {
    if eat(rest, "n") {
        return Some(Expr::N);
    }
    if eat(rest, "(") {
        let inner = condition(rest)?;
        return eat(rest, ")").then_some(inner);
    }
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let (number, after) = rest.split_at(digits);
    *rest = after;
    number.parse().ok().map(Expr::Number)
}

fn value(expr: &Expr, n: u64) -> u64 {
    match expr {
        Expr::N => n,
        Expr::Number(v) => *v,
        Expr::If(test, yes, no) => value(if value(test, n) == 0 { no } else { yes }, n),
        Expr::Binary(op, a, b) => {
            let (a, b) = (value(a, n), value(b, n));
            match *op {
                "||" => u64::from(a != 0 || b != 0),
                "&&" => u64::from(a != 0 && b != 0),
                "==" => u64::from(a == b),
                "!=" => u64::from(a != b),
                "<=" => u64::from(a <= b),
                ">=" => u64::from(a >= b),
                "<" => u64::from(a < b),
                ">" => u64::from(a > b),
                _ => a.checked_rem(b).unwrap_or(0),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::languages::{LANGUAGES, find};

    fn forms(code: &str, numbers: &[u64]) -> Vec<usize> {
        let rule = Rule::parse(find(code).unwrap().plural_forms).unwrap();
        numbers.iter().map(|n| rule.form(*n)).collect()
    }

    #[test]
    fn numbers_take_their_language_s_form() {
        assert_eq!(forms("en", &[0, 1, 2, 21]), [1, 0, 1, 1]);
        assert_eq!(forms("fr", &[0, 1, 2]), [0, 0, 1]);
        assert_eq!(forms("ja", &[0, 1, 2]), [0, 0, 0]);
        assert_eq!(forms("ru", &[1, 2, 5, 11, 21, 111]), [0, 1, 2, 2, 0, 2]);
        assert_eq!(forms("pl", &[1, 2, 5, 21, 22]), [0, 1, 2, 2, 1]);
        assert_eq!(forms("cs", &[1, 2, 5]), [0, 1, 2]);
        assert_eq!(forms("lt", &[1, 2, 10, 11, 21]), [0, 1, 2, 2, 0]);
        assert_eq!(forms("ar", &[0, 1, 2, 3, 11, 100]), [0, 1, 2, 3, 4, 5]);
        assert_eq!(forms("cy", &[0, 1, 2, 3, 6, 7]), [0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn every_language_uses_all_its_forms() {
        for l in LANGUAGES {
            let rule = Rule::parse(l.plural_forms).unwrap_or_else(|| panic!("{}", l.code));
            let mut used: Vec<usize> = (0..=1000).map(|n| rule.form(n)).collect();
            used.sort_unstable();
            used.dedup();
            assert_eq!(used, (0..rule.forms()).collect::<Vec<_>>(), "{}", l.code);
        }
    }

    #[test]
    fn broken_rules_are_refused() {
        for header in [
            "",
            "nplurals=2; plural=",
            "nplurals=0; plural=0;",
            "nplurals=2; plural=(n != 1;",
            "nplurals=2; plural=n ? 1;",
            "nplurals=2; plural=n + system(1);",
        ] {
            assert!(Rule::parse(header).is_none(), "{header}");
        }
        assert_eq!(Rule::parse("nplurals=2; plural=n;").unwrap().form(9), 1);
        assert_eq!(Rule::parse("nplurals=2; plural=n%0;").unwrap().form(9), 0);
    }
}
