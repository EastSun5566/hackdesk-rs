//! Keys, as the editor names them: the way Vim does.

/// A key with a name or with a modifier, such as `<S-Tab>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Key {
    pub control: bool,
    pub alt: bool,
    /// Not set for a character: that is another character with Shift.
    pub shift: bool,
    /// A character, or a name in small letters.
    pub name: String,
}

impl Key {
    /// `None` for a plain character.
    pub fn parse(key: &str) -> Option<Self> {
        let mut name = key.strip_prefix('<')?.strip_suffix('>')?;
        let (mut control, mut alt, mut shift) = (false, false, false);
        while let Some((modifier @ ("C" | "A" | "S"), rest)) =
            name.split_once('-').filter(|(_, rest)| !rest.is_empty())
        {
            match modifier {
                "C" => control = true,
                "A" => alt = true,
                _ => shift = true,
            }
            name = rest;
        }
        if name.is_empty() {
            return None;
        }
        let name = if name.chars().count() > 1 {
            name.to_lowercase()
        } else if std::mem::take(&mut shift) {
            shifted(name)
        } else {
            name.to_owned()
        };
        Some(Self { control, alt, shift, name })
    }
}

/// The character on a key with Shift. With Alt held, the system does not say; it is taken for a US
/// keyboard.
fn shifted(key: &str) -> String {
    const PLAIN: &str = "`1234567890-=[]\\;',./";
    const SHIFTED: &str = "~!@#$%^&*()_+{}|:\"<>?";
    match PLAIN.find(key) {
        Some(at) => SHIFTED[at..at + 1].to_owned(),
        None => key.to_uppercase(),
    }
}
