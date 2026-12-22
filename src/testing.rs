//! A provider for the tests of an application that sends: [`Recorder`] is a
//! [`Mailer`], a [`WhatsApp`], a [`Chat`], a [`TemplateCatalog`] and a
//! [`SettingsCheck`] at once. It keeps every message it takes, by channel,
//! the templates it holds and those submitted to it, and answers as the test
//! scripts it: it takes everything until told otherwise.
//!
//! A test hands the application an `Arc<Recorder>` wherever it holds an
//! `Arc<dyn Mailer>` (or any other channel), scripts what the provider does
//! with [`Recorder::when`] (a channel's sends) and [`Recorder::when_asked`]
//! (the catalogue and the check), and reads what it was handed afterwards.
//!
//! ```
//! use magic_channels::testing::{Channel, Recorder};
//! use magic_channels::{Body, Mailer, Message, SendError, WhatsApp};
//! use std::sync::Arc;
//!
//! # #[tokio::main(flavor = "current_thread")]
//! # async fn main() {
//! let provider = Arc::new(Recorder::new());
//! let mailer: Arc<dyn Mailer> = provider.clone();
//! let whatsapp: Arc<dyn WhatsApp> = provider.clone();
//!
//! // The email provider fails once, then takes; WhatsApp cannot be reached.
//! provider
//!     .when(Channel::Email)
//!     .once()
//!     .refuse(SendError::Failed("HTTP 503 Service Unavailable".into()));
//! provider
//!     .when(Channel::WhatsApp)
//!     .refuse(SendError::Unreachable("connection refused".into()));
//!
//! let hello = Message::new("ana@example.com", Body::text("Hi {{name}}").subject("Hi"))
//!     .with("name", "Ana");
//! assert!(mailer.send(&hello).await.unwrap_err().is_transient());
//! assert_eq!(mailer.send(&hello).await, Ok(()));
//! assert!(whatsapp.send(&Message::new("+15550100", Body::text("Hi"))).await.is_err());
//!
//! let sent = provider.sent_on(Channel::Email);
//! assert_eq!(sent.len(), 1);
//! assert_eq!(sent[0].rendered().unwrap().text, "Hi Ana");
//! assert!(provider.sent_on(Channel::WhatsApp).is_empty());
//! # }
//! ```
//!
//! What the recorder takes it takes as it is handed: it renders nothing and
//! checks nothing a real provider would, so a test of what a message says
//! reads it with [`Sent::rendered`], which fills it as a provider does.

use crate::{
    async_trait, Body, Chat, Content, Mailer, Message, NewTemplate, RemoteTemplate, SendError,
    SettingsCheck, TemplateCatalog, WhatsApp,
};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The channel a message is sent through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Channel {
    /// [`Mailer::send`].
    Email,
    /// [`WhatsApp::send`].
    WhatsApp,
    /// [`Chat::post`].
    Chat,
}

/// What a [`Recorder`] is asked besides a send, which
/// [`Recorder::when_asked`] scripts: none has a recipient.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Call {
    /// [`TemplateCatalog::list`].
    List,
    /// [`TemplateCatalog::create`].
    Create,
    /// [`SettingsCheck::check`].
    Check,
}

/// What a rule answers: a channel's sends, or another call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    Send(Channel),
    Asked(Call),
}

/// A message the recorder took, and the channel it took it through.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Sent {
    /// The channel it was sent through.
    pub channel: Channel,
    /// The message, as the application handed it.
    pub message: Message,
}

impl Sent {
    /// Its body as its recipient reads it, every variable filled with the
    /// message's value: [`SendError::Invalid`] for a message whose content is
    /// a template, or that lacks a variable's value.
    pub fn rendered(&self) -> Result<Body, SendError> {
        match &self.message.content {
            Content::Body(body) => body.render(&self.message.variables),
            Content::Template(template) => Err(SendError::Invalid(format!(
                "the message is the template `{}`, not a body",
                template.name
            ))),
        }
    }

    /// The value the message gives the variable `name`.
    pub fn variable(&self, name: &str) -> Option<&str> {
        self.message.variables.get(name).map(String::as_str)
    }
}

/// One provider of every channel, for tests: it keeps what it takes and
/// answers as scripted. Shared as an `Arc<Recorder>`, which is every
/// channel's `Arc<dyn …>`.
///
/// - A message sent is answered by the newest script for its channel and
///   recipient ([`Recorder::when`]); without one it is taken, and kept in
///   [`sent`](Recorder::sent). The catalogue and the check are scripted with
///   [`Recorder::when_asked`].
/// - [`list`](TemplateCatalog::list) gives the templates the recorder holds
///   ([`hold`](Recorder::hold)); [`create`](TemplateCatalog::create) keeps
///   the template submitted ([`created`](Recorder::created)) and holds it as
///   Meta lists one it has not approved yet — `PENDING`, its id
///   `created-<n>`, the n-th taken since the recorder was made.
/// - [`check`](SettingsCheck::check) takes the settings;
///   [`checks`](Recorder::checks) counts every check asked, answered or not.
#[derive(Debug, Default)]
pub struct Recorder {
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct State {
    rules: Vec<Rule>,
    sent: Vec<Sent>,
    templates: Vec<RemoteTemplate>,
    created: Vec<NewTemplate>,
    /// How many templates were ever created: what an id is numbered by,
    /// which [`Recorder::forget`] does not reset.
    ids: usize,
    checks: usize,
}

impl State {
    /// Holds `template` after every other, in place of one of the same name
    /// and language.
    fn hold(&mut self, template: RemoteTemplate) {
        self.templates
            .retain(|t| t.name != template.name || t.language != template.language);
        self.templates.push(template);
    }
}

#[derive(Debug)]
struct Rule {
    key: Key,
    to: Option<String>,
    /// How many calls it still answers; `None`, every one.
    left: Option<usize>,
    answer: Answer,
}

#[derive(Debug, Clone)]
enum Answer {
    Take,
    Refuse(SendError),
    Hang,
}

impl Rule {
    fn answers(&self, key: Key, to: Option<&str>) -> bool {
        self.key == key && self.to.as_deref().is_none_or(|own| Some(own) == to)
    }
}

impl Recorder {
    /// A recorder that takes everything, holds no template and has kept
    /// nothing.
    pub fn new() -> Self {
        Self::default()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Scripts how the recorder answers the sends of `channel` from now on:
    /// what the script ends with ([`SendScript::take`],
    /// [`SendScript::refuse`], [`SendScript::hang`]) answers every send, or
    /// only those to a recipient ([`SendScript::to`]), or only the next few
    /// ([`SendScript::times`]). The newest script that answers a call does;
    /// one whose calls are spent answers no more.
    pub fn when(&self, channel: Channel) -> SendScript<'_> {
        SendScript(self.script(Key::Send(channel)))
    }

    /// Scripts how the recorder answers `call` — the catalogue's listing or
    /// creation, or the check — from now on, as [`when`](Recorder::when)
    /// does a send's; none has a recipient to narrow it to.
    ///
    /// ```compile_fail
    /// use magic_channels::testing::{Call, Recorder};
    /// use magic_channels::SendError;
    ///
    /// Recorder::new().when_asked(Call::Check).to("ana@example.com").refuse(SendError::Timeout);
    /// ```
    pub fn when_asked(&self, call: Call) -> Script<'_> {
        self.script(Key::Asked(call))
    }

    fn script(&self, key: Key) -> Script<'_> {
        Script {
            recorder: self,
            key,
            to: None,
            times: None,
        }
    }

    /// Holds `template`, as [`list`](TemplateCatalog::list) gives it: after
    /// every template held, in place of one of the same name and language.
    pub fn hold(&self, template: RemoteTemplate) {
        self.state().hold(template);
    }

    /// Holds `templates` and no other, at once: a provider that dropped
    /// those it no longer lists.
    pub fn hold_only(&self, templates: impl IntoIterator<Item = RemoteTemplate>) {
        let mut state = self.state();
        state.templates.clear();
        templates.into_iter().for_each(|t| state.hold(t));
    }

    /// The templates the recorder holds, in the order it lists them.
    pub fn templates(&self) -> Vec<RemoteTemplate> {
        self.state().templates.clone()
    }

    /// Every message the recorder took, in the order it took them.
    pub fn sent(&self) -> Vec<Sent> {
        self.state().sent.clone()
    }

    /// Every message the recorder took through `channel`, in order.
    pub fn sent_on(&self, channel: Channel) -> Vec<Sent> {
        let state = self.state();
        state
            .sent
            .iter()
            .filter(|s| s.channel == channel)
            .cloned()
            .collect()
    }

    /// Every template submitted that the recorder took, in order.
    pub fn created(&self) -> Vec<NewTemplate> {
        self.state().created.clone()
    }

    /// How many times the settings were checked, whatever the answer.
    pub fn checks(&self) -> usize {
        self.state().checks
    }

    /// Forgets the messages taken, the templates submitted and the checks
    /// counted, so what follows is read on its own; the scripts and the
    /// templates held stay.
    pub fn forget(&self) {
        let mut state = self.state();
        state.sent.clear();
        state.created.clear();
        state.checks = 0;
    }

    /// The answer of the newest rule that answers `key`, spending it; a
    /// take without one.
    fn answer(&self, key: Key, to: Option<&str>) -> Answer {
        let mut state = self.state();
        let Some(at) = state.rules.iter().rposition(|r| r.answers(key, to)) else {
            return Answer::Take;
        };
        let rule = &mut state.rules[at];
        let answer = rule.answer.clone();
        if let Some(left) = &mut rule.left {
            *left -= 1;
            if *left == 0 {
                state.rules.remove(at);
            }
        }
        answer
    }

    /// Answers `key`; `taken` is what a take does.
    async fn answered<T>(
        &self,
        key: Key,
        to: Option<&str>,
        taken: impl FnOnce(&mut State) -> T,
    ) -> Result<T, SendError> {
        match self.answer(key, to) {
            Answer::Take => Ok(taken(&mut self.state())),
            Answer::Refuse(error) => Err(error),
            Answer::Hang => std::future::pending().await,
        }
    }

    async fn take(&self, channel: Channel, message: &Message) -> Result<(), SendError> {
        self.answered(Key::Send(channel), Some(message.to.as_str()), |state| {
            state.sent.push(Sent {
                channel,
                message: message.clone(),
            });
        })
        .await
    }
}

/// How a [`Recorder`] answers a channel's sends, being scripted: it ends
/// with what it answers. Made by [`Recorder::when`]; a script not ended
/// scripts nothing.
#[derive(Debug)]
#[must_use = "a script answers nothing until it ends with take, refuse or hang"]
pub struct SendScript<'a>(Script<'a>);

impl SendScript<'_> {
    /// Only messages to `recipient`, as the message names them.
    pub fn to(mut self, recipient: impl Into<String>) -> Self {
        self.0.to = Some(recipient.into());
        self
    }

    /// Only the next `n` sends it answers: none, for `0`.
    pub fn times(self, n: usize) -> Self {
        Self(self.0.times(n))
    }

    /// Only the next send it answers.
    pub fn once(self) -> Self {
        self.times(1)
    }

    /// Takes each send, as the recorder does unscripted: what undoes an
    /// earlier script.
    pub fn take(self) {
        self.0.take();
    }

    /// Answers each send with `error`; the message is not kept.
    pub fn refuse(self, error: SendError) {
        self.0.refuse(error);
    }

    /// Never answers: a provider that does not answer in time, which the
    /// caller's timeout gives up on.
    pub fn hang(self) {
        self.0.hang();
    }
}

/// How a [`Recorder`] answers a [`Call`], being scripted: it ends with what
/// it answers. Made by [`Recorder::when_asked`]; a script not ended scripts
/// nothing.
#[derive(Debug)]
#[must_use = "a script answers nothing until it ends with take, refuse or hang"]
pub struct Script<'a> {
    recorder: &'a Recorder,
    key: Key,
    to: Option<String>,
    times: Option<usize>,
}

impl Script<'_> {
    /// Only the next `n` calls it answers: none, for `0`.
    pub fn times(mut self, n: usize) -> Self {
        self.times = Some(n);
        self
    }

    /// Only the next call it answers.
    pub fn once(self) -> Self {
        self.times(1)
    }

    /// Takes each call, as the recorder does unscripted: what undoes an
    /// earlier script.
    pub fn take(self) {
        self.answer(Answer::Take);
    }

    /// Answers each call with `error`.
    pub fn refuse(self, error: SendError) {
        self.answer(Answer::Refuse(error));
    }

    /// Never answers: a provider that does not answer in time, which the
    /// caller's timeout gives up on.
    pub fn hang(self) {
        self.answer(Answer::Hang);
    }

    fn answer(self, answer: Answer) {
        if self.times == Some(0) {
            return;
        }
        self.recorder.state().rules.push(Rule {
            key: self.key,
            to: self.to,
            left: self.times,
            answer,
        });
    }
}

#[async_trait]
impl Mailer for Recorder {
    async fn send(&self, message: &Message) -> Result<(), SendError> {
        self.take(Channel::Email, message).await
    }
}

#[async_trait]
impl WhatsApp for Recorder {
    async fn send(&self, message: &Message) -> Result<(), SendError> {
        self.take(Channel::WhatsApp, message).await
    }
}

#[async_trait]
impl Chat for Recorder {
    async fn post(&self, message: &Message) -> Result<(), SendError> {
        self.take(Channel::Chat, message).await
    }
}

#[async_trait]
impl TemplateCatalog for Recorder {
    async fn list(&self) -> Result<Vec<RemoteTemplate>, SendError> {
        self.answered(Key::Asked(Call::List), None, |state| {
            state.templates.clone()
        })
        .await
    }

    async fn create(&self, template: NewTemplate) -> Result<RemoteTemplate, SendError> {
        self.answered(Key::Asked(Call::Create), None, |state| {
            state.ids += 1;
            let created = RemoteTemplate {
                id: format!("created-{}", state.ids),
                name: template.name.clone(),
                language: template.language.clone(),
                status: "PENDING".into(),
                category: Some(template.category.word().into()),
                body: template.body.clone(),
                rejected_reason: None,
            };
            state.created.push(template);
            state.hold(created.clone());
            created
        })
        .await
    }
}

#[async_trait]
impl SettingsCheck for Recorder {
    async fn check(&self) -> Result<(), SendError> {
        self.state().checks += 1;
        self.answered(Key::Asked(Call::Check), None, |_| ()).await
    }
}
