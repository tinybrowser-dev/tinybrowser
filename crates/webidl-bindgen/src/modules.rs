use std::collections::{BTreeMap, BTreeSet};

use oxc_ast::ast::{self, Argument, AssignmentTarget, Expression};
use oxc_ast_visit::{Visit, walk};
use oxc_semantic::{Scoping, SemanticBuilder};
use oxc_span::Span;
use oxc_syntax::scope::ScopeFlags;
use oxc_syntax::symbol::SymbolId;

use crate::{Error, Global, Import, Member};

const HOST: &str = "host";

pub(crate) struct Binding {
    pub(crate) import: Import,
    pub(crate) pattern: String,
    namespace: Option<SymbolId>,
}

// https://tc39.es/ecma262/#prod-ImportDeclaration
// https://tc39.es/proposal-defer-import-eval/
pub(crate) fn binding(declaration: &ast::ImportDeclaration<'_>) -> Result<Binding, Error> {
    let unsupported = || {
        Error("import names with `import { a, b } from './module.js'` or a namespace with `import defer * as name from './module.js'`".into())
    };
    let module = declaration.source.value.to_string();
    let specifiers = declaration.specifiers.as_ref().ok_or_else(unsupported)?;
    if declaration.phase == Some(ast::ImportPhase::Defer) {
        let [ast::ImportDeclarationSpecifier::ImportNamespaceSpecifier(namespace)] =
            specifiers.as_slice()
        else {
            return Err(unsupported());
        };
        return Ok(Binding {
            import: Import {
                module,
                names: Vec::new(),
                deferred: true,
            },
            pattern: namespace.local.name.to_string(),
            namespace: Some(namespace.local.symbol_id()),
        });
    }
    let mut names = Vec::new();
    for specifier in specifiers {
        let ast::ImportDeclarationSpecifier::ImportSpecifier(specifier) = specifier else {
            return Err(unsupported());
        };
        if specifier.imported.name() != specifier.local.name {
            return Err(unsupported());
        }
        names.push(specifier.local.name.to_string());
    }
    Ok(Binding {
        pattern: format!("{{ {} }}", names.join(", ")),
        import: Import {
            module,
            names,
            deferred: false,
        },
        namespace: None,
    })
}

pub(crate) struct Definitions {
    pub(crate) globals: Vec<Global>,
    pub(crate) members: Vec<Member>,
    pub(crate) host: Vec<String>,
}

pub(crate) fn scoping(program: &ast::Program<'_>) -> Scoping {
    SemanticBuilder::new()
        .build(program)
        .semantic
        .into_scoping()
}

pub(crate) fn definitions(
    program: &ast::Program<'_>,
    source: &str,
    scoping: &Scoping,
    bindings: &mut [Binding],
    deferred: bool,
) -> Result<Definitions, Error> {
    let imported = bindings
        .iter()
        .flat_map(|binding| binding.import.names.iter().cloned())
        .collect();
    let namespaces = bindings
        .iter()
        .enumerate()
        .filter_map(|(index, binding)| Some((binding.namespace?, index)))
        .collect();
    let mut inspection = Inspection {
        source,
        scoping,
        imported,
        namespaces,
        namespace_names: vec![BTreeSet::new(); bindings.len()],
        deferred,
        function_depth: 0,
        definitions: Definitions {
            globals: Vec::new(),
            members: Vec::new(),
            host: Vec::new(),
        },
        errors: Vec::new(),
    };
    inspection.visit_program(program);
    if !inspection.errors.is_empty() {
        return Err(Error(inspection.errors.join("\n")));
    }
    for (binding, names) in bindings.iter_mut().zip(inspection.namespace_names) {
        binding.import.names.extend(names);
    }
    Ok(inspection.definitions)
}

struct Inspection<'a> {
    source: &'a str,
    scoping: &'a Scoping,
    imported: BTreeSet<String>,
    namespaces: BTreeMap<SymbolId, usize>,
    namespace_names: Vec<BTreeSet<String>>,
    deferred: bool,
    function_depth: usize,
    definitions: Definitions,
    errors: Vec<String>,
}

impl Inspection<'_> {
    fn error(&mut self, span: Span, message: &str) {
        let line = self.source[..span.start as usize].matches('\n').count() + 1;
        self.errors.push(format!("line {line}: {message}"));
    }

    fn symbol(&self, identifier: &ast::IdentifierReference<'_>) -> Option<SymbolId> {
        self.scoping
            .get_reference(identifier.reference_id())
            .symbol_id()
    }

    fn is_global(&self, expression: &Expression<'_>, name: &str) -> bool {
        matches!(expression, Expression::Identifier(identifier)
            if identifier.name == name && self.symbol(identifier).is_none())
    }

    // https://tc39.es/proposal-defer-import-eval/ — page script can change any global before this code runs.
    fn runs_while_deferred(&self) -> bool {
        self.deferred && self.function_depth == 0
    }

    fn definition(&mut self, call: &ast::CallExpression<'_>, helper: &str) {
        let arguments = call.arguments.as_slice();
        let literal = |argument: Option<&Argument<'_>>| match argument {
            Some(Argument::StringLiteral(name)) => Some(name.value.to_string()),
            _ => None,
        };
        let (enumerable, secure_context, window_only) = match helper {
            "__tbDefineInterface" => (false, false, false),
            "__tbDefineSecureInterface" => (false, true, false),
            "__tbDefineWindowInterface" => (false, false, true),
            "__tbDefineGlobalAttribute" | "__tbDefineReplaceableGlobalAttribute" => {
                (true, false, false)
            }
            "__tbDefineSecureGlobalAttribute" => (true, true, false),
            "__tbDefineMember" | "__tbDefineMethod" => {
                let interface = match arguments.first() {
                    Some(Argument::Identifier(interface)) => Some(interface.name.to_string()),
                    _ => None,
                };
                match interface.zip(literal(arguments.get(1))) {
                    Some((interface, name)) => {
                        self.definitions.members.push(Member { interface, name });
                    }
                    None => self.error(
                        call.span,
                        &format!("{helper} takes an interface and a string literal"),
                    ),
                }
                return;
            }
            _ => return,
        };
        match literal(arguments.first()) {
            Some(name) => self.definitions.globals.push(Global {
                name,
                enumerable,
                secure_context,
                window_only,
            }),
            None => self.error(
                call.span,
                "the name of a global must be a string literal, so the build can defer it",
            ),
        }
    }
}

impl<'ast> Visit<'ast> for Inspection<'_> {
    fn visit_import_declaration(&mut self, _: &ast::ImportDeclaration<'ast>) {}

    fn visit_function(&mut self, function: &ast::Function<'ast>, flags: ScopeFlags) {
        self.function_depth += 1;
        walk::walk_function(self, function, flags);
        self.function_depth -= 1;
    }

    fn visit_arrow_function_expression(&mut self, function: &ast::ArrowFunctionExpression<'ast>) {
        self.function_depth += 1;
        walk::walk_arrow_function_expression(self, function);
        self.function_depth -= 1;
    }

    fn visit_property_definition(&mut self, property: &ast::PropertyDefinition<'ast>) {
        let instance = usize::from(!property.r#static);
        self.function_depth += instance;
        walk::walk_property_definition(self, property);
        self.function_depth -= instance;
    }

    fn visit_call_expression(&mut self, call: &ast::CallExpression<'ast>) {
        match call.callee.get_inner_expression() {
            Expression::Identifier(callee) if self.imported.contains(callee.name.as_str()) => {
                self.definition(call, callee.name.as_str());
            }
            Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_)
                if self.runs_while_deferred() =>
            {
                self.error(
                    call.span,
                    "a module has its own scope, so remove this function call",
                );
            }
            _ => {}
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_assignment_expression(&mut self, assignment: &ast::AssignmentExpression<'ast>) {
        if let AssignmentTarget::StaticMemberExpression(member) = &assignment.left
            && self.is_global(&member.object, HOST)
        {
            let name = member.property.name.to_string();
            if !self.definitions.host.contains(&name) {
                self.definitions.host.push(name);
            }
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_static_member_expression(&mut self, member: &ast::StaticMemberExpression<'ast>) {
        if let Expression::Identifier(object) = &member.object {
            let namespace = self
                .symbol(object)
                .and_then(|symbol| self.namespaces.get(&symbol));
            if let Some(index) = namespace {
                self.namespace_names[*index].insert(member.property.name.to_string());
                return;
            }
            // https://tc39.es/ecma262/#sec-properties-of-the-symbol-constructor — the well-known symbols are read-only; every other member of a built-in is writable.
            if self.runs_while_deferred()
                && self.imported.contains(object.name.as_str())
                && is_builtin(&object.name)
            {
                self.error(
                    member.span,
                    &format!(
                        "a page can replace {}.{}; import the original from primordials.js",
                        object.name, member.property.name
                    ),
                );
            }
        }
        walk::walk_static_member_expression(self, member);
    }

    fn visit_identifier_reference(&mut self, identifier: &ast::IdentifierReference<'ast>) {
        match self.symbol(identifier) {
            Some(symbol) if self.namespaces.contains_key(&symbol) => {
                self.error(
                    identifier.span,
                    "read a deferred namespace one name at a time, as `namespace.name`",
                );
            }
            None if self.runs_while_deferred()
                && !matches!(
                    identifier.name.as_str(),
                    HOST | "undefined" | "NaN" | "Infinity"
                ) =>
            {
                self.error(
                    identifier.span,
                    &format!(
                        "a page can replace the global {}; import the original",
                        identifier.name
                    ),
                );
            }
            _ => {}
        }
    }
}

fn is_builtin(name: &str) -> bool {
    matches!(
        name,
        "Array"
            | "ArrayBuffer"
            | "Boolean"
            | "Date"
            | "Error"
            | "Function"
            | "JSON"
            | "Map"
            | "Number"
            | "Object"
            | "Promise"
            | "Proxy"
            | "RangeError"
            | "Reflect"
            | "RegExp"
            | "Set"
            | "String"
            | "TypeError"
            | "Uint8Array"
            | "WeakMap"
            | "WeakSet"
    )
}
