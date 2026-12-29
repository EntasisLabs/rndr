//! Writing JSON that is nice to read: what fits in a line is in one, and everything is in
//! the order it is given.

/// How long a line can be.
const LINE: usize = 96;

#[derive(Clone, Debug)]
pub(crate) enum Json {
    /// As it is written.
    Raw(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    pub fn words(words: &str) -> Self {
        Self::Raw(serde_json::Value::from(words).to_string())
    }

    /// With three decimals at most.
    pub fn number(number: f64) -> Self {
        let rounded = (number * 1000.0).round() / 1000.0;
        // Without a minus before a 0.
        Self::Raw(format!("{}", if rounded == 0.0 { 0.0 } else { rounded }))
    }

    pub fn object<'a>(all: impl IntoIterator<Item = (&'a str, Self)>) -> Self {
        Self::Object(all.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
    }

    /// What `serde_json` has, in the order it has it.
    pub fn of(value: &serde_json::Value) -> Self {
        match value {
            serde_json::Value::Number(number) => match number.as_f64() {
                Some(number) => Self::number(number),
                None => Self::Raw(number.to_string()),
            },
            serde_json::Value::Array(all) => Self::Array(all.iter().map(Self::of).collect()),
            serde_json::Value::Object(all) => Self::object(
                all.iter()
                    .map(|(key, value)| (key.as_str(), Self::of(value))),
            ),
            _ => Self::Raw(value.to_string()),
        }
    }

    fn in_line(&self) -> String {
        let all = |parts: Vec<String>| parts.join(", ");
        match self {
            Self::Raw(text) => text.clone(),
            Self::Array(parts) => format!("[{}]", all(parts.iter().map(Self::in_line).collect())),
            Self::Object(parts) if parts.is_empty() => "{}".into(),
            Self::Object(parts) => {
                let parts = parts
                    .iter()
                    .map(|(key, part)| format!("{}: {}", quoted(key), part.in_line()));
                format!("{{ {} }}", all(parts.collect()))
            }
        }
    }

    /// Write it after `used` letters of a line that starts `deep` in.
    fn write(&self, to: &mut String, deep: usize, used: usize) {
        let line = self.in_line();
        if line.chars().count() + used <= LINE || matches!(self, Self::Raw(_)) {
            return to.push_str(&line);
        }
        let inner = "  ".repeat(deep + 1);
        let mut several = |ends: [char; 2], parts: Vec<(String, &Self)>| {
            to.push(ends[0]);
            let count = parts.len();
            for (n, (key, part)) in parts.into_iter().enumerate() {
                to.push('\n');
                to.push_str(&inner);
                to.push_str(&key);
                // With the comma.
                let used = inner.len() + key.chars().count() + 1;
                part.write(to, deep + 1, used);
                if n + 1 < count {
                    to.push(',');
                }
            }
            to.push('\n');
            to.push_str(&inner[2..]);
            to.push(ends[1]);
        };
        match self {
            Self::Raw(_) => {}
            Self::Array(parts) => {
                let parts = parts.iter().map(|part| (String::new(), part));
                several(['[', ']'], parts.collect());
            }
            Self::Object(parts) => {
                let parts = parts.iter();
                let parts = parts.map(|(key, part)| (format!("{}: ", quoted(key)), part));
                several(['{', '}'], parts.collect());
            }
        }
    }

    /// All of a file, with each part of it on a line of its own.
    pub fn file(&self) -> String {
        let mut text = String::new();
        // Even a short one isn't in one line.
        self.write(&mut text, 0, LINE);
        text.push('\n');
        text
    }
}

fn quoted(key: &str) -> String {
    serde_json::Value::from(key).to_string()
}
