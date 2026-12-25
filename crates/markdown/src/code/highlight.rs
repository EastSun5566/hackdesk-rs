//! The colours of code: which part of a line is a keyword, a string and so on.
//!
//! HackDesk highlights fences with CodeMirror's parsers. Here syntect does, with the grammars bat
//! ships, and [`token`] maps their scopes to the token kinds HackDesk's theme has colours for.
//!
//! A grammar reads a block from its first line. [`Highlighter`] keeps what it read of each fence,
//! so only lines up to the last one in view are read, and after an edit only those from the
//! changed line on.

use super::find_language;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

/// What a stretch of code is, for its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Token {
    Keyword,
    String,
    Number,
    Comment,
    Type,
    Function,
    Property,
    Regexp,
    Escape,
    Operator,
    Variable,
    Invalid,
}

type Tokens = Rc<[(Range<usize>, Token)]>;

struct Line {
    text: String,
    tokens: Tokens,
    /// The grammar's state after the line.
    state: (ParseState, ScopeStack),
}

/// The highlighted lines of the fences of one note.
#[derive(Default)]
pub struct Highlighter {
    /// By the fence's index in the note.
    fences: HashMap<usize, (&'static str, Vec<Line>)>,
}

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// The grammar for a fence's label, by the names and file extensions of its language.
fn grammar(label: &str) -> Option<(&'static str, &'static SyntaxReference)> {
    let language = find_language(label)?;
    let names = [language.name].into_iter().chain(language.aliases.iter().copied());
    let by_name = names.filter_map(|n| SYNTAXES.find_syntax_by_name(n).or(SYNTAXES.find_syntax_by_token(n)));
    let by_extension = language.extensions.iter().filter_map(|e| SYNTAXES.find_syntax_by_extension(e));
    Some((language.name, by_name.chain(by_extension).next()?))
}

impl Highlighter {
    /// Tells the highlighter what the fence `index` is now. Call it once per change, before
    /// [`line`](Self::line). `label` is the fence's, and `lines` its code.
    pub fn sync(&mut self, index: usize, label: &str, lines: &[&str]) {
        let Some((name, _)) = (!label.is_empty()).then(|| grammar(label)).flatten() else {
            self.fences.remove(&index);
            return;
        };
        let (cached_name, read) = self.fences.entry(index).or_insert((name, Vec::new()));
        if *cached_name != name {
            (*cached_name, *read) = (name, Vec::new());
        }
        let same = read.iter().zip(lines).take_while(|(read, line)| read.text == **line).count();
        read.truncate(same);
    }

    /// The tokens of line `n` of the fence `index`. Nothing for a language without a grammar.
    pub fn line(&mut self, index: usize, lines: &[&str], n: usize) -> Tokens {
        let Some((name, read)) = self.fences.get_mut(&index) else { return Rc::new([]) };
        for line in lines.iter().take(n + 1).skip(read.len()) {
            let (mut state, mut stack) = match read.last() {
                Some(line) => line.state.clone(),
                None => match grammar(name) {
                    Some((_, syntax)) => (ParseState::new(syntax), ScopeStack::new()),
                    None => return Rc::new([]),
                },
            };
            let tokens = tokens(line, name, &mut state, &mut stack);
            read.push(Line { text: (*line).to_owned(), tokens: tokens.into(), state: (state, stack) });
        }
        read.get(n).map_or_else(|| Rc::new([]) as Tokens, |l| l.tokens.clone())
    }

    /// Forgets the fences from `count` on, after the note lost some.
    pub fn keep(&mut self, count: usize) {
        self.fences.retain(|&index, _| index < count);
    }
}

fn tokens(
    line: &str,
    language: &str,
    state: &mut ParseState,
    stack: &mut ScopeStack,
) -> Vec<(Range<usize>, Token)> {
    // The grammars expect the line's newline.
    let Ok(operations) = state.parse_line(&format!("{line}\n"), &SYNTAXES) else { return Vec::new() };
    let mut found: Vec<(Range<usize>, Token)> = Vec::new();
    let mut from = 0;
    let end = (line.len(), None);
    for (to, operation) in operations.iter().map(|(to, op)| (*to, Some(op))).chain([end]) {
        let to = to.min(line.len());
        let text = &line[from..to.max(from)];
        if language == "Shell" && stack.as_slice().len() <= 2 && text.contains('-') {
            shell_flags(text, from, &mut found);
        } else if !text.is_empty()
            && let Some(token) = token(stack, text, language)
        {
            match found.last_mut() {
                Some((range, last)) if range.end == from && *last == token => range.end = to,
                _ => found.push((from..to, token)),
            }
        }
        from = to.max(from);
        if let Some(operation) = operation {
            // A grammar that pops more than it pushed ends the highlighting, not the app.
            if stack.apply(operation).is_err() {
                break;
            }
        }
    }
    found
}

/// The grammar has no name for a command's flags. CodeMirror colours `--flag` and the `=` after it.
fn shell_flags(text: &str, from: usize, found: &mut Vec<(Range<usize>, Token)>) {
    let mut at = from;
    for word in text.split_inclusive(' ') {
        if word.starts_with('-') && word.trim_end() != "-" {
            let flag = word.split(['=', ' ']).next().unwrap_or_default().len();
            found.push((at..at + flag, Token::Property));
            if word[flag..].starts_with('=') {
                found.push((at + flag..at + flag + 1, Token::Operator));
            }
        }
        at += word.len();
    }
}

/// The token kind of `text` under `scopes`, following how CodeMirror's parsers name the same code.
fn token(scopes: &ScopeStack, text: &str, language: &str) -> Option<Token> {
    if text.trim().is_empty() {
        return None;
    }
    let word = text.contains(|c: char| c.is_alphanumeric() || c == '_');
    let names: Vec<String> = scopes.as_slice().iter().rev().map(|s| s.build_string()).collect();
    let inside = |prefix: &str| names.iter().any(|n| n.starts_with(prefix));
    if inside("comment") {
        return Some(Token::Comment);
    }
    for name in &names {
        let is = |prefixes: &[&str]| prefixes.iter().any(|p| name.starts_with(p));
        let token = if is(&["constant.character.escape"]) {
            Token::Escape
        } else if is(&["punctuation.section.interpolation", "punctuation.definition.template-expression"]) {
            Token::Operator
        } else if is(&["string.regexp", "entity.name.tag", "punctuation.definition.tag"]) {
            Token::Regexp
        } else if is(&["meta.interpolation", "meta.template.expression"]) {
            // Code inside a string: what is around the string does not count.
            return None;
        } else if is(&["string", "punctuation.definition.string"]) {
            if inside("meta.mapping.key") || inside("meta.structure.dictionary.key") {
                Token::Property
            } else {
                Token::String
            }
        } else if is(&["constant.numeric", "constant.language"]) {
            Token::Number
        } else if is(&[
            "keyword.operator",
            "keyword.declaration.function.arrow",
            "storage.type.function.arrow",
        ]) && !word
        {
            Token::Operator
        } else if is(&["keyword", "storage", "variable.language"]) {
            if word { Token::Keyword } else { Token::Operator }
        } else if is(&["support.function", "variable.function"]) && language == "Shell" {
            Token::Type
        } else if is(&["support.type.object", "support.class.console"]) {
            // `console` and `document` are names like any other to CodeMirror.
            Token::Variable
        } else if is(&["variable.function", "support.function", "meta.function-call.identifier"]) {
            Token::Function
        } else if is(&["entity.name.function"]) {
            // CodeMirror colours a function's name where it is defined in most languages, not here.
            if language == "Python" { Token::Variable } else { Token::Function }
        } else if is(&["entity.name.type", "entity.name.class", "entity.other.inherited-class"])
            || is(&["support.type", "support.class", "entity.name.struct", "entity.name.enum"])
        {
            Token::Type
        } else if is(&["entity.other.attribute-name", "variable.other.member", "variable.other.property"])
            || is(&[
                "meta.property.object",
                "entity.name.key",
                "support.type.property-name",
                "meta.object-literal.key",
            ])
        {
            Token::Property
        } else if is(&["invalid"]) {
            Token::Invalid
        } else if is(&["variable", "entity.name.label", "entity.name.constant"]) {
            if word { Token::Variable } else { Token::Operator }
        } else if is(&["punctuation"]) {
            Token::Operator
        } else {
            continue;
        };
        return Some(token);
    }
    (!word).then_some(Token::Operator)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn highlight(label: &str, code: &str) -> Vec<(String, Token)> {
        let lines: Vec<&str> = code.lines().collect();
        let mut highlighter = Highlighter::default();
        highlighter.sync(0, label, &lines);
        (0..lines.len())
            .flat_map(|n| {
                let tokens = highlighter.line(0, &lines, n);
                tokens.iter().map(|(r, t)| (lines[n][r.clone()].trim().to_owned(), *t)).collect::<Vec<_>>()
            })
            .collect()
    }

    fn token_of(tokens: &[(String, Token)], text: &str) -> Option<Token> {
        tokens.iter().find(|(t, _)| t == text).map(|(_, token)| *token)
    }

    #[test]
    fn colours_typescript_as_codemirror_does() {
        let tokens =
            highlight("TypeScript", "const next = [\"write\"];\n// say\nconsole.log(greet('w'), 42, true);");
        for (text, token) in [
            ("const", Token::Keyword),
            ("=", Token::Operator),
            ("\"write\"", Token::String),
            ("// say", Token::Comment),
            ("console", Token::Variable),
            ("log", Token::Function),
            ("greet", Token::Function),
            ("42", Token::Number),
            ("true", Token::Number),
        ] {
            assert_eq!(token_of(&tokens, text), Some(token), "{text} in {tokens:?}");
        }
    }

    #[test]
    fn colours_python_and_shell() {
        let python = highlight("Python", "def fib(n):\n    return n if n < 2 else fib(n - 1)");
        assert_eq!(token_of(&python, "def"), Some(Token::Keyword));
        assert_eq!(token_of(&python, "return"), Some(Token::Keyword));
        assert_eq!(token_of(&python, "2"), Some(Token::Number));
        let shell = highlight("Shell", "echo \"a b\" --flag=value");
        assert_eq!(token_of(&shell, "\"a b\""), Some(Token::String), "{shell:?}");
        assert_eq!(token_of(&shell, "echo"), Some(Token::Type), "{shell:?}");
        assert_eq!(token_of(&shell, "--flag"), Some(Token::Property), "{shell:?}");
        assert_eq!(token_of(&shell, "value"), None, "{shell:?}");
    }

    #[test]
    fn a_language_without_a_grammar_has_no_tokens() {
        assert!(highlight("", "a = 1").is_empty());
        assert!(highlight("mermaid", "graph LR").is_empty());
    }

    #[test]
    fn an_edit_reads_the_code_again_from_the_changed_line() {
        let mut highlighter = Highlighter::default();
        let before = ["/* a", "b", "c */", "let x"];
        highlighter.sync(0, "JavaScript", &before);
        assert_eq!(highlighter.line(0, &before, 1)[0].1, Token::Comment);
        let after = ["/* a */", "b", "c", "let x"];
        highlighter.sync(0, "JavaScript", &after);
        assert!(highlighter.line(0, &after, 1).iter().all(|(_, t)| *t != Token::Comment));
        assert_eq!(highlighter.line(0, &after, 3)[0].1, Token::Keyword);
    }
}
