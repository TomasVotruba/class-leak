//! Reads one PHP file: names it uses, types its constructors inject and the class it declares.

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use php_parser::ast::{self, Node, StmtClassMethod};
use php_parser::token::{Token, TokenId};
use php_parser::version::Version;
use php_parser::visitor::nsresolver::{Namespace, NamespaceResolver};
use php_parser::visitor::walk::for_each_child;
use php_parser::{Arena, Config};
use regex::bytes::Regex;

/// The newest supported version, to detect modern syntax on any project.
const PHP_VERSION: Version = Version::new(8, 5);

static API_TAG: LazyLock<Regex> = LazyLock::new(|| regex(r"@api\b"));

/// Type and name of "@param Type $name", type may contain spaces inside generics.
static PARAM_TAG: LazyLock<Regex> =
    LazyLock::new(|| regex(r"@param\s+((?:[^\s<]|<(?:[^<>]|<[^<>]*>)*>)+)\s+(?:\.\.\.)?\$(\w+)"));

/// Element type of "Foo[]".
static ARRAY_SUFFIX: LazyLock<Regex> = LazyLock::new(|| regex(r"(\\?[A-Za-z_][\w\\]*)\[\]"));

/// Value type of "array<Foo>", "iterable<int, Foo>", "list<Foo|Bar>" etc.
static GENERIC_COLLECTION: LazyLock<Regex> =
    LazyLock::new(|| regex(r"\b(?:non-empty-array|non-empty-list|array|iterable|list)<([^<>]+)>"));

static CLASS_NAME: LazyLock<Regex> = LazyLock::new(|| regex(r"^\\?[A-Za-z_][\w\\]*$"));

const BUILTIN_DOC_TYPES: [&str; 20] = [
    "array", "bool", "boolean", "callable", "false", "float", "int", "integer", "iterable",
    "mixed", "null", "object", "resource", "scalar", "self", "static", "string", "true", "void",
    "never",
];

/// Raw strings of a Doctrine ORM or ODM entity.
const ENTITY_MARKERS: [&str; 6] = [
    r"Doctrine\ODM\MongoDB\Mapping\Annotations",
    r"Doctrine\ORM\Annotations",
    r"@ORM\Entity",
    "@Entity",
    r"@ODM\Document",
    "@Document",
];

/// ASCII classes on bytes, same as PHP regexes without the "u" flag.
fn regex(pattern: &str) -> Regex {
    Regex::new(&format!("(?-u){pattern}")).expect("pattern is valid")
}

#[derive(Debug, Default)]
pub struct PhpFile {
    pub used_names: HashSet<String>,
    /// Types injected as constructor parameters.
    pub injected_names: HashSet<String>,
    /// Each declared class with its direct parents.
    pub hierarchy: Vec<(String, Vec<String>)>,
    pub class: Option<DeclaredClass>,
}

/// Class, interface, trait or enum. The last one in the file wins.
#[derive(Debug, Default, Clone)]
pub struct DeclaredClass {
    pub name: String,
    pub has_parent: bool,
    pub is_trait: bool,
    pub attributes: Vec<String>,
    pub interfaces: Vec<String>,
    pub is_entity: bool,
    pub is_serialized: bool,
}

pub fn read(path: &Path) -> Result<PhpFile, String> {
    let source = fs::read(path)
        .map_err(|error| format!("Could not read file \"{}\": {error}", path.display()))?;

    parse(&source)
        .map_err(|message| format!("Could not parse file \"{}\": {message}", path.display()))
}

fn parse(source: &[u8]) -> Result<PhpFile, String> {
    let arena = Arena::new();
    let config = Config {
        version: Some(PHP_VERSION),
    };

    let result = php_parser::parse(&arena, source, config).map_err(|error| error.to_string())?;
    if let Some(error) = result.errors.first() {
        return Err(error.to_string());
    }

    let Some(root) = result.root else {
        return Ok(PhpFile::default());
    };

    let mut collector = Collector {
        resolver: NamespaceResolver::new(&arena),
        file: PhpFile::default(),
    };
    collector.visit(&root, None, false);

    let mut file = collector.file;
    if let Some(class) = &mut file.class {
        let source = String::from_utf8_lossy(source);
        class.is_entity = ENTITY_MARKERS.iter().any(|marker| source.contains(marker));
        class.is_serialized = source.contains("@Serializer");
    }

    Ok(file)
}

struct Collector<'a> {
    /// Keeps the namespace and imports current, to resolve names while walking.
    resolver: NamespaceResolver<'a>,
    file: PhpFile,
}

impl<'a> Collector<'a> {
    fn visit(&mut self, node: &Node<'a>, parent: Option<&Node<'a>>, mut is_in_class: bool) {
        match node {
            // constants are no classes
            Node::ExprConstFetch(_) => return,
            Node::Name(_) | Node::NameFullyQualified(_) | Node::NameRelative(_) => {
                self.collect_used_name(node, parent);
                return;
            }
            Node::StmtNamespace(namespace) => {
                let name = namespace.name.as_ref().map(ast::to_string);
                self.resolver.namespace = Namespace::new(&name.unwrap_or_default());
            }
            Node::StmtUseList(use_list) => {
                let use_type = use_list.r#type.as_ref().map(ast::to_string);
                for r#use in use_list.uses.iter().flatten() {
                    self.resolver
                        .add_alias(use_type.as_deref().unwrap_or_default(), r#use, &[]);
                }
            }
            Node::StmtGroupUseList(use_list) => {
                let use_type = use_list.r#type.as_ref().map(ast::to_string);
                let prefix = use_list.prefix.as_ref().map_or(&[][..], name_parts);
                for r#use in use_list.uses.iter().flatten() {
                    self.resolver
                        .add_alias(use_type.as_deref().unwrap_or_default(), r#use, prefix);
                }
            }
            Node::StmtClassMethod(method) => self.collect_constructor(node, method),
            // the parser does not walk the type of a constant
            Node::StmtClassConstList(const_list) => {
                if let Some(const_type) = &const_list.r#type {
                    self.visit(const_type, Some(node), is_in_class);
                }
            }
            Node::StmtClass(_)
            | Node::StmtInterface(_)
            | Node::StmtTrait(_)
            | Node::StmtEnum(_) => {
                is_in_class = self.collect_class(node, is_in_class);
            }
            _ => {}
        }

        for_each_child(node, &mut |child| {
            self.visit(child, Some(node), is_in_class);
        });
    }

    fn collect_used_name(&mut self, node: &Node<'a>, parent: Option<&Node<'a>>) {
        let name = match parent {
            // the PHP engine skips direct names of a method too, that is its return type
            Some(Node::StmtNamespace(_) | Node::ExprFunctionCall(_) | Node::StmtClassMethod(_)) => {
                return;
            }
            Some(Node::StmtUse(_) | Node::StmtGroupUseList(_)) => ast::to_string(node),
            _ => match self.resolve_name(node) {
                Some(name) => name,
                None => return,
            },
        };

        self.file.used_names.insert(name);
    }

    /// Returns whether the nested classes are to be ignored.
    fn collect_class(&mut self, node: &Node<'a>, is_in_class: bool) -> bool {
        let no_nodes = || &[][..];
        let (name, parent, interfaces, attribute_groups, stmts) = match node {
            Node::StmtClass(class) => (
                class.name.as_ref(),
                class.extends.as_ref(),
                class.implements.as_deref().unwrap_or_else(no_nodes),
                class.attr_groups.as_deref(),
                class.stmts.as_deref(),
            ),
            Node::StmtInterface(interface) => (
                interface.name.as_ref(),
                None,
                interface.extends.as_deref().unwrap_or_else(no_nodes),
                interface.attr_groups.as_deref(),
                interface.stmts.as_deref(),
            ),
            Node::StmtTrait(r#trait) => (
                r#trait.name.as_ref(),
                None,
                no_nodes(),
                r#trait.attr_groups.as_deref(),
                r#trait.stmts.as_deref(),
            ),
            Node::StmtEnum(r#enum) => (
                r#enum.name.as_ref(),
                None,
                r#enum.implements.as_deref().unwrap_or_else(no_nodes),
                r#enum.attr_groups.as_deref(),
                r#enum.stmts.as_deref(),
            ),
            _ => return is_in_class,
        };

        let Some(name) = name else {
            // anonymous class
            return is_in_class;
        };
        let name = self.in_namespace(&ast::to_string(name));

        let interfaces: Vec<String> = interfaces
            .iter()
            .filter_map(|interface| self.resolve_name(interface))
            .collect();
        let mut parents = interfaces.clone();
        parents.extend(parent.and_then(|parent| self.resolve_name(parent)));
        self.file.hierarchy.push((name.clone(), parents.clone()));

        if is_in_class {
            return true;
        }
        if doc_comment(node).is_some_and(|doc| API_TAG.is_match(doc)) {
            return false;
        }

        let mut attributes = self.attribute_names(attribute_groups);
        for stmt in stmts.into_iter().flatten() {
            if let Node::StmtClassMethod(method) = stmt {
                attributes.extend(self.attribute_names(method.attr_groups.as_deref()));
            }
        }

        // flags, interfaces and attributes add up over all classes of the file, as in the PHP engine
        let class = self.file.class.get_or_insert_default();
        class.name = name;
        class.is_trait = matches!(node, Node::StmtTrait(_));
        if !matches!(node, Node::StmtEnum(_)) {
            class.has_parent |= !parents.is_empty();
        }
        if matches!(node, Node::StmtClass(_)) {
            class.interfaces.extend(interfaces);
        }

        for attribute in attributes {
            if !class.attributes.contains(&attribute) {
                class.attributes.push(attribute);
            }
        }

        true
    }

    fn collect_constructor(&mut self, node: &Node<'a>, method: &StmtClassMethod<'a>) {
        let name = method.name.as_ref().map(ast::to_string).unwrap_or_default();
        if !name.eq_ignore_ascii_case("__construct") {
            return;
        }

        let mut param_names = HashSet::new();
        for param in method.params.iter().flatten() {
            let Node::Parameter(param) = param else {
                continue;
            };
            if let Some(param_type) = &param.r#type {
                self.collect_injected_type(param_type);
            }
            if let Some(Node::ExprVariable(variable)) = &param.var
                && let Some(name) = &variable.name
            {
                param_names.insert(ast::to_string(name).trim_start_matches('$').to_string());
            }
        }

        let doc = doc_comment(node).unwrap_or_default();
        for param_tag in PARAM_TAG.captures_iter(doc) {
            let param_name = String::from_utf8_lossy(&param_tag[2]);
            if !param_names.contains(param_name.as_ref()) {
                continue;
            }
            for name in collection_element_names(&param_tag[1]) {
                let name = self.resolve_doc_name(&name);
                self.file.injected_names.insert(name);
            }
        }
    }

    fn collect_injected_type(&mut self, param_type: &Node<'a>) {
        match param_type {
            Node::Nullable(nullable) => {
                if let Some(inner_type) = &nullable.expr {
                    self.collect_injected_type(inner_type);
                }
            }
            Node::Union(union) => {
                for inner_type in union.types.iter().flatten() {
                    self.collect_injected_type(inner_type);
                }
            }
            Node::Intersection(intersection) => {
                for inner_type in intersection.types.iter().flatten() {
                    self.collect_injected_type(inner_type);
                }
            }
            _ => {
                if let Some(name) = self.resolve_name(param_type) {
                    self.file.injected_names.insert(name);
                }
            }
        }
    }

    /// None for builtin types and nodes that are no name.
    fn resolve_name(&self, node: &Node<'a>) -> Option<String> {
        if matches!(node, Node::Name(_)) && ast::is_reserved_type(&ast::to_string(node)) {
            return None;
        }

        self.resolver.namespace.resolve_name(node, "")
    }

    fn in_namespace(&self, name: &str) -> String {
        match self.resolver.namespace.namespace.as_str() {
            "" => name.to_string(),
            namespace => format!("{namespace}\\{name}"),
        }
    }

    fn attribute_names(&self, attribute_groups: Option<&[Node<'a>]>) -> Vec<String> {
        let mut names = Vec::new();
        for group in attribute_groups.into_iter().flatten() {
            let Node::AttributeGroup(group) = group else {
                continue;
            };
            for attribute in group.attrs.iter().flatten() {
                if let Node::Attribute(attribute) = attribute
                    && let Some(name) = &attribute.name
                {
                    names.extend(self.resolve_name(name));
                }
            }
        }

        names
    }

    fn resolve_doc_name(&self, name: &str) -> String {
        if let Some(name) = name.strip_prefix('\\') {
            return name.to_string();
        }

        let imports = &self.resolver.namespace.aliases[""];
        let (first_part, rest) = match name.split_once('\\') {
            Some((first_part, rest)) => (first_part, Some(rest)),
            None => (name, None),
        };
        match (imports.get(&first_part.to_lowercase()), rest) {
            (Some(import), Some(rest)) => format!("{import}\\{rest}"),
            (Some(import), None) => import.clone(),
            (None, _) => self.in_namespace(name),
        }
    }
}

fn name_parts<'n, 'a>(node: &'n Node<'a>) -> &'n [Node<'a>] {
    let parts = match node {
        Node::Name(name) => &name.parts,
        Node::NameFullyQualified(name) => &name.parts,
        Node::NameRelative(name) => &name.parts,
        _ => &None,
    };
    parts.as_deref().unwrap_or_default()
}

/// Doc comment before the first token of the node. One placed after an attribute does not count, as in the PHP engine.
fn doc_comment<'a>(node: &Node<'a>) -> Option<&'a [u8]> {
    let (attribute_groups, modifiers, keyword) = match node {
        Node::StmtClass(class) => (&class.attr_groups, &class.modifiers, class.class_tkn),
        Node::StmtInterface(interface) => (&interface.attr_groups, &None, interface.interface_tkn),
        Node::StmtTrait(r#trait) => (&r#trait.attr_groups, &None, r#trait.trait_tkn),
        Node::StmtEnum(r#enum) => (&r#enum.attr_groups, &None, r#enum.enum_tkn),
        Node::StmtClassMethod(method) => {
            (&method.attr_groups, &method.modifiers, method.function_tkn)
        }
        _ => return None,
    };

    let first_token: Option<&Token<'a>> = match (
        attribute_groups.iter().flatten().next(),
        modifiers.iter().flatten().next(),
    ) {
        (Some(Node::AttributeGroup(group)), _) => group.open_attribute_tkn,
        (None, Some(Node::Identifier(modifier))) => modifier.identifier_tkn,
        _ => keyword,
    };

    first_token?
        .free_floating?
        .iter()
        .rfind(|token| token.id == TokenId::T_DOC_COMMENT)
        .map(Token::bytes)
}

fn collection_element_names(doc_type: &[u8]) -> Vec<String> {
    let mut names: Vec<&[u8]> = ARRAY_SUFFIX
        .captures_iter(doc_type)
        .map(|captures| captures.extract::<1>().1[0])
        .collect();

    for captures in GENERIC_COLLECTION.captures_iter(doc_type) {
        let [arguments] = captures.extract().1;
        // value type is the last argument, key type comes first
        let value_type = arguments
            .rsplit(|byte| *byte == b',')
            .next()
            .unwrap_or(arguments);
        names.extend(
            value_type
                .split(|byte| *byte == b'|')
                .map(<[u8]>::trim_ascii),
        );
    }

    names
        .into_iter()
        .filter(|name| CLASS_NAME.is_match(name))
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .filter(|name| {
            !BUILTIN_DOC_TYPES
                .iter()
                .any(|builtin| builtin.eq_ignore_ascii_case(name))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TESTS_NAMESPACE: &str = r"TomasVotruba\ClassLeak\Tests";

    fn read_fixture(file: &str) -> PhpFile {
        read(&Path::new("../tests").join(file)).unwrap()
    }

    fn sorted(names: &HashSet<String>) -> Vec<&str> {
        let mut names: Vec<&str> = names.iter().map(String::as_str).collect();
        names.sort_unstable();
        names
    }

    fn source(code: &str) -> PhpFile {
        parse(format!("<?php {code}").as_bytes()).unwrap()
    }

    #[test]
    fn reads_class_with_attributes() {
        let class = read_fixture("ClassNameResolver/Fixture/SomeClass.php")
            .class
            .unwrap();
        let namespace = format!(r"{TESTS_NAMESPACE}\ClassNameResolver\Fixture");

        assert_eq!(class.name, format!(r"{namespace}\SomeClass"));
        assert!(!class.has_parent);
        assert_eq!(
            class.attributes,
            [
                format!(r"{namespace}\SomeAttribute"),
                format!(r"{namespace}\SomeMethodAttribute")
            ]
        );
    }

    #[test]
    fn skips_class_with_api_tag_only() {
        let any_comment = read_fixture("ClassNameResolver/Fixture/ClassWithAnyComment.php");
        assert!(any_comment.class.is_some());

        let api_comment = read_fixture("ClassNameResolver/Fixture/ClassWithApiComment.php");
        assert!(api_comment.class.is_none());

        assert!(
            source("/** @api */ #[Some] final class A {}")
                .class
                .is_none()
        );
        assert!(
            source("#[Some] /** @api */ final class A {}")
                .class
                .is_some()
        );
    }

    #[test]
    fn reads_class_in_condition() {
        let file = source("namespace App; if (true) { class A implements B {} }");
        let class = file.class.unwrap();

        assert_eq!(class.name, r"App\A");
        assert_eq!(class.interfaces, [r"App\B"]);
        assert!(class.has_parent);
    }

    #[test]
    fn last_class_wins() {
        let class = source("class A extends B {} trait C {}").class.unwrap();

        assert_eq!(class.name, "C");
        assert!(class.is_trait);
        assert!(class.has_parent);
    }

    #[test]
    fn collects_used_names() {
        for (file, expected) in [
            (
                "FileUsingOtherClasses.php",
                vec![r"Source\FirstUsedClass", r"Source\SecondUsedClass"],
            ),
            (
                "FileUsesStaticCall.php",
                vec![r"Fixture\SomeFactory", r"Source\FourthUsedClass"],
            ),
            (
                "FileImportingForDocBlockOnly.php",
                vec![r"Source\ThirdUsedClass"],
            ),
        ] {
            let php_file = read_fixture(&format!("UseImportsResolver/Fixture/{file}"));
            let expected: Vec<String> = expected
                .into_iter()
                .map(|name| format!(r"{TESTS_NAMESPACE}\UseImportsResolver\{name}"))
                .collect();
            assert_eq!(sorted(&php_file.used_names), expected, "{file}");
        }
    }

    #[test]
    fn ignores_names_of_functions_constants_and_direct_method_return_types() {
        let file = source(
            "class A { function run(int $a): Direct { some_call(); return SOME_CONST; } \
            function other(): ?Wrapped { return new Created(); } }",
        );

        assert_eq!(sorted(&file.used_names), ["Created", "Wrapped"]);
    }

    #[test]
    fn collects_names_of_property_hooks_and_constant_types() {
        let file = source(
            "class A { const ConstType X = 1; \
            public $p { get { return new InHook(); } set(HookParam $v) {} } }",
        );

        assert_eq!(
            sorted(&file.used_names),
            ["ConstType", "HookParam", "InHook"]
        );
    }

    #[test]
    fn collects_constructor_types() {
        let file =
            read_fixture("ConstructorParamTypeResolver/Fixture/WithConstructorInjection.php");
        let source = format!(r"{TESTS_NAMESPACE}\ConstructorParamTypeResolver\Source");

        assert_eq!(
            sorted(&file.injected_names),
            [
                format!(r"{source}\FirstInjectedInterface"),
                format!(r"{source}\SecondInjectedInterface")
            ]
        );
    }

    #[test]
    fn collects_constructor_docblock_collections() {
        let file = read_fixture(
            "ConstructorParamTypeResolver/Fixture/WithDocBlockCollectionInjection.php",
        );
        let source = format!(r"{TESTS_NAMESPACE}\ConstructorParamTypeResolver\Source");

        assert_eq!(
            sorted(&file.injected_names),
            [
                format!(r"{source}\AliasedInjectedInterface"),
                format!(r"{source}\ArrayInjectedInterface"),
                format!(r"{source}\FullyQualifiedInjectedInterface"),
                format!(r"{source}\GenericInjectedInterface"),
                format!(r"{source}\IterableInjectedInterface"),
                format!(r"{source}\ListValueInjectedInterface")
            ]
        );
    }

    #[test]
    fn fails_on_parse_error() {
        let path = Path::new("../tests/UseImportsResolver/Fixture/ParseError.php");
        assert!(read(path).unwrap_err().contains("Could not parse file"));
    }
}
