use crate::SendError;
use std::collections::BTreeMap;

/// The values a message fills its template or its body with, by variable name.
pub type Variables = BTreeMap<String, String>;

/// A message to one recipient: what it says, and the values of the variables
/// that says it with.
///
/// The recipient is whatever the channel addresses: an email address for a
/// [`Mailer`](crate::Mailer), a phone number in E.164 (`+15550100`) for
/// [`WhatsApp`](crate::WhatsApp), a channel for [`Chat`](crate::Chat).
///
/// ```
/// use magic_channels::{Body, Message, Template};
///
/// let mail = Message::new("ana@example.com", Body::text("Hello {{name}}").subject("Hi"))
///     .with("name", "Ana");
/// let whatsapp = Message::new("+15550100", Template::new("order_ready").language("en_US").uses(["order"]))
///     .with("order", "A-1042");
/// # let _ = (mail, whatsapp);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Message {
    /// Who it goes to.
    pub to: String,
    /// What it says.
    pub content: Content,
    /// The value of each variable the content uses.
    pub variables: Variables,
    /// The caller's own reference for the message, handed to the provider
    /// with it and given back in each [`DeliveryUpdate`](crate::DeliveryUpdate)
    /// about it, where the provider carries one.
    pub reference: Option<String>,
}

/// What a message says: a template the provider holds, or a body written here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// A template the provider holds (an approved WhatsApp template), which
    /// the provider fills with the message's variables.
    Template(Template),
    /// Text written by the caller, filled here with the message's variables
    /// before it is sent.
    Body(Body),
}

/// A template the provider holds, by name.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Template {
    /// The provider's name of the template (for Zoho, its key or its alias).
    pub name: String,
    /// Its language, as the provider names it (`en_US`), where the provider
    /// needs one.
    pub language: Option<String>,
    /// The variables it uses: a send gives the provider these, and only
    /// these, from the message's.
    pub variables: Vec<String>,
}

impl Template {
    /// The template `name`, with no language and no variables.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            language: None,
            variables: Vec::new(),
        }
    }

    /// The template in `language`.
    pub fn language(mut self, language: impl Into<String>) -> Self {
        self.language = Some(language.into());
        self
    }

    /// The template, using `variables`.
    pub fn uses<I, S>(mut self, variables: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.variables = variables.into_iter().map(Into::into).collect();
        self
    }
}

/// Text written by the caller, with `{{variable}}` placeholders.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Body {
    /// The subject, for a channel that has one (email).
    pub subject: Option<String>,
    /// The text.
    pub text: String,
    /// The text as HTML, for a channel that takes it (email).
    pub html: Option<String>,
}

impl Body {
    /// A body of `text` alone.
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            subject: None,
            text: text.into(),
            html: None,
        }
    }

    /// The body, with `subject`.
    pub fn subject(mut self, subject: impl Into<String>) -> Self {
        self.subject = Some(subject.into());
        self
    }

    /// The body, with an HTML version.
    pub fn html(mut self, html: impl Into<String>) -> Self {
        self.html = Some(html.into());
        self
    }

    /// The body with every variable replaced by its value from `variables`;
    /// in the HTML, each value is escaped. A variable without a value is
    /// [`SendError::Invalid`].
    pub fn render(&self, variables: &Variables) -> Result<Body, SendError> {
        Ok(Body {
            subject: self
                .subject
                .as_deref()
                .map(|s| render(s, variables))
                .transpose()?,
            text: render(&self.text, variables)?,
            html: self
                .html
                .as_deref()
                .map(|h| fill(h, variables, escape_html))
                .transpose()?,
        })
    }
}

impl From<Body> for Content {
    fn from(body: Body) -> Self {
        Content::Body(body)
    }
}

impl From<Template> for Content {
    fn from(template: Template) -> Self {
        Content::Template(template)
    }
}

impl Message {
    /// A message to `to` saying `content`, with no variables yet.
    pub fn new(to: impl Into<String>, content: impl Into<Content>) -> Self {
        Self {
            to: to.into(),
            content: content.into(),
            variables: Variables::new(),
            reference: None,
        }
    }

    /// The message, with the caller's `reference` for it: Zoho takes up to
    /// 100 characters, Meta up to 512, and a longer one is
    /// [`SendError::Invalid`] at the send, as a blank one is.
    pub fn reference(mut self, reference: impl Into<String>) -> Self {
        self.reference = Some(reference.into());
        self
    }

    /// The message, with the variable `name` set to `value`.
    pub fn with(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.variables.insert(name.into(), value.into());
        self
    }

    /// The variables of `used` the message has no value for: none, when it
    /// can be sent with a template using them.
    pub fn missing(&self, used: &[String]) -> Vec<String> {
        used.iter()
            .filter(|v| !self.variables.contains_key(*v))
            .cloned()
            .collect()
    }

    /// The recipient, trimmed, or [`SendError::Invalid`] when there is none.
    #[cfg(any(feature = "zoho", feature = "meta", feature = "mattermost"))]
    pub(crate) fn recipient(&self) -> Result<&str, SendError> {
        match self.to.trim() {
            "" => Err(SendError::Invalid("a message needs a recipient".into())),
            to => Ok(to),
        }
    }

    /// The caller's reference, or [`SendError::Invalid`] when it is blank
    /// or longer than the `most` characters the provider keeps.
    #[cfg(any(feature = "zoho", feature = "meta"))]
    pub(crate) fn reference_within(&self, most: usize) -> Result<Option<&str>, SendError> {
        match self.reference.as_deref() {
            Some(r) if r.trim().is_empty() => {
                Err(SendError::Invalid("a reference cannot be blank".into()))
            }
            Some(r) if r.chars().count() > most => Err(SendError::Invalid(format!(
                "a reference is at most {most} characters"
            ))),
            reference => Ok(reference),
        }
    }

    /// The values `template` is sent with — those of the variables it uses,
    /// in its order, and no other — or [`SendError::Invalid`] naming those
    /// the message lacks.
    #[cfg(any(test, feature = "zoho", feature = "meta"))]
    pub(crate) fn values_for(
        &self,
        template: &Template,
    ) -> Result<Vec<(String, String)>, SendError> {
        template
            .variables
            .iter()
            .map(|v| {
                self.variables
                    .get(v)
                    .map(|value| (v.clone(), value.clone()))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| unfilled(&self.missing(&template.variables)))
    }
}

/// The variables `text` uses, in the order they first appear, each once:
/// whatever stands between double braces, trimmed — `{{name}}` is `name`, a
/// positional `{{1}}` is `1`, and `{{ Name }}` is `Name`. A `{{` never
/// closed ends the search.
pub fn variables_of(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for name in placeholders(text).filter_map(|piece| piece.variable()) {
        if !found.iter().any(|f| f == name) {
            found.push(name.to_string());
        }
    }
    found
}

/// `text` with every variable replaced by its value from `variables`; a
/// variable without a value is [`SendError::Invalid`], naming every one
/// missing.
///
/// A value is inserted as it is, never read for placeholders itself: text
/// that must keep a literal `{{` — relayed from elsewhere, say — goes in as
/// the value of a variable (`Body::text("{{text}}")` with `text` set to it).
///
/// ```
/// use magic_channels::{render, Variables};
///
/// let variables = Variables::from([("name".to_string(), "Ana".to_string())]);
/// assert_eq!(render("Hello {{ name }}", &variables).unwrap(), "Hello Ana");
/// assert!(render("Hello {{surname}}", &variables).is_err());
/// ```
pub fn render(text: &str, variables: &Variables) -> Result<String, SendError> {
    fill(text, variables, str::to_string)
}

fn fill(
    text: &str,
    variables: &Variables,
    value_of: fn(&str) -> String,
) -> Result<String, SendError> {
    let mut out = String::with_capacity(text.len());
    let mut missing: Vec<String> = Vec::new();
    for piece in placeholders(text) {
        match piece {
            Piece::Text(t) => out.push_str(t),
            Piece::Variable(name) => match variables.get(name) {
                Some(value) => out.push_str(&value_of(value)),
                None if missing.iter().any(|m| m == name) => {}
                None => missing.push(name.to_string()),
            },
        }
    }
    if missing.is_empty() {
        Ok(out)
    } else {
        Err(unfilled(&missing))
    }
}

fn unfilled(missing: &[String]) -> SendError {
    let names: Vec<String> = missing.iter().map(|m| format!("`{m}`")).collect();
    SendError::Invalid(format!("no value for {}", names.join(", ")))
}

/// `text` safe to place in HTML, as text or as an attribute's quoted value:
/// `&`, `<`, `>`, `"` and `'` written as `&amp;`, `&lt;`, `&gt;`, `&quot;`
/// and `&#39;`, everything else as it is. What [`Body::render`] escapes each
/// value in a body's HTML with, for a caller writing HTML of its own around
/// a body.
///
/// ```
/// use magic_channels::escape_html;
///
/// assert_eq!(escape_html(r#"<b>Ana & "Bo"</b>"#), "&lt;b&gt;Ana &amp; &quot;Bo&quot;&lt;/b&gt;");
/// ```
pub fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Whether `text`, trimmed, starts or ends with a variable, as
/// [`variables_of`] reads one: an unclosed `{{` or a stray `}}` is text.
#[cfg(feature = "meta")]
pub(crate) fn variable_at_edge(text: &str) -> bool {
    let mut pieces = placeholders(text.trim()).peekable();
    let first = pieces.peek().is_some_and(|p| p.variable().is_some());
    first || pieces.last().is_some_and(|p| p.variable().is_some())
}

enum Piece<'a> {
    Text(&'a str),
    Variable(&'a str),
}

impl<'a> Piece<'a> {
    fn variable(&self) -> Option<&'a str> {
        match self {
            Piece::Variable(name) => Some(name),
            Piece::Text(_) => None,
        }
    }
}

/// `text` cut into literal text and `{{variable}}` placeholders.
fn placeholders(text: &str) -> impl Iterator<Item = Piece<'_>> {
    let mut rest = text;
    let mut pending: Option<Piece<'_>> = None;
    std::iter::from_fn(move || {
        if let Some(piece) = pending.take() {
            return Some(piece);
        }
        if rest.is_empty() {
            return None;
        }
        let Some(start) = rest.find("{{") else {
            return Some(Piece::Text(std::mem::take(&mut rest)));
        };
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else {
            return Some(Piece::Text(std::mem::take(&mut rest)));
        };
        let before = &rest[..start];
        let variable = Piece::Variable(after[..end].trim());
        rest = &after[end + 2..];
        if before.is_empty() {
            Some(variable)
        } else {
            pending = Some(variable);
            Some(Piece::Text(before))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variables(pairs: &[(&str, &str)]) -> Variables {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn a_body_names_its_variables_once_in_order() {
        let body = "Order {{order}}: {{ item }} for {{name}}, {{order}} on {{date}}.";
        assert_eq!(variables_of(body), vec!["order", "item", "name", "date"]);
        assert_eq!(variables_of("{{1}} and {{2}}"), vec!["1", "2"]);
        assert!(variables_of("no variables").is_empty());
    }

    /// Anything between double braces is a variable, so a misspelt one is
    /// refused rather than sent as text.
    #[test]
    fn a_misspelt_variable_is_one_no_message_fills() {
        let found = variables_of("Hello {{Name}}, {{a-b}} and {{ }}");
        assert_eq!(found, vec!["Name", "a-b", ""]);
        let message = Message::new("ana@example.com", Body::text("")).with("name", "Ana");
        assert!(!message.missing(&found).is_empty());
    }

    #[test]
    fn only_the_variables_a_message_has_fill_a_template() {
        let message = Message::new("+15550100", Template::new("t"))
            .with("date_label", "pickup date")
            .with("date", "2026-12-10");
        assert!(message
            .missing(&variables_of("{{date_label}}: {{date}}"))
            .is_empty());
        assert!(message.missing(&[]).is_empty());
        assert_eq!(message.missing(&variables_of("{{1}} {{date}}")), vec!["1"]);
    }

    #[test]
    fn a_send_fills_only_what_its_template_uses() {
        let message = Message::new("+15550100", Template::new("t"))
            .with("order", "A-1042")
            .with("name", "Ana")
            .with("item", "Widgets")
            .with("date", "2026-12-10")
            .with("date_label", "pickup date");
        let template = Template::new("t").uses(["date", "order"]);
        assert_eq!(
            message.values_for(&template).unwrap(),
            vec![
                ("date".to_string(), "2026-12-10".to_string()),
                ("order".to_string(), "A-1042".to_string())
            ]
        );
        let unfilled = Template::new("t").uses(["date", "code", "pin"]);
        assert_eq!(
            message.values_for(&unfilled).unwrap_err(),
            SendError::Invalid("no value for `code`, `pin`".into())
        );
    }

    #[test]
    fn a_literal_placeholder_goes_in_as_a_value() {
        let vars = variables(&[("text", "helm says {{ .Values.image }}")]);
        assert_eq!(
            render("{{text}}", &vars).unwrap(),
            "helm says {{ .Values.image }}"
        );
    }

    #[test]
    fn a_message_is_built_from_its_parts() {
        let message = Message::new(
            "+15550100",
            Template::new("order_ready")
                .language("en_US")
                .uses(["order"]),
        )
        .with("order", "A-1042")
        .with("order", "A-1043");
        assert_eq!(message.to, "+15550100");
        assert_eq!(
            message.content,
            Content::Template(Template {
                name: "order_ready".into(),
                language: Some("en_US".into()),
                variables: vec!["order".into()],
            })
        );
        assert_eq!(message.variables, variables(&[("order", "A-1043")]));
    }

    #[test]
    fn rendering_replaces_every_variable_with_its_value() {
        let vars = variables(&[("name", "Ana"), ("order", "A-1042")]);
        assert_eq!(
            render("Hi {{name}}, order {{ order }} is ready, {{name}}.", &vars).unwrap(),
            "Hi Ana, order A-1042 is ready, Ana."
        );
        assert_eq!(render("{{name}}", &vars).unwrap(), "Ana");
        assert_eq!(render("", &vars).unwrap(), "");
        assert_eq!(render("no variables", &vars).unwrap(), "no variables");
    }

    #[test]
    fn rendering_leaves_an_unclosed_brace_as_text() {
        let vars = variables(&[("name", "Ana")]);
        assert_eq!(render("{{name}} {{oops", &vars).unwrap(), "Ana {{oops");
        assert_eq!(render("a } b {", &vars).unwrap(), "a } b {");
    }

    #[test]
    fn rendering_names_every_variable_without_a_value_once() {
        let err = render("{{a}} {{name}} {{b}} {{a}}", &variables(&[("name", "Ana")]))
            .expect_err("missing values");
        assert_eq!(err, SendError::Invalid("no value for `a`, `b`".into()));
        assert!(!err.is_transient());
    }

    #[test]
    fn escaping_writes_the_five_html_characters_and_keeps_the_rest() {
        assert_eq!(escape_html("&<>\"'"), "&amp;&lt;&gt;&quot;&#39;");
        assert_eq!(escape_html(""), "");
        assert_eq!(escape_html("Acme <SA>"), "Acme &lt;SA&gt;");
        assert_eq!(escape_html("año, 1 € y\nfin"), "año, 1 € y\nfin");
        assert_eq!(escape_html("&amp;"), "&amp;amp;");
    }

    #[test]
    fn a_body_renders_its_subject_text_and_escaped_html() {
        let body = Body::text("Hi {{name}}")
            .subject("For {{name}}")
            .html("<p>Hi {{name}}</p>");
        let rendered = body
            .render(&variables(&[("name", "<Ana & \"Bo\">")]))
            .unwrap();
        assert_eq!(rendered.subject.as_deref(), Some("For <Ana & \"Bo\">"));
        assert_eq!(rendered.text, "Hi <Ana & \"Bo\">");
        assert_eq!(
            rendered.html.as_deref(),
            Some("<p>Hi &lt;Ana &amp; &quot;Bo&quot;&gt;</p>")
        );
        assert!(Body::text("{{x}}").render(&Variables::new()).is_err());
    }
}
