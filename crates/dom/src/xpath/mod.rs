pub mod lexer;
pub mod parser;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum XPathError {
    Syntax(String),
    Namespace(String),
    Type(String),
}
