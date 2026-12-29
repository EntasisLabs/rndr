//! What a design says to show: `{coins}`, `60 - {seconds}` and `{health} < 0.3 and {boss}`.

use std::fmt;

/// A number or words.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Worth {
    Number(f32),
    Words(String),
}

impl Worth {
    /// As a number, if it is one.
    pub fn number(&self) -> Option<f32> {
        match self {
            Self::Number(number) => Some(*number),
            Self::Words(words) => words.trim().parse().ok().filter(|n: &f32| n.is_finite()),
        }
    }

    /// Whether it says yes: there are words, or a number other than 0.
    pub fn is_yes(&self) -> bool {
        match (self.number(), self) {
            (Some(number), _) => number != 0.0,
            (None, Self::Words(words)) => !matches!(words.as_str(), "" | "no" | "false"),
            (None, Self::Number(_)) => false,
        }
    }
}

impl fmt::Display for Worth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Words(words) => f.write_str(words),
            // Large ones that are never quite whole would only flicker.
            Self::Number(n) if n.abs() >= 10.0 || (n - n.round()).abs() < 0.05 => {
                write!(f, "{}", n.round() as i64)
            }
            Self::Number(number) => write!(f, "{number:.1}"),
        }
    }
}

impl From<bool> for Worth {
    fn from(yes: bool) -> Self {
        Self::Number(f32::from(u8::from(yes)))
    }
}

/// Something to work out.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Sum {
    Is(Worth),
    /// What the game says that is.
    Name(String),
    Not(Box<Sum>),
    Both(Way, Box<[Sum; 2]>),
}

/// What to do with two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    Or,
    And,
    Less,
    More,
    AtMost,
    AtLeast,
    Is,
    IsNot,
    Plus,
    Minus,
    Times,
    By,
}

/// Those that are done last come first.
const WAYS: [&[(&str, Way)]; 5] = [
    &[("or", Way::Or)],
    &[("and", Way::And)],
    &[
        ("<=", Way::AtMost),
        (">=", Way::AtLeast),
        ("!=", Way::IsNot),
        ("==", Way::Is),
        ("<", Way::Less),
        (">", Way::More),
        ("=", Way::Is),
    ],
    &[("+", Way::Plus), ("-", Way::Minus)],
    &[("*", Way::Times), ("/", Way::By)],
];

/// How long one can be, and how deep brackets can.
const LONGEST: usize = 1000;
const DEEPEST: usize = 32;

impl Sum {
    /// Read one. The error says what is wrong.
    pub fn read(text: &str) -> Result<Self, String> {
        if text.len() > LONGEST {
            return Err("is too long".into());
        }
        let mut reader = Reader {
            rest: text,
            deep: 0,
        };
        let sum = reader.level(0)?;
        reader.skip();
        if reader.rest.is_empty() {
            Ok(sum)
        } else {
            Err(format!("doesn't know what \"{}\" is", reader.rest))
        }
    }

    /// Work it out. `None` when it needs something the game doesn't say.
    pub fn work_out(&self, value: &impl Fn(&str) -> Option<Worth>) -> Option<Worth> {
        match self {
            Self::Is(worth) => Some(worth.clone()),
            Self::Name(name) => value(name),
            Self::Not(sum) => Some((!sum.is_yes(value)).into()),
            Self::Both(Way::Or, both) => Some(both.iter().any(|sum| sum.is_yes(value)).into()),
            Self::Both(Way::And, both) => Some(both.iter().all(|sum| sum.is_yes(value)).into()),
            Self::Both(way, both) => {
                let [one, other] = [both[0].work_out(value)?, both[1].work_out(value)?];
                let numbers = one.number().zip(other.number());
                if let Way::Is | Way::IsNot = way {
                    let same = match numbers {
                        Some((one, other)) => (one - other).abs() < 1e-4,
                        None => one.to_string() == other.to_string(),
                    };
                    return Some((same == (*way == Way::Is)).into());
                }
                let (one, other) = numbers?;
                Some(match way {
                    Way::Less => (one < other).into(),
                    Way::More => (one > other).into(),
                    Way::AtMost => (one <= other).into(),
                    Way::AtLeast => (one >= other).into(),
                    Way::Plus => Worth::Number(one + other),
                    Way::Minus => Worth::Number(one - other),
                    Way::Times => Worth::Number(one * other),
                    Way::By if other == 0.0 => return None,
                    Way::By => Worth::Number(one / other),
                    Way::Or | Way::And | Way::Is | Way::IsNot => return None,
                })
            }
        }
    }

    /// Whether it says yes. Something the game doesn't say is a no.
    pub fn is_yes(&self, value: &impl Fn(&str) -> Option<Worth>) -> bool {
        self.work_out(value).is_some_and(|worth| worth.is_yes())
    }

    /// The names in it.
    pub fn names(&self) -> Vec<&str> {
        match self {
            Self::Is(_) => Vec::new(),
            Self::Name(name) => vec![name],
            Self::Not(sum) => sum.names(),
            Self::Both(_, both) => both.iter().flat_map(Self::names).collect(),
        }
    }
}

struct Reader<'a> {
    rest: &'a str,
    deep: usize,
}

impl Reader<'_> {
    fn skip(&mut self) {
        self.rest = self.rest.trim_start();
    }

    /// Go past `sign` if it comes next. A word has to end there.
    fn takes(&mut self, sign: &str) -> bool {
        self.skip();
        let Some(rest) = self.rest.strip_prefix(sign) else {
            return false;
        };
        let is_word = sign.ends_with(char::is_alphabetic);
        if is_word && rest.starts_with(|c: char| c.is_alphanumeric()) {
            return false;
        }
        self.rest = rest;
        true
    }

    fn level(&mut self, at: usize) -> Result<Sum, String> {
        let Some(ways) = WAYS.get(at) else {
            return self.one();
        };
        let mut sum = self.level(at + 1)?;
        while let Some((_, way)) = ways.iter().find(|(sign, _)| self.takes(sign)) {
            sum = Sum::Both(*way, Box::new([sum, self.level(at + 1)?]));
        }
        Ok(sum)
    }

    fn one(&mut self) -> Result<Sum, String> {
        self.deep += 1;
        if self.deep > DEEPEST {
            return Err("is too long".into());
        }
        let one = self.any_one();
        self.deep -= 1;
        one
    }

    fn any_one(&mut self) -> Result<Sum, String> {
        if self.takes("not") {
            return Ok(Sum::Not(Box::new(self.one()?)));
        }
        if self.takes("-") {
            let none = Sum::Is(Worth::Number(0.0));
            return Ok(Sum::Both(Way::Minus, Box::new([none, self.one()?])));
        }
        if self.takes("(") {
            let sum = self.level(0)?;
            return if self.takes(")") {
                Ok(sum)
            } else {
                Err("is missing a \")\"".into())
            };
        }
        if self.takes("{") {
            return Ok(Sum::Name(self.until('}')?.trim().to_owned()));
        }
        if self.takes("'") {
            return Ok(Sum::Is(Worth::Words(self.until('\'')?.to_owned())));
        }
        let ends = |c: char| !c.is_ascii_digit() && c != '.';
        let (digits, rest) = self
            .rest
            .split_at(self.rest.find(ends).unwrap_or(self.rest.len()));
        match digits.parse() {
            Ok(number) => {
                self.rest = rest;
                Ok(Sum::Is(Worth::Number(number)))
            }
            Err(_) if self.rest.is_empty() => Err("ends too soon".into()),
            Err(_) => {
                let word = self.rest.split_whitespace().next().unwrap_or_default();
                Err(format!(
                    "doesn't know what \"{word}\" is. Values are in {{ }}, and words in ' '"
                ))
            }
        }
    }

    fn until(&mut self, end: char) -> Result<&str, String> {
        let (before, after) = self
            .rest
            .split_once(end)
            .ok_or_else(|| format!("is missing a \"{end}\""))?;
        self.rest = after;
        Ok(before)
    }
}

/// `text` with what the game says in place of each `{name}`, and with a line there when it
/// doesn't say.
pub(crate) fn fill(text: &str, value: &impl Fn(&str) -> Option<Worth>) -> String {
    let mut filled = String::new();
    for (words, name) in pieces(text) {
        filled.push_str(words);
        if let Some(name) = name {
            let worth = value(name);
            filled.push_str(&worth.map_or_else(|| "–".into(), |worth| worth.to_string()));
        }
    }
    filled
}

/// The names in `text`.
pub(crate) fn names(text: &str) -> impl Iterator<Item = &str> {
    pieces(text).filter_map(|(_, name)| name)
}

/// Words, each with the name in `{ }` that comes after them.
fn pieces(mut text: &str) -> impl Iterator<Item = (&str, Option<&str>)> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let name = text
            .split_once('{')
            .and_then(|(words, rest)| Some((words, rest.split_once('}')?)));
        let Some((words, (name, rest))) = name else {
            return Some((std::mem::take(&mut text), None));
        };
        text = rest;
        Some((words, Some(name.trim())))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(name: &str) -> Option<Worth> {
        Some(match name {
            "coins" => Worth::Number(12.0),
            "health" => Worth::Number(0.25),
            "place" => Worth::Words("The docks".into()),
            "far off" => Worth::Words("7".into()),
            _ => return None,
        })
    }

    fn work_out(text: &str) -> Option<Worth> {
        Sum::read(text).unwrap().work_out(&game)
    }

    #[test]
    fn sums_go_in_the_usual_order() {
        for (text, is) in [
            ("3", 3.0),
            ("{coins}", 12.0),
            ("60 - {coins} * 2", 36.0),
            ("(60 - {coins}) / 2 - 4 - 1", 19.0),
            ("-{coins} + 2", -10.0),
            ("{ far off } + .5", 7.5),
        ] {
            assert_eq!(work_out(text), Some(Worth::Number(is)), "{text}");
        }
        assert_eq!(work_out("{fuel} + 1"), None);
        assert_eq!(work_out("{coins} / 0"), None);
        assert_eq!(work_out("{place} + 1"), None);
    }

    #[test]
    fn conditions_say_yes_or_no() {
        for (text, is) in [
            ("{health} < 0.3", true),
            ("{health} < 0.3 and {coins} > 12", false),
            ("{health} > 0.3 or {coins} >= 12", true),
            ("{place} = 'The docks'", true),
            ("{place} != 'The docks'", false),
            ("not {fuel}", true),
            ("{fuel}", false),
            ("{fuel} < 3", false),
            ("not {coins} = 12", false),
            ("not ({coins} = 11)", true),
            ("{place}", true),
        ] {
            assert_eq!(Sum::read(text).unwrap().is_yes(&game), is, "{text}");
        }
    }

    #[test]
    fn what_is_wrong_with_one_is_said() {
        for (text, says) in [
            ("coins > 3", "\"coins\""),
            ("{coins", "missing a \"}\""),
            ("({coins}", "missing a \")\""),
            ("{coins} >", "too soon"),
            ("", "too soon"),
            ("3 4", "\"4\""),
        ] {
            let wrong = Sum::read(text).unwrap_err();
            assert!(wrong.contains(says), "{text}: {wrong}");
        }
        assert!(Sum::read(&"(".repeat(100_000)).is_err());
        assert!(Sum::read(&"not ".repeat(100_000)).is_err());
    }

    #[test]
    fn texts_are_filled_in() {
        let filled = fill("{coins} at {place}, {fuel} {health}", &game);
        assert_eq!(filled, "12 at The docks, – 0.2");
        assert_eq!(fill("an { alone", &game), "an { alone");
        assert_eq!(names("{a} and { b c }").collect::<Vec<_>>(), ["a", "b c"]);
    }
}
