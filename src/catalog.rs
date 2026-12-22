use crate::{variables_of, SendError, Template};
use async_trait::async_trait;

/// The templates of a messaging account, where the provider can tell them:
/// Meta's WhatsApp Cloud API can, Zoho CPaaS has no API for it.
#[async_trait]
pub trait TemplateCatalog: Send + Sync {
    /// Every template of the account.
    async fn list(&self) -> Result<Vec<RemoteTemplate>, SendError>;
    /// Submits `template` for approval; it comes back as the provider took it.
    async fn create(&self, template: NewTemplate) -> Result<RemoteTemplate, SendError>;
}

/// A template as its provider holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteTemplate {
    /// The provider's own id of the template.
    pub id: String,
    /// Its name, which a message names it by.
    pub name: String,
    /// Its language, as the provider names it (`en_US`).
    pub language: String,
    /// The provider's word for its state (`APPROVED`, `PENDING`, `REJECTED`…).
    pub status: String,
    /// The provider's category of it (`UTILITY`, `MARKETING`…), when it says.
    pub category: Option<String>,
    /// Its body, with its `{{variable}}` placeholders.
    pub body: String,
    /// Why the provider rejected it, when it did.
    pub rejected_reason: Option<String>,
}

impl RemoteTemplate {
    /// The template, to send a message with: its name, its language and the
    /// variables its body uses.
    pub fn template(&self) -> Template {
        Template::new(&self.name)
            .language(&self.language)
            .uses(variables_of(&self.body))
    }
}

/// What a template is for, as providers that approve templates sort them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Category {
    /// About something the recipient did or has: an order, an account, a
    /// reminder.
    #[default]
    Utility,
    /// Promotion.
    Marketing,
}

impl Category {
    /// The word providers write it with (`UTILITY`), as
    /// [`RemoteTemplate::category`] carries it.
    #[cfg(any(feature = "meta", feature = "testing"))]
    pub(crate) fn word(self) -> &'static str {
        match self {
            Category::Utility => "UTILITY",
            Category::Marketing => "MARKETING",
        }
    }
}

/// A template to submit for approval: its body uses named variables, each
/// given an example, as providers require.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewTemplate {
    /// Its name.
    pub name: String,
    /// Its language, as the provider names it (`en_US`).
    pub language: String,
    /// What it is for.
    pub category: Category,
    /// Its body, with `{{variable}}` placeholders.
    pub body: String,
    /// An example value of each variable the body uses, by name.
    pub examples: Vec<(String, String)>,
}

impl NewTemplate {
    /// A [`Category::Utility`] template with no examples yet.
    pub fn new(
        name: impl Into<String>,
        language: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            language: language.into(),
            category: Category::default(),
            body: body.into(),
            examples: Vec::new(),
        }
    }

    /// The template, in `category`.
    pub fn category(mut self, category: Category) -> Self {
        self.category = category;
        self
    }

    /// The template, with `example` as the example value of `variable`.
    pub fn example(mut self, variable: impl Into<String>, example: impl Into<String>) -> Self {
        self.examples.push((variable.into(), example.into()));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remote_template_is_sent_with_the_variables_its_body_uses() {
        let remote = RemoteTemplate {
            id: "1".into(),
            name: "order_ready".into(),
            language: "en_US".into(),
            status: "APPROVED".into(),
            category: None,
            body: "Order {{order}} is ready, {{name}}. Bye {{name}}.".into(),
            rejected_reason: None,
        };
        let template = remote.template();
        assert_eq!(template.name, "order_ready");
        assert_eq!(template.language.as_deref(), Some("en_US"));
        assert_eq!(template.variables, vec!["order", "name"]);
    }

    #[test]
    fn a_new_template_is_a_utility_unless_told() {
        let t = NewTemplate::new("n", "en_US", "{{a}}").example("a", "x");
        assert_eq!(t.category, Category::Utility);
        assert_eq!(t.examples, vec![("a".to_string(), "x".to_string())]);
        assert_eq!(
            t.category(Category::Marketing).category,
            Category::Marketing
        );
    }
}
