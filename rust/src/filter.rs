//! Narrows the declared classes to those that nothing uses.

use std::collections::HashSet;
use std::path::PathBuf;

use regex::Regex;

use crate::hierarchy::{Hierarchy, NameMatcher};
use crate::php::DeclaredClass;
use crate::runner::Usages;

/// Types collected by framework magic, e.g. entry points or tagged services.
const DEFAULT_TYPES_TO_SKIP: [&str; 80] = [
    r"Symfony\Component\Console\Application",
    r"Symfony\Component\HttpKernel\DependencyInjection\Extension",
    r"Symfony\Component\DependencyInjection\Extension\Extension",
    r"Symfony\Component\DependencyInjection\EnvVarProcessorInterface",
    r"Symfony\Component\Messenger\Transport\TransportFactoryInterface",
    r"Symfony\Bundle\FrameworkBundle\Controller\Controller",
    r"Symfony\Bundle\FrameworkBundle\Controller\AbstractController",
    r"Livewire\Component",
    r"Illuminate\Routing\Controller",
    r"Illuminate\Contracts\Http\Kernel",
    r"Illuminate\Support\ServiceProvider",
    r"Symfony\Component\EventDispatcher\EventSubscriberInterface",
    r"Symfony\Component\Form\FormTypeExtensionInterface",
    r"Symfony\Component\Security\Core\Authentication\SimpleAuthenticatorInterface",
    r"Vich\UploaderBundle\Naming\DirectoryNamerInterface",
    r"Symfony\Component\Validator\Constraint",
    r"Symfony\Component\Validator\ConstraintValidator",
    r"Symfony\Component\Validator\ConstraintValidatorInterface",
    r"Symfony\Component\Security\Core\Authorization\Voter\VoterInterface",
    r"Symfony\Component\Security\Http\Logout\LogoutSuccessHandlerInterface",
    r"Symfony\Component\Security\Http\Authentication\AuthenticationSuccessHandlerInterface",
    r"Symfony\Component\Security\Http\Authorization\AccessDeniedHandlerInterface",
    r"Symfony\Component\Security\Http\Authentication\AuthenticationFailureHandlerInterface",
    r"Symfony\Component\ExpressionLanguage\ExpressionFunctionProviderInterface",
    r"Symfony\Component\Form\AbstractType",
    r"Doctrine\Common\DataFixtures\FixtureInterface",
    r"Doctrine\Common\EventSubscriber",
    r"Nelmio\Alice\ProcessorInterface",
    r"Symfony\Component\HttpKernel\Bundle\BundleInterface",
    r"Symfony\Component\HttpKernel\KernelInterface",
    r"Symfony\Component\HttpKernel\HttpKernelInterface",
    r"Symfony\Component\DependencyInjection\Loader\Configurator\ContainerConfigurator",
    r"Symfony\Component\Console\Command\Command",
    r"Entropy\Console\Contract\CommandInterface",
    r"Twig\Extension\ExtensionInterface",
    r"Twig\Extension\AbstractExtension",
    r"PhpCsFixer\Fixer\FixerInterface",
    r"PHPUnit\Framework\TestCase",
    r"Symfony\Bundle\FrameworkBundle\Test\KernelTestCase",
    r"Symfony\Bundle\FrameworkBundle\Test\WebTestCase",
    r"Symfony\Component\Form\Test\FormIntegrationTestCase",
    r"Symfony\Component\Validator\Test\ConstraintValidatorTestCase",
    r"Twig\Test\IntegrationTestCase",
    r"PHPStan\Rules\Rule",
    r"PHPStan\Command\ErrorFormatter\ErrorFormatter",
    r"Behat\Behat\Context\Context",
    r"JMS\Serializer\Handler\SubscribingHandlerInterface",
    r"JMS\Serializer\EventDispatcher\EventSubscriberInterface",
    r"Illuminate\Foundation\Http\Kernel",
    r"Illuminate\Contracts\Console\Kernel",
    r"Illuminate\Console\Command",
    r"Illuminate\View\Component",
    r"Illuminate\Database\Eloquent\Factories\Factory",
    r"Illuminate\Database\Seeder",
    r"Illuminate\Database\Migrations\Migration",
    r"yii\db\Migration",
    r"CodeIgniter\Database\Migration",
    r"OCP\Migration\SimpleMigrationStep",
    r"Shopware\Core\Framework\Migration\MigrationStep",
    r"CodeIgniter\CLI\BaseCommand",
    r"CodeIgniter\Config\BaseConfig",
    r"CodeIgniter\Controller",
    r"Joomla\CMS\Form\FormField",
    r"Joomla\CMS\Form\Field\ListField",
    r"Joomla\CMS\Installer\InstallerScript",
    r"Joomla\CMS\MVC\Model\AdminModel",
    r"Joomla\CMS\MVC\Model\BaseDatabaseModel",
    r"Joomla\CMS\MVC\Model\ListModel",
    r"Joomla\CMS\MVC\View\HtmlView",
    r"Konekt\Concord\Proxies\ModelProxy",
    r"Rector\Contract\Rector\RectorInterface",
    r"Rector\Rector\AbstractRector",
    r"Symfony\Component\Form\AbstractTypeExtension",
    r"Symfony\Component\HttpKernel\Bundle\AbstractBundle",
    r"Symfony\Component\HttpKernel\Bundle\Bundle",
    r"Symfony\Component\HttpKernel\Kernel",
    r"Symfony\Component\Security\Core\Authorization\Voter\Voter",
    // found by their directory
    r"App\Listeners\*",
    // found by the name of the model
    r"*\Policies\*Policy",
    r"Doctrine\Migrations\AbstractMigration",
];

const DEFAULT_ATTRIBUTES_TO_SKIP: [&str; 19] = [
    r"Symfony\Component\Console\Attribute\AsCommand",
    r"Symfony\Component\HttpKernel\Attribute\AsController",
    r"Symfony\Component\Routing\Attribute\Route",
    r"Symfony\Component\EventDispatcher\Attribute\AsEventListener",
    r"Symfony\Component\Messenger\Attribute\AsMessageHandler",
    r"Doctrine\Bundle\DoctrineBundle\Attribute\AsDoctrineListener",
    r"Twig\Attribute\AsTwigFunction",
    r"Twig\Attribute\AsTwigFilter",
    r"Twig\Attribute\AsTwigTest",
    r"ApiPlatform\Metadata\ApiResource",
    r"Knp\Menu\Attribute\AsMenuBuilder",
    r"Laravel\Pennant\Attributes\Name",
    r"Mcp\*\Attribute\Mcp*",
    r"PHPStan\DependencyInjection\AutowiredService",
    r"PHPStan\DependencyInjection\Conditional",
    // called by an event or schedule, in any framework
    r"*Listener",
    r"*\CronJob",
    r"*\MessageHandler",
    r"*\Observer",
];

/// Entry points, called by the router or the test runner.
const DEFAULT_SUFFIXES_TO_SKIP: [&str; 3] = ["Controller", "Test", "TestCase"];

/// Attributes in the global namespace, so their short name can match.
const NATIVE_ATTRIBUTES: [&str; 6] = [
    "Attribute",
    "AllowDynamicProperties",
    "Deprecated",
    "Override",
    "ReturnTypeWillChange",
    "SensitiveParameter",
];

/// What to skip, on top of the defaults.
pub struct Filter {
    types: NameMatcher,
    attributes: NameMatcher,
    suffixes: Vec<String>,
    include_entities: bool,
}

impl Filter {
    pub fn new(
        types: &[String],
        suffixes: &[String],
        attributes: &[String],
        include_entities: bool,
    ) -> Result<Self, String> {
        assert_attributes_are_fully_qualified(attributes)?;

        Ok(Filter {
            types: NameMatcher::new(types, &DEFAULT_TYPES_TO_SKIP),
            attributes: NameMatcher::new(attributes, &DEFAULT_ATTRIBUTES_TO_SKIP),
            suffixes: suffixes
                .iter()
                .cloned()
                .chain(DEFAULT_SUFFIXES_TO_SKIP.map(ToString::to_string))
                .collect(),
            include_entities,
        })
    }

    pub fn unused_classes(
        &self,
        classes: Vec<(PathBuf, DeclaredClass)>,
        usages: &Usages,
        hierarchy: &Hierarchy,
    ) -> Vec<(PathBuf, DeclaredClass)> {
        // PHP ignores the letter case of class names
        let used_names: HashSet<String> = usages
            .names
            .iter()
            .map(|name| name.to_lowercase())
            .collect();
        let dynamic_names = compile(&usages.dynamic_names);
        let vague_names = compile(&usages.vague_names);
        let autoconfigured_types = NameMatcher::new(&usages.autoconfigured_types, &[]);
        let implemented_interfaces: HashSet<String> = classes
            .iter()
            .flat_map(|(_, class)| class.interfaces.iter().cloned())
            .collect();

        classes
            .into_iter()
            .filter(|(_, class)| {
                !used_names.contains(&class.name.to_lowercase())
                    && !usages.string_names.contains(&class.name)
                    // the class is resolved through its interface
                    && !implemented_interfaces.contains(&class.name)
                    && !class
                        .interfaces
                        .iter()
                        .any(|interface| usages.injected_names.contains(interface))
                    && !self.is_skipped(class, hierarchy)
                    && !hierarchy.is_any_of(&class.name, &autoconfigured_types)
                    && !dynamic_names.iter().any(|name| name.is_match(&class.name))
                    && !(usages.words.contains(short_name(&class.name))
                        && vague_names.iter().any(|name| name.is_match(&class.name)))
            })
            .collect()
    }

    fn is_skipped(&self, class: &DeclaredClass, hierarchy: &Hierarchy) -> bool {
        class.is_serialized
            || (class.is_entity && !self.include_entities)
            || self
                .suffixes
                .iter()
                .any(|suffix| class.name.ends_with(suffix.as_str()))
            || hierarchy.is_any_of(&class.name, &self.types)
            || class
                .attributes
                .iter()
                .any(|attribute| hierarchy.is_any_of(attribute, &self.attributes))
    }
}

/// Not a RegexSet, thousands of patterns are over its size limit.
fn compile(names: &HashSet<String>) -> Vec<Regex> {
    names
        .iter()
        .map(|name| Regex::new(&format!("^{name}$")).expect("literal parts are escaped"))
        .collect()
}

fn short_name(class_name: &str) -> &str {
    class_name.rsplit('\\').next().unwrap_or(class_name)
}

/// Attributes are compared as fully-qualified names, so a short name never matches.
fn assert_attributes_are_fully_qualified(attributes: &[String]) -> Result<(), String> {
    for attribute in attributes {
        if attribute.contains(['\\', '*']) || NATIVE_ATTRIBUTES.contains(&attribute.as_str()) {
            continue;
        }

        return Err(format!(
            "The \"--skip-attribute\" value \"{attribute}\" is a short name that will never match, as attributes are compared as fully-qualified names. Use the full attribute class name, e.g. \"Vendor\\Namespace\\{attribute}\"."
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(name: &str, interfaces: &[&str]) -> DeclaredClass {
        DeclaredClass {
            name: name.to_string(),
            interfaces: interfaces.iter().map(ToString::to_string).collect(),
            ..DeclaredClass::default()
        }
    }

    fn unused_with(
        classes: Vec<DeclaredClass>,
        usages: &Usages,
        include_entities: bool,
    ) -> Vec<String> {
        let classes = classes
            .into_iter()
            .map(|class| (PathBuf::new(), class))
            .collect();

        Filter::new(&[], &[], &[], include_entities)
            .unwrap()
            .unused_classes(classes, usages, &Hierarchy::default())
            .into_iter()
            .map(|(_, class)| class.name)
            .collect()
    }

    fn unused(classes: Vec<DeclaredClass>) -> Vec<String> {
        unused_with(classes, &Usages::default(), false)
    }

    #[test]
    fn skips_used_class() {
        let usages = Usages {
            names: HashSet::from(["App\\Used".to_string()]),
            ..Usages::default()
        };

        let classes = vec![class("App\\Used", &[]), class("App\\Unused", &[])];
        assert_eq!(unused_with(classes, &usages, false), ["App\\Unused"]);
    }

    #[test]
    fn skips_class_with_injected_interface() {
        let usages = Usages {
            injected_names: HashSet::from(["JudgeInterface".to_string()]),
            ..Usages::default()
        };

        let judge = class("Judge", &["JudgeInterface"]);
        assert!(unused_with(vec![judge.clone()], &usages, false).is_empty());
        assert_eq!(unused(vec![judge]), ["Judge"]);
    }

    #[test]
    fn skips_implemented_interface() {
        let classes = vec![
            class("JudgeInterface", &[]),
            class("Judge", &["JudgeInterface"]),
        ];
        assert_eq!(unused(classes), ["Judge"]);
    }

    #[test]
    fn skips_by_default_type_and_suffix() {
        let classes = vec![
            class("Symfony\\Component\\Console\\Command\\Command", &[]),
            class("App\\KeepAliveController", &[]),
            class("App\\SomeTest", &[]),
            class("App\\AbstractMysqlTestCase", &[]),
            class("App\\ControllerResolver", &[]),
        ];
        assert_eq!(unused(classes), ["App\\ControllerResolver"]);
    }

    #[test]
    fn skips_entity_unless_included() {
        let mut entity = class("Entity", &[]);
        entity.is_entity = true;

        assert!(unused(vec![entity.clone()]).is_empty());
        assert_eq!(
            unused_with(vec![entity], &Usages::default(), true),
            ["Entity"]
        );
    }

    #[test]
    fn fails_on_short_attribute_name() {
        let filter = |attribute: &str| Filter::new(&[], &[], &[attribute.to_string()], false);

        assert!(filter("AsEventListener").is_err());
        assert!(filter("App\\AsEventListener").is_ok());
        assert!(filter("*Listener").is_ok());
        assert!(filter("Override").is_ok());
    }

    #[test]
    fn skips_dynamic_names() {
        let usages = Usages {
            // big projects have thousands of them
            dynamic_names: (0..5000)
                .map(|index| format!(r"App\\Type{index}\\[0-9A-Za-z_]+"))
                .collect(),
            ..Usages::default()
        };
        let classes = vec![
            class(r"App\Type42\Some", &[]),
            class(r"App\Other\Some", &[]),
        ];

        assert_eq!(unused_with(classes, &usages, false), [r"App\Other\Some"]);
    }

    #[test]
    fn skips_vague_dynamic_name_with_known_short_name_only() {
        let usages = Usages {
            vague_names: HashSet::from([r"App\\[0-9A-Za-z_\\]+".to_string()]),
            words: HashSet::from(["UserModel".to_string()]),
            ..Usages::default()
        };
        let classes = vec![
            class(r"App\Model\UserModel", &[]),
            class(r"App\Model\PostModel", &[]),
            class(r"Other\UserModel", &[]),
        ];

        assert_eq!(
            unused_with(classes, &usages, false),
            [r"App\Model\PostModel", r"Other\UserModel"]
        );
    }

    #[test]
    fn ignores_case_of_names_in_code_only() {
        let usages = Usages {
            names: HashSet::from([r"App\Mailer".to_string()]),
            string_names: HashSet::from(["user_role".to_string()]),
            ..Usages::default()
        };
        let classes = vec![class(r"app\Mailer", &[]), class("User_Role", &[])];

        assert_eq!(unused_with(classes, &usages, false), ["User_Role"]);
    }
}
