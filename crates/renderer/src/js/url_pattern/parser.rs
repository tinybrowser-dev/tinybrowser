use super::canonicalize::Encoding;
use super::component::{FULL_WILDCARD, Options, segment_wildcard};
use super::tokenizer::{Token, TokenType, TokenizePolicy, tokenize};
use super::{PatternError, PatternResult};

// https://urlpattern.spec.whatwg.org/#part-type
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PartType {
    FixedText,
    Regexp,
    SegmentWildcard,
    FullWildcard,
}

// https://urlpattern.spec.whatwg.org/#part-modifier
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Modifier {
    None,
    Optional,
    ZeroOrMore,
    OneOrMore,
}

impl Modifier {
    fn of(token: Option<&Token>) -> Self {
        match token.map(|token| token.value.as_str()) {
            Some("?") => Self::Optional,
            Some("*") => Self::ZeroOrMore,
            Some("+") => Self::OneOrMore,
            _ => Self::None,
        }
    }

    // https://urlpattern.spec.whatwg.org/#convert-a-modifier-to-a-string
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Optional => "?",
            Self::ZeroOrMore => "*",
            Self::OneOrMore => "+",
        }
    }
}

// https://urlpattern.spec.whatwg.org/#part
pub(super) struct Part {
    pub(super) kind: PartType,
    pub(super) value: String,
    pub(super) modifier: Modifier,
    pub(super) name: String,
    pub(super) prefix: String,
    pub(super) suffix: String,
}

impl Part {
    fn fixed_text(value: String, modifier: Modifier) -> Self {
        Self {
            kind: PartType::FixedText,
            value,
            modifier,
            name: String::new(),
            prefix: String::new(),
            suffix: String::new(),
        }
    }

    // https://urlpattern.spec.whatwg.org/#generate-a-pattern-string
    pub(super) fn has_custom_name(&self) -> bool {
        !self.name.starts_with(|first: char| first.is_ascii_digit())
    }
}

// https://urlpattern.spec.whatwg.org/#pattern-parser
struct Parser<'a> {
    tokens: &'a [Token],
    encoding: Encoding,
    segment_wildcard: String,
    parts: Vec<Part>,
    pending_fixed_value: String,
    index: usize,
    next_numeric_name: usize,
}

// https://urlpattern.spec.whatwg.org/#parse-a-pattern-string
pub(super) fn parse(
    input: &str,
    options: &Options,
    encoding: Encoding,
) -> PatternResult<Vec<Part>> {
    let input: Vec<char> = input.chars().collect();
    let tokens = tokenize(&input, TokenizePolicy::Strict)?;
    let mut parser = Parser {
        tokens: &tokens,
        encoding,
        segment_wildcard: segment_wildcard(options),
        parts: Vec::new(),
        pending_fixed_value: String::new(),
        index: 0,
        next_numeric_name: 0,
    };
    while parser.index < tokens.len() {
        let char_token = parser.try_consume(TokenType::Char);
        let name = parser.try_consume(TokenType::Name);
        let regexp_or_wildcard = parser.try_consume_regexp_or_wildcard(name);
        if name.is_some() || regexp_or_wildcard.is_some() {
            let mut prefix = char_token.map_or("", |token| token.value.as_str());
            if !prefix.is_empty() && prefix != options.prefix {
                parser.pending_fixed_value.push_str(prefix);
                prefix = "";
            }
            parser.maybe_add_pending_fixed_value()?;
            let modifier = parser.try_consume_modifier();
            parser.add_part(prefix, name, regexp_or_wildcard, "", modifier)?;
            continue;
        }
        if let Some(fixed) = char_token.or_else(|| parser.try_consume(TokenType::EscapedChar)) {
            parser.pending_fixed_value.push_str(&fixed.value);
            continue;
        }
        if parser.try_consume(TokenType::Open).is_some() {
            let prefix = parser.consume_text();
            let name = parser.try_consume(TokenType::Name);
            let regexp_or_wildcard = parser.try_consume_regexp_or_wildcard(name);
            let suffix = parser.consume_text();
            parser.consume_required(TokenType::Close)?;
            let modifier = parser.try_consume_modifier();
            parser.add_part(&prefix, name, regexp_or_wildcard, &suffix, modifier)?;
            continue;
        }
        parser.maybe_add_pending_fixed_value()?;
        parser.consume_required(TokenType::End)?;
    }
    Ok(parser.parts)
}

impl<'a> Parser<'a> {
    // https://urlpattern.spec.whatwg.org/#try-to-consume-a-token
    fn try_consume(&mut self, kind: TokenType) -> Option<&'a Token> {
        let token = self
            .tokens
            .get(self.index)
            .filter(|token| token.kind == kind)?;
        self.index += 1;
        Some(token)
    }

    // https://urlpattern.spec.whatwg.org/#try-to-consume-a-modifier-token
    fn try_consume_modifier(&mut self) -> Option<&'a Token> {
        self.try_consume(TokenType::OtherModifier)
            .or_else(|| self.try_consume(TokenType::Asterisk))
    }

    // https://urlpattern.spec.whatwg.org/#try-to-consume-a-regexp-or-wildcard-token
    fn try_consume_regexp_or_wildcard(&mut self, name: Option<&Token>) -> Option<&'a Token> {
        let regexp = self.try_consume(TokenType::Regexp);
        if name.is_none() && regexp.is_none() {
            return self.try_consume(TokenType::Asterisk);
        }
        regexp
    }

    // https://urlpattern.spec.whatwg.org/#consume-a-required-token
    fn consume_required(&mut self, kind: TokenType) -> PatternResult<()> {
        if self.try_consume(kind).is_some() {
            return Ok(());
        }
        let position = self.tokens.get(self.index).map_or(0, |token| token.index);
        Err(PatternError::invalid(format!(
            "Unexpected pattern token at index {position}"
        )))
    }

    // https://urlpattern.spec.whatwg.org/#consume-text
    fn consume_text(&mut self) -> String {
        let mut result = String::new();
        while let Some(token) = self
            .try_consume(TokenType::Char)
            .or_else(|| self.try_consume(TokenType::EscapedChar))
        {
            result.push_str(&token.value);
        }
        result
    }

    // https://urlpattern.spec.whatwg.org/#maybe-add-a-part-from-the-pending-fixed-value
    fn maybe_add_pending_fixed_value(&mut self) -> PatternResult<()> {
        if self.pending_fixed_value.is_empty() {
            return Ok(());
        }
        let value = self
            .encoding
            .encode(&std::mem::take(&mut self.pending_fixed_value))?;
        self.parts.push(Part::fixed_text(value, Modifier::None));
        Ok(())
    }

    // https://urlpattern.spec.whatwg.org/#add-a-part
    fn add_part(
        &mut self,
        prefix: &str,
        name: Option<&Token>,
        regexp_or_wildcard: Option<&Token>,
        suffix: &str,
        modifier: Option<&Token>,
    ) -> PatternResult<()> {
        let modifier = Modifier::of(modifier);
        if name.is_none() && regexp_or_wildcard.is_none() {
            if modifier == Modifier::None {
                self.pending_fixed_value.push_str(prefix);
                return Ok(());
            }
            self.maybe_add_pending_fixed_value()?;
            if !prefix.is_empty() {
                let value = self.encoding.encode(prefix)?;
                self.parts.push(Part::fixed_text(value, modifier));
            }
            return Ok(());
        }
        self.maybe_add_pending_fixed_value()?;
        let regexp = match regexp_or_wildcard {
            None => self.segment_wildcard.as_str(),
            Some(token) if token.kind == TokenType::Asterisk => FULL_WILDCARD,
            Some(token) => token.value.as_str(),
        };
        let (kind, value) = if regexp == self.segment_wildcard {
            (PartType::SegmentWildcard, String::new())
        } else if regexp == FULL_WILDCARD {
            (PartType::FullWildcard, String::new())
        } else {
            (PartType::Regexp, regexp.to_owned())
        };
        let name = if let Some(name) = name {
            name.value.clone()
        } else {
            let name = self.next_numeric_name.to_string();
            self.next_numeric_name += 1;
            name
        };
        if self.parts.iter().any(|part| part.name == name) {
            return Err(PatternError::invalid(format!(
                "Duplicate group name in pattern: {name}"
            )));
        }
        self.parts.push(Part {
            kind,
            value,
            modifier,
            name,
            prefix: self.encoding.encode(prefix)?,
            suffix: self.encoding.encode(suffix)?,
        });
        Ok(())
    }
}
