//! Reads one PHP file: names it uses, types its constructors inject and the class it declares.

use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

use php_parser::ast::{self, Node, StmtClassMethod};
use php_parser::token::{Token, TokenId};
use php_parser::version::Version;
use php_parser::visitor::nsresolver::{Namespace, NamespaceResolver};
use php_parser::visitor::walk::for_each_child;
use php_parser::{Arena, Config};
use regex::bytes::Regex;

use crate::finder::read_file;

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

/// "*Bundle.php" of a file search, its classes are loaded by their suffix.
static FILE_PATTERN: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?:.*/)?\*([A-Z]\w{3,})\.php$"));

/// Runtime part of a sprintf() format, e.g. "%s" or "%1$s".
static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| regex(r"%(?:\d+\$)?[sdu]"));

static CLASS_NAME: LazyLock<Regex> = LazyLock::new(|| regex(r"^\\?[A-Za-z_][\w\\]*$"));

const BUILTIN_DOC_TYPES: [&str; 20] = [
    "array", "bool", "boolean", "callable", "false", "float", "int", "integer", "iterable",
    "mixed", "null", "object", "resource", "scalar", "self", "static", "string", "true", "void",
    "never",
];

const AUTOCONFIGURE_ATTRIBUTES: [&str; 2] = [
    r"Symfony\Component\DependencyInjection\Attribute\Autoconfigure",
    r"Symfony\Component\DependencyInjection\Attribute\AutoconfigureTag",
];

/// These register a whole namespace or exclude files, that is no usage.
const NO_USAGE_METHODS: [&str; 5] = ["load", "addPsr4", "setPsr4", "registerNamespace", "notName"];

/// Raw strings of a Doctrine ORM or ODM entity.
const ENTITY_MARKERS: [&str; 6] = [
    r"Doctrine\ODM\MongoDB\Mapping\Annotations",
    r"Doctrine\ORM\Annotations",
    r"@ORM\Entity",
    "@Entity",
    r"@ODM\Document",
    "@Document",
];

/// ASCII classes on bytes.
fn regex(pattern: &str) -> Regex {
    Regex::new(&format!("(?-u){pattern}")).expect("pattern is valid")
}

#[derive(Debug, Default)]
pub struct PhpFile {
    pub used_names: HashSet<String>,
    /// Class names in strings, unlike in code these are case-sensitive.
    pub string_names: HashSet<String>,
    /// Names put together at runtime, as globs, e.g. "App\\Transport\\*".
    pub dynamic_names: HashSet<String>,
    /// The same with a single known word, e.g. "App\\" . $name, a hint only.
    pub vague_names: HashSet<String>,
    /// Types with all their children registered as Symfony services.
    pub autoconfigured_types: Vec<String>,
    /// Strings that can be a short class name, to complete the vague ones.
    pub words: HashSet<String>,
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
    let source = read_file(path)?;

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
            Node::ScalarString(_) => self.collect_string_name(node, parent),
            Node::ScalarEncapsed(_) | Node::ScalarHeredoc(_) | Node::ExprBinaryConcat(_)
                if !matches!(
                    parent,
                    Some(
                        Node::ExprBinaryConcat(_)
                            | Node::ScalarEncapsed(_)
                            | Node::ScalarHeredoc(_)
                    )
                ) =>
            {
                let mut parts = Vec::new();
                string_parts(node, &mut parts);
                self.collect_dynamic_name(&parts);
            }
            Node::ExprMethodCall(call)
                if call.method.as_ref().is_some_and(|method| {
                    ast::to_string(method) == "registerForAutoconfiguration"
                }) =>
            {
                if let Some(Node::Argument(argument)) = call.args.iter().flatten().next()
                    && let Some(Node::ExprClassConstFetch(fetch)) = &argument.expr
                    && let Some(class) = &fetch.class
                {
                    let name = self.resolve_name(class);
                    self.file.autoconfigured_types.extend(name);
                }
            }
            Node::ExprMethodCall(call)
                if call.method.as_ref().is_some_and(|method| {
                    NO_USAGE_METHODS.contains(&ast::to_string(method).as_str())
                }) =>
            {
                if let Some(var) = &call.var {
                    self.visit(var, Some(node), is_in_class);
                }
                return;
            }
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
            // a direct name in a method is its return type, that alone is no usage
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

    /// "App\\Mailer", "App\\Mailer::send" or a namespace to complete, "App\\Transport\\".
    fn collect_string_name(&mut self, node: &Node<'a>, parent: Option<&Node<'a>>) {
        let mut parts = Vec::new();
        string_parts(node, &mut parts);
        let [Some(value)] = parts.as_slice() else {
            self.collect_dynamic_name(&parts);
            return;
        };

        if let Some(captures) = FILE_PATTERN.captures(value.as_bytes()) {
            let suffix = String::from_utf8_lossy(&captures[1]);
            self.file
                .dynamic_names
                .insert(format!(r"[0-9A-Za-z_\\]*{suffix}"));
            return;
        }

        let name = value.split("::").next().unwrap_or_default();
        let name = name.trim_start_matches('\\');
        if name.ends_with('\\') {
            if matches!(parent, Some(Node::Argument(_))) {
                parts.push(None);
                self.collect_dynamic_name(&parts);
            }
        } else if name.contains(['\\', '_']) && CLASS_NAME.is_match(name.as_bytes()) {
            self.file.string_names.insert(name.to_string());
        } else if name.starts_with(|first: char| first.is_ascii_uppercase())
            && CLASS_NAME.is_match(name.as_bytes())
        {
            self.file.words.insert(name.to_string());
        }
    }

    fn collect_dynamic_name(&mut self, parts: &[Option<String>]) {
        match dynamic_name(parts) {
            Some(DynamicName::Precise(name)) => self.file.dynamic_names.insert(name),
            Some(DynamicName::Vague(name)) => self.file.vague_names.insert(name),
            None => false,
        };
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

        if attributes
            .iter()
            .any(|attribute| AUTOCONFIGURE_ATTRIBUTES.contains(&attribute.as_str()))
        {
            self.file.autoconfigured_types.push(name.clone());
        }

        // flags, interfaces and attributes add up over all classes of the file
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

/// Literal parts of a string, None for those known only at runtime.
fn string_parts(node: &Node, parts: &mut Vec<Option<String>>) {
    let nested = match node {
        Node::ExprBinaryConcat(concat) => {
            for side in [&concat.left, &concat.right].into_iter().flatten() {
                string_parts(side, parts);
            }
            return;
        }
        Node::ScalarEncapsed(encapsed) => &encapsed.parts,
        Node::ScalarHeredoc(heredoc) => &heredoc.parts,
        Node::ScalarString(string) => {
            let value = String::from_utf8_lossy(string.value.unwrap_or_default());
            let value = value.trim_matches(['\'', '"']).replace(r"\\", r"\");
            push_literal(&value, parts);
            return;
        }
        Node::ScalarEncapsedStringPart(part) => {
            let value = String::from_utf8_lossy(part.value.unwrap_or_default());
            push_literal(&value.replace(r"\\", r"\"), parts);
            return;
        }
        _ => {
            parts.push(None);
            return;
        }
    };

    for part in nested.iter().flatten() {
        string_parts(part, parts);
    }
}

/// Placeholders of sprintf() are runtime parts too.
fn push_literal(value: &str, parts: &mut Vec<Option<String>>) {
    for (index, literal) in PLACEHOLDER.split(value.as_bytes()).enumerate() {
        if index > 0 {
            parts.push(None);
        }
        parts.push(Some(String::from_utf8_lossy(literal).into_owned()));
    }
}

/// Pattern of a class name with runtime parts.
enum DynamicName {
    Precise(String),
    /// A single known word, as "App\*" matches everything.
    Vague(String),
}

/// Needs a separator before the first runtime part.
fn dynamic_name(parts: &[Option<String>]) -> Option<DynamicName> {
    let literals: Vec<&str> = parts.iter().flatten().map(String::as_str).collect();
    let is_name = literals
        .iter()
        .flat_map(|literal| literal.bytes())
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'\\'));
    let prefix = parts.split(Option::is_none).next()?.iter().flatten();
    let prefix = prefix.map(String::as_str).collect::<String>();
    let prefix = prefix.trim_start_matches('\\');

    if parts.iter().all(Option::is_some) || !is_name || !prefix.contains(['\\', '_']) {
        return None;
    }

    // a runtime part is a single word, only a longer prefix is precise enough to match all below
    let is_vague = word_count(&literals.join("\\")) < 2;
    let runtime_part = match (is_vague || word_count(prefix) > 2, prefix.contains('\\')) {
        (true, _) => r"[0-9A-Za-z_\\]+",
        (false, true) => "[0-9A-Za-z_]+",
        (false, false) => "[0-9A-Za-z]+",
    };
    let pattern: String = parts
        .iter()
        .map(|part| {
            part.as_deref()
                .map_or(runtime_part.to_string(), regex::escape)
        })
        .collect();
    let pattern = pattern.trim_start_matches(r"\\").to_string();

    Some(if is_vague {
        DynamicName::Vague(pattern)
    } else {
        DynamicName::Precise(pattern)
    })
}

fn word_count(name: &str) -> usize {
    let separators: &[char] = if name.contains('\\') { &['\\'] } else { &['_'] };

    name.split(separators)
        .filter(|word| !word.is_empty())
        .count()
}

/// Doc comment before the first token of the node. One placed after an attribute does not count.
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
        read(&Path::new("tests/fixtures").join(file)).unwrap()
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
        let class = read_fixture("class-name/SomeClass.php").class.unwrap();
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
        let any_comment = read_fixture("class-name/ClassWithAnyComment.php");
        assert!(any_comment.class.is_some());

        let api_comment = read_fixture("class-name/ClassWithApiComment.php");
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
            let php_file = read_fixture(&format!("used-names/{file}"));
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
    fn collects_names_in_strings() {
        let file = source(
            r#"$a = ['App\Mailer', '\App\Sender::send', "App\\Quoted", 'Some_Old_Name'];
            $b = ['word', 'App\Some text', 'App\Prefix\\'];"#,
        );

        assert_eq!(
            sorted(&file.string_names),
            [r"App\Mailer", r"App\Quoted", r"App\Sender", "Some_Old_Name"]
        );
        assert!(file.dynamic_names.is_empty());
    }

    #[test]
    fn collects_dynamic_names() {
        for (code, name, expected) in [
            (r"'App\Transport\\' . $a;", r"App\Transport\Mail", true),
            (
                r"'App\Transport\\' . $a;",
                r"App\Transport\Mail\Smtp",
                false,
            ),
            (
                r"'App\Core\Transport\\' . $a;",
                r"App\Core\Transport\Mail\Smtp",
                true,
            ),
            (
                r"'\\App\\Graph\\' . $a . '\\' . b() . 'Graph';",
                r"App\Graph\Os\CpuGraph",
                true,
            ),
            (
                r"'\\App\\Graph\\' . $a . '\\' . b() . 'Graph';",
                r"App\Graph\Os\Cpu",
                false,
            ),
            (r#""Aws\\{$a}\\{$a}Client";"#, r"Aws\S3\S3Client", true),
            (r"'Old_Form_' . $a;", "Old_Form_Edit", true),
            (r"'Old_Form_' . $a;", "Old_Form_Edit_Page", false),
            (r"Name::toClass($a, 'App\OS\\');", r"App\OS\Linux", true),
            (r"'\\App\\Auth\\Auth' . $a;", r"App\Auth\AuthHttp", true),
            (
                r"sprintf('\App\Search\%s\Pdo%s', $a, $b);",
                r"App\Search\Database\PdoMysql",
                true,
            ),
            (
                r"sprintf('\App\Search\%s\Pdo%s', $a, $b);",
                r"App\Search\Database\Mysql",
                false,
            ),
            (
                r"const NAME = 'App\Auth\Auth%1$s';",
                r"App\Auth\AuthHttp",
                true,
            ),
            (
                r#"sprintf("App\\Auth\\Auth%s", $a);"#,
                r"App\Auth\AuthHttp",
                true,
            ),
            // too broad, or no class name
            (r"sprintf('App\%s', $a);", r"App\Mail", false),
            (r"sprintf('%s\Some\Type', $a);", r"App\Some\Type", false),
            (
                r"sprintf('Class App\Some\%s', $a);",
                r"App\Some\Type",
                false,
            ),
            (r"'App\\' . $a;", r"App\Mail", false),
            (r"$a . '\Some\Type';", r"App\Some\Type", false),
            (r"'Class App\Some\\' . $a;", r"App\Some\Type", false),
            (
                r"$services->load('App\Some\\', 'src');",
                r"App\Some\Type",
                false,
            ),
        ] {
            let is_match = source(code).dynamic_names.iter().any(|pattern| {
                regex::Regex::new(&format!("^{pattern}$"))
                    .unwrap()
                    .is_match(name)
            });
            assert_eq!(is_match, expected, "{code} on {name}");
        }
    }

    #[test]
    fn collects_suffix_of_file_pattern() {
        let file =
            source("$finder->name('*Bundle.php'); $finder->notName('*Interface.php'); '*.php';");

        assert_eq!(sorted(&file.dynamic_names), [r"[0-9A-Za-z_\\]*Bundle"]);
    }

    #[test]
    fn collects_vague_names_with_words() {
        let file = source(r"$a = ['UserModel', 'some_key']; '\\App\\' . $b . '\\' . $c;");

        assert!(file.dynamic_names.is_empty());
        assert_eq!(file.vague_names.len(), 1);
        assert_eq!(sorted(&file.words), ["UserModel"]);
    }

    #[test]
    fn collects_autoconfigured_types() {
        let file = source(
            r"namespace App; use Symfony\Component\DependencyInjection\Attribute\AutoconfigureTag;
            #[AutoconfigureTag] interface Widget {}
            $container->registerForAutoconfiguration(Rule::class)->addTag('rule');",
        );

        assert_eq!(file.autoconfigured_types, [r"App\Widget", r"App\Rule"]);
    }

    #[test]
    fn collects_constructor_types() {
        let file = read_fixture("constructor-types/WithConstructorInjection.php");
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
        let file = read_fixture("constructor-types/WithDocBlockCollectionInjection.php");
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
        let path = Path::new("tests/fixtures/used-names/ParseError.php");
        assert!(read(path).unwrap_err().contains("Could not parse file"));
    }
}
