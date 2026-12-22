use icu_properties::CodePointSetData;
use icu_properties::props::{IdContinue, IdStart};

use super::{PatternError, PatternResult};

// https://urlpattern.spec.whatwg.org/#token-type
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TokenType {
    Open,
    Close,
    Regexp,
    Name,
    Char,
    EscapedChar,
    OtherModifier,
    Asterisk,
    End,
    InvalidChar,
}

// https://urlpattern.spec.whatwg.org/#token
pub(super) struct Token {
    pub(super) kind: TokenType,
    pub(super) index: usize,
    pub(super) value: String,
}

// https://urlpattern.spec.whatwg.org/#tokenize-policy
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TokenizePolicy {
    Strict,
    Lenient,
}

// https://urlpattern.spec.whatwg.org/#tokenizer
struct Tokenizer<'a> {
    input: &'a [char],
    policy: TokenizePolicy,
    tokens: Vec<Token>,
    index: usize,
}

// https://urlpattern.spec.whatwg.org/#tokenize
pub(super) fn tokenize(input: &[char], policy: TokenizePolicy) -> PatternResult<Vec<Token>> {
    let mut tokenizer = Tokenizer {
        input,
        policy,
        tokens: Vec::new(),
        index: 0,
    };
    while let Some(&code_point) = input.get(tokenizer.index) {
        let next = tokenizer.index + 1;
        match code_point {
            '*' => tokenizer.add_default(TokenType::Asterisk),
            '+' | '?' => tokenizer.add_default(TokenType::OtherModifier),
            '\\' if next == input.len() => tokenizer.error(next, tokenizer.index)?,
            '\\' => tokenizer.add(TokenType::EscapedChar, next + 1, next, 1),
            '{' => tokenizer.add_default(TokenType::Open),
            '}' => tokenizer.add_default(TokenType::Close),
            ':' => {
                let length = input[next..]
                    .iter()
                    .enumerate()
                    .take_while(|(offset, code_point)| {
                        is_valid_name_code_point(**code_point, *offset == 0)
                    })
                    .count();
                if length == 0 {
                    tokenizer.error(next, tokenizer.index)?;
                } else {
                    tokenizer.add(TokenType::Name, next + length, next, length);
                }
            }
            '(' => match regexp_length(&input[next..]) {
                Some(length) => {
                    tokenizer.add(TokenType::Regexp, next + length + 1, next, length);
                }
                None => tokenizer.error(next, tokenizer.index)?,
            },
            _ => tokenizer.add_default(TokenType::Char),
        }
    }
    tokenizer.add(TokenType::End, tokenizer.index, tokenizer.index, 0);
    Ok(tokenizer.tokens)
}

// https://urlpattern.spec.whatwg.org/#tokenize
fn regexp_length(input: &[char]) -> Option<usize> {
    let mut depth = 1_usize;
    let mut position = 0;
    while let Some(&code_point) = input.get(position) {
        if !code_point.is_ascii() || (position == 0 && code_point == '?') {
            return None;
        }
        match code_point {
            '\\' => {
                if !input.get(position + 1)?.is_ascii() {
                    return None;
                }
                position += 2;
                continue;
            }
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return (position > 0).then_some(position);
                }
            }
            '(' => {
                depth += 1;
                if *input.get(position + 1)? != '?' {
                    return None;
                }
            }
            _ => {}
        }
        position += 1;
    }
    None
}

impl Tokenizer<'_> {
    // https://urlpattern.spec.whatwg.org/#add-a-token
    fn add(&mut self, kind: TokenType, next: usize, value_position: usize, value_length: usize) {
        self.tokens.push(Token {
            kind,
            index: self.index,
            value: self.input[value_position..value_position + value_length]
                .iter()
                .collect(),
        });
        self.index = next;
    }

    // https://urlpattern.spec.whatwg.org/#add-a-token-with-default-position-and-length
    fn add_default(&mut self, kind: TokenType) {
        self.add(kind, self.index + 1, self.index, 1);
    }

    // https://urlpattern.spec.whatwg.org/#process-a-tokenizing-error
    fn error(&mut self, next: usize, value_position: usize) -> PatternResult<()> {
        if self.policy == TokenizePolicy::Strict {
            return Err(PatternError::invalid(format!(
                "Invalid pattern syntax at index {}",
                self.index
            )));
        }
        self.add(
            TokenType::InvalidChar,
            next,
            value_position,
            next - value_position,
        );
        Ok(())
    }
}

// https://urlpattern.spec.whatwg.org/#is-a-valid-name-code-point
// https://tc39.es/ecma262/#prod-IdentifierStart
// https://tc39.es/ecma262/#prod-IdentifierPart
pub(super) fn is_valid_name_code_point(code_point: char, first: bool) -> bool {
    if matches!(code_point, '$' | '_') {
        return true;
    }
    if first {
        return CodePointSetData::new::<IdStart>().contains(code_point);
    }
    matches!(code_point, '\u{200c}' | '\u{200d}')
        || CodePointSetData::new::<IdContinue>().contains(code_point)
}
