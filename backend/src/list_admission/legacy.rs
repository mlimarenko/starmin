//! Conservative recognizer for the read-only subset of legacy RCPT Sieve.
//!
//! Accepted commands are `require`, `if`/`elsif`/`else`, `reject`, `discard`
//! and `stop`. Tests are `true`, `false`, `not`, `allof`, `anyof`, `envelope`,
//! `string`, `header`, `address` and `exists`, with standard match/address
//! tags and string or string-list arguments. Other syntax fails closed. This
//! is not a general Sieve validator; the server remains responsible for
//! checking extension availability and semantic validity.

#[derive(Debug, PartialEq)]
enum Token {
    Word(String),
    Tag(String),
    String,
    Punct(u8),
}

fn multiline(b: &[u8], mut i: usize) -> Option<usize> {
    i += 1;
    while matches!(b.get(i), Some(b' ' | b'\t')) {
        i += 1;
    }
    if b.get(i) == Some(&b'#') {
        while i < b.len() && b[i] != b'\n' {
            i += 1;
        }
    }
    if b.get(i) == Some(&b'\r') {
        i += 1;
    }
    if b.get(i) != Some(&b'\n') {
        return None;
    }
    i += 1;
    loop {
        let start = i;
        while i < b.len() && b[i] != b'\n' {
            i += 1;
        }
        if i == b.len() {
            return None;
        }
        let end = if i > start && b[i - 1] == b'\r' {
            i - 1
        } else {
            i
        };
        i += 1;
        if &b[start..end] == b"." {
            return Some(i);
        }
    }
}

fn lex(source: &str) -> Option<Vec<Token>> {
    let b = source.as_bytes();
    let mut i = 0;
    let mut tokens = Vec::new();
    while i < b.len() {
        match b[i] {
            b' ' | b'\t' | b'\r' | b'\n' => i += 1,
            b'#' => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i + 1 < b.len() && &b[i..i + 2] != b"*/" {
                    i += 1;
                }
                if i + 1 >= b.len() {
                    return None;
                }
                i += 2;
            }
            b'"' => {
                i += 1;
                loop {
                    match *b.get(i)? {
                        b'"' => {
                            i += 1;
                            break;
                        }
                        b'\\' => {
                            if !matches!(b.get(i + 1), Some(b'"' | b'\\')) {
                                return None;
                            }
                            i += 2;
                        }
                        b'\r' | b'\n' | 0 => return None,
                        _ => i += 1,
                    }
                }
                tokens.push(Token::String);
            }
            b':' if b.get(i + 1).is_some_and(u8::is_ascii_alphabetic) => {
                i += 1;
                let start = i;
                while b
                    .get(i)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
                {
                    i += 1;
                }
                tokens.push(Token::Tag(source[start..i].to_ascii_lowercase()));
            }
            c if c.is_ascii_alphabetic() || c == b'_' => {
                let start = i;
                i += 1;
                while b
                    .get(i)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
                {
                    i += 1;
                }
                let word = &source[start..i];
                if word.eq_ignore_ascii_case("text") && b.get(i) == Some(&b':') {
                    i = multiline(b, i)?;
                    tokens.push(Token::String);
                } else {
                    tokens.push(Token::Word(word.to_ascii_lowercase()));
                }
            }
            c @ (b'{' | b'}' | b'(' | b')' | b'[' | b']' | b',' | b';') => {
                tokens.push(Token::Punct(c));
                i += 1;
            }
            _ => return None,
        }
    }
    Some(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
}

impl Parser {
    fn punct(&mut self, c: u8) -> bool {
        if self.tokens.get(self.pos) == Some(&Token::Punct(c)) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn word(&mut self, word: &str) -> bool {
        if matches!(self.tokens.get(self.pos), Some(Token::Word(w)) if w == word) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn string(&mut self) -> bool {
        if self.tokens.get(self.pos) == Some(&Token::String) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn strings(&mut self) -> bool {
        if !self.punct(b'[') {
            return self.string();
        }
        if !self.string() {
            return false;
        }
        while self.punct(b',') {
            if !self.string() {
                return false;
            }
        }
        self.punct(b']')
    }
    fn test(&mut self, depth: usize) -> bool {
        if depth > 64 {
            return false;
        }
        if self.word("true") || self.word("false") {
            return true;
        }
        if self.word("not") {
            return self.test(depth + 1);
        }
        if self.word("allof") || self.word("anyof") {
            if !self.punct(b'(') || !self.test(depth + 1) {
                return false;
            }
            while self.punct(b',') {
                if !self.test(depth + 1) {
                    return false;
                }
            }
            return self.punct(b')');
        }
        if self.word("exists") {
            return self.strings();
        }
        if !(self.word("envelope")
            || self.word("string")
            || self.word("header")
            || self.word("address"))
        {
            return false;
        }
        while let Some(Token::Tag(tag)) = self.tokens.get(self.pos) {
            let comparator = tag == "comparator";
            if !matches!(
                tag.as_str(),
                "is" | "contains"
                    | "matches"
                    | "comparator"
                    | "all"
                    | "localpart"
                    | "domain"
                    | "user"
                    | "detail"
            ) {
                return false;
            }
            self.pos += 1;
            if comparator && !self.string() {
                return false;
            }
        }
        self.strings() && self.strings()
    }
    fn block(&mut self, depth: usize) -> bool {
        if depth > 64 || !self.punct(b'{') {
            return false;
        }
        while !self.punct(b'}') {
            if self.pos == self.tokens.len() || !self.command(depth + 1) {
                return false;
            }
        }
        true
    }
    fn command(&mut self, depth: usize) -> bool {
        if self.word("require") {
            return self.strings() && self.punct(b';');
        }
        if self.word("reject") {
            return self.string() && self.punct(b';');
        }
        if self.word("discard") || self.word("stop") {
            return self.punct(b';');
        }
        if self.word("if") {
            if !self.test(depth + 1) || !self.block(depth + 1) {
                return false;
            }
            while self.word("elsif") {
                if !self.test(depth + 1) || !self.block(depth + 1) {
                    return false;
                }
            }
            return !self.word("else") || self.block(depth + 1);
        }
        false
    }
}

pub(super) fn is_safe(source: &str) -> bool {
    if source.len() > 128 * 1024 {
        return false;
    }
    let Some(tokens) = lex(source) else {
        return false;
    };
    let mut parser = Parser { tokens, pos: 0 };
    while parser.pos < parser.tokens.len() {
        if !parser.command(0) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::is_safe;

    #[test]
    fn accepts_read_only_scripts_and_literal_command_names() {
        assert!(is_safe(
            r#"require ["envelope", "reject", "variables"];
            # envelope :set "to" "ignored";
            if allof(envelope :domain :is "from" "example.org",
                     not string :contains "${name}" "envelope") {
                reject "cannot \"include\" here";
            } elsif true { discard; } else { stop; }"#
        ));
        assert!(is_safe(
            "if true { reject text:\ninclude \"bad\";\nenvelope :set \"to\" \"x\";\n.\n; }"
        ));
        assert!(is_safe(
            "/* envelope :set */ if envelope :is \"to\" [\"a\", \"b\"] { stop; }"
        ));
    }

    #[test]
    fn rejects_executable_mutations_and_malformed_boundaries() {
        for script in [
            "envelope :set \"to\" \"x\";",
            "include :global \"x\";",
            "if true { include \"x\"; }",
            "if true { stop; } envelope :set \"to\" \"x\";",
            "if envelope :set \"to\" \"x\" { stop; }",
            "stop discard;",
            "if true { stop;",
            "reject \"unterminated",
            "/* unterminated",
            "reject text:\nunterminated\n",
            "if true { stop; } else { redirect \"x\"; }",
            "require [\"x\",];",
        ] {
            assert!(!is_safe(script), "accepted {script:?}");
        }
    }
}
