mod contracts;
mod database;
mod emit;
mod javascript;
mod model;
mod modules;
mod names;

pub struct Source<'source> {
    pub name: &'source str,
    pub text: &'source str,
}

pub struct ReflectedEnum {
    pub interface: String,
    pub attribute: String,
    pub content: String,
    pub type_path: String,
    pub missing: Option<String>,
    pub invalid: Option<String>,
}

pub fn parse_reflected_enumerated(source: &Source<'_>) -> Result<Vec<ReflectedEnum>, Error> {
    crate::contracts::parse_reflected_enumerated(source)
}

pub struct Binding {
    pub interface: String,
    pub rust: String,
}

pub fn compile_contracts_with_reflection(
    idl: &[Source<'_>],
    rust: &[Source<'_>],
    reflected: &[ReflectedEnum],
) -> Result<Vec<Binding>, Error> {
    contracts::compile(idl, rust, reflected)
}

// https://tc39.es/ecma262/#sec-modules
pub struct Module<'a> {
    pub name: &'a str,
    pub text: &'a str,
    // https://tc39.es/proposal-defer-import-eval/
    pub deferred: bool,
}

pub struct Import {
    pub module: String,
    pub names: Vec<String>,
    pub deferred: bool,
}

// https://webidl.spec.whatwg.org/#define-the-global-property-references
pub struct Global {
    pub name: String,
    pub enumerable: bool,
    pub secure_context: bool,
    pub window_only: bool,
}

// https://webidl.spec.whatwg.org/#interface-prototype-object
pub struct Member {
    pub interface: String,
    pub name: String,
}

pub struct Javascript {
    pub source: String,
    pub interfaces: Vec<String>,
    pub imports: Vec<Import>,
    pub exports: Vec<String>,
    pub idl_helpers: Vec<String>,
    pub globals: Vec<Global>,
    pub members: Vec<Member>,
    pub host: Vec<String>,
}

pub fn compile_javascript(
    idl: &[Source<'_>],
    modules: &[Module<'_>],
) -> Result<Vec<Javascript>, Error> {
    javascript::compile(idl, modules)
}

use std::fmt;

#[derive(Debug)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Error {}
