use super::canonicalize::Encoding;
use super::component::Component;
use super::init::UrlPatternInit;
use super::tokenizer::{Token, TokenType, TokenizePolicy, tokenize};
use super::{
    HASH, HOSTNAME, MatchesSpecialScheme, PASSWORD, PATHNAME, PORT, PROTOCOL, PatternResult,
    SEARCH, USERNAME,
};

// https://urlpattern.spec.whatwg.org/#constructor-string-parser-state
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum State {
    Init,
    Protocol,
    Authority,
    Username,
    Password,
    Hostname,
    Port,
    Pathname,
    Search,
    Hash,
    Done,
}

impl State {
    fn component(self) -> Option<usize> {
        match self {
            Self::Init | Self::Authority | Self::Done => None,
            Self::Protocol => Some(PROTOCOL),
            Self::Username => Some(USERNAME),
            Self::Password => Some(PASSWORD),
            Self::Hostname => Some(HOSTNAME),
            Self::Port => Some(PORT),
            Self::Pathname => Some(PATHNAME),
            Self::Search => Some(SEARCH),
            Self::Hash => Some(HASH),
        }
    }
}

// https://urlpattern.spec.whatwg.org/#constructor-string-parser
struct Parser<'a> {
    input: &'a [char],
    tokens: Vec<Token>,
    result: UrlPatternInit,
    component_start: usize,
    token_index: usize,
    token_increment: usize,
    group_depth: usize,
    hostname_ipv6_bracket_depth: isize,
    protocol_matches_special_scheme: bool,
    state: State,
}

// https://urlpattern.spec.whatwg.org/#parse-a-constructor-string
pub(super) fn parse(
    input: &str,
    matches_special_scheme: MatchesSpecialScheme<'_>,
) -> PatternResult<UrlPatternInit> {
    let input: Vec<char> = input.chars().collect();
    let mut parser = Parser {
        input: &input,
        tokens: tokenize(&input, TokenizePolicy::Lenient)?,
        result: UrlPatternInit::default(),
        component_start: 0,
        token_index: 0,
        token_increment: 1,
        group_depth: 0,
        hostname_ipv6_bracket_depth: 0,
        protocol_matches_special_scheme: false,
        state: State::Init,
    };
    while parser.token_index < parser.tokens.len() {
        parser.token_increment = 1;
        if parser.is_token(TokenType::End) {
            if !parser.end_of_input() {
                break;
            }
        } else if parser.is_token(TokenType::Open) {
            parser.group_depth += 1;
        } else if parser.group_depth == 0 || parser.is_token(TokenType::Close) {
            parser.group_depth = parser.group_depth.saturating_sub(1);
            parser.step(matches_special_scheme)?;
        }
        parser.token_index += parser.token_increment;
    }
    let components = &mut parser.result.components;
    if components[HOSTNAME].is_some() && components[PORT].is_none() {
        components[PORT] = Some(String::new());
    }
    Ok(parser.result)
}

impl Parser<'_> {
    // https://urlpattern.spec.whatwg.org/#parse-a-constructor-string
    fn end_of_input(&mut self) -> bool {
        match self.state {
            State::Init => {
                self.rewind();
                if self.is_hash_prefix() {
                    self.change_state(State::Hash, 1);
                } else if self.is_search_prefix() {
                    self.change_state(State::Search, 1);
                } else {
                    self.change_state(State::Pathname, 0);
                }
                true
            }
            State::Authority => {
                self.rewind_and_set_state(State::Hostname);
                true
            }
            _ => {
                self.change_state(State::Done, 0);
                false
            }
        }
    }

    // https://urlpattern.spec.whatwg.org/#parse-a-constructor-string
    fn step(&mut self, matches_special_scheme: MatchesSpecialScheme<'_>) -> PatternResult<()> {
        match self.state {
            State::Init => {
                if self.is_char(0, ":") {
                    self.rewind_and_set_state(State::Protocol);
                }
            }
            State::Protocol => {
                if self.is_char(0, ":") {
                    // https://urlpattern.spec.whatwg.org/#compute-protocol-matches-a-special-scheme-flag
                    let protocol =
                        Component::compile(&self.component_string(), Encoding::Protocol)?;
                    self.protocol_matches_special_scheme =
                        matches_special_scheme(&protocol.regexp)?;
                    // https://urlpattern.spec.whatwg.org/#next-is-authority-slashes
                    if self.is_char(1, "/") && self.is_char(2, "/") {
                        self.change_state(State::Authority, 3);
                    } else if self.protocol_matches_special_scheme {
                        self.change_state(State::Authority, 1);
                    } else {
                        self.change_state(State::Pathname, 1);
                    }
                }
            }
            State::Authority => {
                if self.is_char(0, "@") {
                    self.rewind_and_set_state(State::Username);
                } else if self.is_char(0, "/") || self.is_search_prefix() || self.is_hash_prefix() {
                    self.rewind_and_set_state(State::Hostname);
                }
            }
            State::Username => {
                if self.is_char(0, ":") {
                    self.change_state(State::Password, 1);
                } else if self.is_char(0, "@") {
                    self.change_state(State::Hostname, 1);
                }
            }
            State::Password => {
                if self.is_char(0, "@") {
                    self.change_state(State::Hostname, 1);
                }
            }
            State::Hostname => {
                if self.is_char(0, "[") {
                    self.hostname_ipv6_bracket_depth += 1;
                } else if self.is_char(0, "]") {
                    self.hostname_ipv6_bracket_depth -= 1;
                } else if self.is_char(0, ":") && self.hostname_ipv6_bracket_depth == 0 {
                    self.change_state(State::Port, 1);
                } else {
                    self.leave_authority();
                }
            }
            State::Port => self.leave_authority(),
            State::Pathname => {
                if self.is_search_prefix() {
                    self.change_state(State::Search, 1);
                } else if self.is_hash_prefix() {
                    self.change_state(State::Hash, 1);
                }
            }
            State::Search => {
                if self.is_hash_prefix() {
                    self.change_state(State::Hash, 1);
                }
            }
            State::Hash | State::Done => {}
        }
        Ok(())
    }

    fn leave_authority(&mut self) {
        if self.is_char(0, "/") {
            self.change_state(State::Pathname, 0);
        } else if self.is_search_prefix() {
            self.change_state(State::Search, 1);
        } else if self.is_hash_prefix() {
            self.change_state(State::Hash, 1);
        }
    }

    // https://urlpattern.spec.whatwg.org/#change-state
    fn change_state(&mut self, new_state: State, skip: usize) {
        if let Some(component) = self.state.component() {
            self.result.components[component] = Some(self.component_string());
        }
        if self.state != State::Init && new_state != State::Done {
            let components = &mut self.result.components;
            if self.state < State::Hostname && new_state > State::Hostname {
                components[HOSTNAME].get_or_insert_default();
            }
            if self.state < State::Pathname && new_state > State::Pathname {
                let default = if self.protocol_matches_special_scheme {
                    "/"
                } else {
                    ""
                };
                components[PATHNAME].get_or_insert_with(|| default.to_owned());
            }
            if self.state < State::Search && new_state > State::Search {
                components[SEARCH].get_or_insert_default();
            }
        }
        self.state = new_state;
        self.token_index += skip;
        self.component_start = self.token_index;
        self.token_increment = 0;
    }

    // https://urlpattern.spec.whatwg.org/#rewind
    fn rewind(&mut self) {
        self.token_index = self.component_start;
        self.token_increment = 0;
    }

    // https://urlpattern.spec.whatwg.org/#rewind-and-set-state
    fn rewind_and_set_state(&mut self, state: State) {
        self.rewind();
        self.state = state;
    }

    fn is_token(&self, kind: TokenType) -> bool {
        self.safe_token(self.token_index).kind == kind
    }

    // https://urlpattern.spec.whatwg.org/#get-a-safe-token
    fn safe_token(&self, index: usize) -> &Token {
        self.tokens
            .get(index)
            .or(self.tokens.last())
            .expect("a token list ends with an end token")
    }

    // https://urlpattern.spec.whatwg.org/#is-a-non-special-pattern-char
    fn is_char(&self, offset: usize, value: &str) -> bool {
        let token = self.safe_token(self.token_index + offset);
        token.value == value
            && matches!(
                token.kind,
                TokenType::Char | TokenType::EscapedChar | TokenType::InvalidChar
            )
    }

    // https://urlpattern.spec.whatwg.org/#is-a-search-prefix
    fn is_search_prefix(&self) -> bool {
        if self.is_char(0, "?") {
            return true;
        }
        if self.safe_token(self.token_index).value != "?" {
            return false;
        }
        self.token_index.checked_sub(1).is_none_or(|previous| {
            !matches!(
                self.safe_token(previous).kind,
                TokenType::Name | TokenType::Regexp | TokenType::Close | TokenType::Asterisk
            )
        })
    }

    // https://urlpattern.spec.whatwg.org/#is-a-hash-prefix
    fn is_hash_prefix(&self) -> bool {
        self.is_char(0, "#")
    }

    // https://urlpattern.spec.whatwg.org/#make-a-component-string
    fn component_string(&self) -> String {
        let start = self.safe_token(self.component_start).index;
        let end = self.safe_token(self.token_index).index;
        self.input[start..end].iter().collect()
    }
}
