# magic_channels

Send email, WhatsApp and chat messages through interchangeable providers.

A channel is a trait — `Mailer`, `WhatsApp`, `Chat` — and a provider is a
type that implements it, behind a cargo feature. Code that sends holds an
`Arc<dyn Mailer>` and never learns which provider carries it, so changing
provider is configuration, not code.

- **One message shape for every channel.** A `Message` is a recipient, its
  content — a `Template` the provider holds, or a `Body` written here with
  `{{variable}}` placeholders — and a map of variable values. A variable
  without a value is refused before anything is sent, never sent as text.
- **Every failure says whether to try again.** `SendError::is_transient` is
  true only when the provider answered that it failed or is busy (a 5xx, a
  429): the message did not go. A timeout never is — the provider may have
  sent it, and would send it twice.
- **Every send is bounded.** Each provider gives up after its timeout (10 s
  unless told), so a slow provider never holds the caller.
- **The caller owns configuration.** Keys, senders, hosts and timeouts are
  handed to each provider's builder. The crate reads no environment variable
  and no file, so one process can hold a provider per account, each with its
  own settings.
- **Secrets stay secret.** A provider's `Debug` never prints its key.
- **What comes back is checked first.** A provider's webhook — how a
  message fared, what a customer wrote back — is read only once its
  signature is the provider's, compared in constant time, and only up to a
  bounded size.

| Feature      | Provider                                   | Channels                                  |
| ------------ | ------------------------------------------ | ----------------------------------------- |
| `zoho`       | `zoho::ZohoMail`, `zoho::ZohoWhatsApp`, `zoho::ZohoWebhook` | email (ZeptoMail or Zoho CPaaS), WhatsApp templates (Zoho CPaaS); delivery status |
| `meta`       | `meta::MetaWhatsApp`, `meta::MetaWebhook`  | WhatsApp (Cloud API), and its `TemplateCatalog`; delivery status and inbound messages |
| `mattermost` | `mattermost::Mattermost`                   | chat                                      |
| `testing`    | `testing::Recorder`                        | every channel, for an application's tests: keeps what it is handed, answers as scripted |

No feature is on by default. With none, the crate is the traits, the
message, the templates' rendering, `Disabled` and `Refusing` — enough to
write a provider of your own.

```toml
[dependencies]
magic_channels = { version = "0.4", features = ["zoho", "meta"] }
```

## Sending

```rust
use magic_channels::meta::MetaWhatsApp;
use magic_channels::zoho::ZohoMail;
use magic_channels::{Body, Mailer, Message, SendError, Template, WhatsApp};
use std::sync::Arc;
use std::time::Duration;

/// Sends both; a WhatsApp message the provider failed to take is kept in
/// `retry_later`.
async fn notify(
    mail_key: String,
    whatsapp_token: String,
    retry_later: &mut Vec<Message>,
) -> Result<(), SendError> {
    let mailer: Arc<dyn Mailer> = Arc::new(
        ZohoMail::builder(mail_key, "orders@example.com")
            .from_name("Example orders")
            .timeout(Duration::from_secs(5))
            .build()?,
    );
    let whatsapp: Arc<dyn WhatsApp> =
        Arc::new(MetaWhatsApp::builder(whatsapp_token, "<phone number id>").build()?);

    let mail = Message::new(
        "ana@example.com",
        Body::text("Your order {{order}} is ready.")
            .subject("Order {{order}}")
            .html("<p>Your order <b>{{order}}</b> is ready.</p>"),
    )
    .with("order", "A-1042");
    mailer.send(&mail).await?;

    let text = Message::new(
        "+15550100",
        Template::new("order_ready").language("en_US").uses(["order"]),
    )
    .with("order", "A-1042");
    match whatsapp.send(&text).await {
        Ok(()) => Ok(()),
        // The provider failed or is busy: the message did not go.
        Err(e) if e.is_transient() => {
            retry_later.push(text);
            Ok(())
        }
        // Refused, misconfigured, invalid — or a timeout, which may have
        // gone: asking again would not help, or would send it twice.
        Err(e) => Err(e),
    }
}
```

A `Body` is rendered here: every `{{name}}` in its subject, text and HTML is
replaced by the message's value of `name` (escaped, in the HTML, with
`escape_html`, public for a caller writing HTML of its own around a body). A
`Template` is the provider's: the message gives it the values of the
variables it `uses`, and only those. `render`, `variables_of` and
`Message::missing` are public for a caller that wants to check a template
before saving it.

A value is inserted as it is and never read for placeholders, so text that
must keep a literal `{{` — relayed from somewhere else — goes in as a value:
`Body::text("{{text}}")`, with `text` set to it.

`Disabled` implements every channel and refuses every send as
`NotConfigured`: what a channel is when it is switched off, so a message is
refused and kept rather than lost. `Refusing::because(error)` refuses with
an error of the caller's instead — a channel whose settings could not give
it a provider, each message refused with why (a secret missing, a template
gone).

### Checking settings

Every sender is a `SettingsCheck`: `check` asks the provider whether it
takes the settings the sender was built with, and sends nothing — what an
application does when a channel's settings are saved, rather than learning
on the first message that a key was wrong.

```rust
use magic_channels::meta::MetaWhatsApp;
use magic_channels::{SendError, SettingsCheck};

/// Whether settings typed into a form may be saved: `Ok(true)` when Meta
/// took them, `Ok(false)` when it refused them.
async fn may_save(token: String, phone_number_id: String) -> Result<bool, SendError> {
    let whatsapp = MetaWhatsApp::builder(token, phone_number_id)
        .business_account("<business account id>")
        .build()?;
    match whatsapp.check().await {
        Ok(()) => Ok(true),
        // Meta refused the token, the number or the account.
        Err(SendError::Refused(_)) => Ok(false),
        // Meta could not say (failing, busy, silent, unreachable): the
        // settings are neither right nor wrong yet. A check sends nothing,
        // so asking again is safe.
        Err(e) => Err(e),
    }
}
```

| Provider                  | What `check` asks                                             |
| ------------------------- | ------------------------------------------------------------- |
| `meta::MetaWhatsApp`      | the phone number; given a business account, the account's numbers, refusing a number not among them |
| `zoho::ZohoMail`, `zoho::ZohoWhatsApp` | a request with a sender and no recipient, which nothing can send: Zoho checks the key before the request, so it refuses a key it does not know, and objects to the missing recipient for a key it takes. The key is checked; the sender only if Zoho checks it before the recipient |
| `mattermost::Mattermost`  | the bot's own user                                            |
| `Disabled`                | nothing: `NotConfigured`                                      |

A channel held as `Arc<dyn WhatsApp>` is checked through the same value
held as `Arc<dyn SettingsCheck>`: one provider, two views of it.

```rust
use magic_channels::meta::MetaWhatsApp;
use magic_channels::{SendError, SettingsCheck, WhatsApp};
use std::sync::Arc;

fn channel(token: String, number: String) -> Result<(Arc<dyn WhatsApp>, Arc<dyn SettingsCheck>), SendError> {
    let meta = Arc::new(MetaWhatsApp::builder(token, number).build()?);
    Ok((meta.clone(), meta))
}
```

### Template catalogue

Where the provider has an API for its templates — Meta's does — the
`TemplateCatalog` lists them and submits new ones for approval.
Each `RemoteTemplate` carries the provider's `status` of it (Meta's
`APPROVED`, `PENDING`, `REJECTED`…), so a caller can offer only the
approved ones; `RemoteTemplate::template` turns one into the `Template` a
message sends with, the variables read from its body.

Meta refuses a template whose name is not lowercase letters, digits and
underscores (512 at most), or whose body starts or ends with a variable:
`MetaWhatsApp`'s `create` refuses those as `Invalid` before asking Meta,
and `meta::check_template` says which rule a template breaks
(`TemplateRule::Name`, `TemplateRule::VariableAtEdge`), for an application
that checks a template, and names the field at fault, before it keeps it.

### Errors

| `SendError`     | Meaning                                                    | `is_transient` |
| --------------- | ---------------------------------------------------------- | -------------- |
| `NotConfigured` | a key, a sender or a host is missing, or a key or a host cannot be used; or the channel is off | no |
| `Invalid`       | the message cannot go as it is (a missing variable, a mail without a subject, content the channel does not carry) | no |
| `Refused`       | the provider answered no (a 4xx other than 429), or with something not acted on (a redirect) | no |
| `Failed`        | the provider failed or is busy (a 5xx, a 429, or a 4xx whose code says so, as Meta's rate limits do) | **yes** |
| `Timeout`       | no answer in time — it may have been sent                  | no             |
| `Unreachable`   | the provider could not be reached, or its answer read      | no             |

A `Refused` carries a `Refusal`: what the provider said (`said`), and what
it refused (`kind`) where the provider tells — `KeyUnknown`,
`SenderNotVerified`, `AccountNotApproved`, or `Other` — so an application
can word the refusal for a person instead of showing the provider's text.
Zoho tells all three; Meta tells a token it does not take (`KeyUnknown`),
the rest of its refusals are `Other`; Mattermost's are all `Other`.

```rust
use magic_channels::{RefusalKind, SendError};

fn for_a_person(err: &SendError) -> &'static str {
    match err.refusal().map(|refusal| refusal.kind) {
        Some(RefusalKind::SenderNotVerified) => "the sender is not verified",
        Some(RefusalKind::AccountNotApproved) => "the account is not approved yet",
        Some(RefusalKind::KeyUnknown) => "the key is not known",
        Some(_) => "the provider refused the message",
        None => "the message did not go",
    }
}
```

## Receiving

A provider tells how the messages sent fared, and brings the ones people
send in, through its webhook: a request to a URL the caller serves. The
crate serves nothing; the caller's HTTP server hands the request — its raw
body, byte for byte, and its headers — to the provider's webhook as a
`WebhookRequest`, and the webhook checks that it comes from the provider
before it reads the body.

- `DeliveryWebhook::parse_status` gives a `DeliveryUpdate` per message: its
  `DeliveryStatus` (`Sent`, `Delivered`, `Read`, `Failed`, with the
  provider's reason), its recipient, the account it went from, and the
  `reference` it was sent with — set with `Message::reference`, it is how an
  update is matched to what was sent.
- `InboundWebhook::parse_inbound` gives an `InboundMessage` per message
  sent in: who from, the account it reached, its text, the id of the button
  or list entry chosen, its `Attachment`s (the provider keeps the files; an
  attachment is its id), and the message it answers.

| Provider            | Checked with                          | `DeliveryWebhook` | `InboundWebhook` |
| ------------------- | ------------------------------------- | ----------------- | ---------------- |
| `meta::MetaWebhook` | `X-Hub-Signature-256`, the app secret | yes               | yes              |
| `zoho::ZohoWebhook` | `producer-signature`, the agent's authentication key | yes | no: Zoho has no webhook for messages sent in |
| Mattermost          | —                                     | no                | no               |

A provider that has no such webhook does not implement the trait, so asking
it is a compile error, not a failure at run time. `Disabled` implements both
and refuses with `WebhookError::NotConfigured`.

```rust
use magic_channels::meta::MetaWebhook;
use magic_channels::{DeliveryStatus, DeliveryWebhook, InboundWebhook, WebhookError, WebhookRequest};

/// What a receiver does with a request Meta posted: `headers` are its
/// headers, `body` its raw body. An error answers 4xx, and nothing in the
/// request was acted on.
fn receive(
    webhook: &MetaWebhook,
    headers: &[(String, String)],
    body: &[u8],
) -> Result<(), WebhookError> {
    let request = headers
        .iter()
        .fold(WebhookRequest::new(body), |r, (name, value)| r.header(name, value));
    for update in webhook.parse_status(&request)? {
        if update.status == DeliveryStatus::Failed {
            println!("{:?} failed: {:?}", update.reference, update.reason);
        }
    }
    for message in webhook.parse_inbound(&request)? {
        println!("{} wrote {:?}", message.from, message.text);
    }
    Ok(())
}
```

WhatsApp gives a Mexican mobile number with the `1` that once followed
the country code (`+5218112345678`); `MetaWebhookBuilder::mexico_as_dialled`
writes it as Mexico dials it now (`+528112345678`), for an application
that matches senders to the numbers it keeps. It is off unless asked.

Meta checks the URL before it posts to it: a `GET` with `hub.mode`,
`hub.verify_token` and `hub.challenge`, which
`MetaWebhook::verify_subscription` answers with the challenge when the
token is the one the webhook was built with.
[`examples/meta_webhook.rs`](examples/meta_webhook.rs) reads a request
saved to a file.

A provider retries a request not answered with a 2xx, and its updates can
arrive out of order: the same update or message can come twice, and its id
(and status) is what tells. A signature proves the request is the
provider's, not that it is new — Zoho's does not even cover the time it
carries.

## Testing an application that sends

The `testing` feature (for `[dev-dependencies]`) adds `testing::Recorder`:
one provider that is every channel — a `Mailer`, a `WhatsApp`, a `Chat`, a
`TemplateCatalog` and a `SettingsCheck` — handed to the application as any
other. It takes every message and keeps it, by channel, until a test
scripts otherwise with `when` (a channel's sends) or `when_asked` (the
catalogue, the check): refuse with an error, or hang (never answer, as a
provider the caller's timeout gives up on), for every such call, for the
next few only, or — a send's — for one recipient's messages only. The
newest script that answers a call does.

```rust
use magic_channels::testing::{Call, Channel, Recorder};
use magic_channels::{Body, Mailer, Message, Refusal, SendError, TemplateCatalog};
use std::sync::Arc;

async fn a_failed_mail_is_sent_again() {
    let provider = Arc::new(Recorder::new());
    provider
        .when(Channel::Email)
        .to("ana@example.com")
        .once()
        .refuse(SendError::Failed("HTTP 503 Service Unavailable".into()));
    provider
        .when_asked(Call::Create)
        .refuse(SendError::Refused(Refusal::other("no new templates")));

    let mailer: Arc<dyn Mailer> = provider.clone();
    let hello = Message::new("ana@example.com", Body::text("Hi {{name}}").subject("Hi"))
        .with("name", "Ana");
    assert!(mailer.send(&hello).await.unwrap_err().is_transient());
    mailer.send(&hello).await.unwrap();

    let sent = provider.sent_on(Channel::Email);
    assert_eq!(sent[0].rendered().unwrap().text, "Hi Ana");
    assert!(provider.list().await.unwrap().is_empty());
}
```

`hold` gives the catalogue templates to list; a template submitted is kept
(`created`) and listed `PENDING`. `checks` counts the settings checks, and
`forget` clears what was kept between two steps of a test.

## Adding a provider

A provider is a type that implements one or more of the channel traits.
Zoho is the worked example: [`src/zoho.rs`](src/zoho.rs) is the whole of it.

### In your own crate

Nothing in the crate needs to change: implement the trait, with
[`async-trait`](https://docs.rs/async-trait) (re-exported as
`magic_channels::async_trait`), and hold it as `Arc<dyn Mailer>` like any
other.

```rust
use magic_channels::{async_trait, Content, Mailer, Message, SendError, DEFAULT_TIMEOUT};

/// Email through a provider the crate does not carry.
struct MyMail {
    http: reqwest::Client,
    key: String,
}

impl MyMail {
    fn new(key: String) -> reqwest::Result<Self> {
        let http = reqwest::Client::builder().timeout(DEFAULT_TIMEOUT).build()?;
        Ok(Self { http, key })
    }
}

#[async_trait]
impl Mailer for MyMail {
    async fn send(&self, message: &Message) -> Result<(), SendError> {
        let Content::Body(body) = &message.content else {
            return Err(SendError::Invalid("this provider sends bodies only".into()));
        };
        let body = body.render(&message.variables)?;
        let response = self
            .http
            .post("https://mail.example.com/send")
            .bearer_auth(&self.key)
            .json(&serde_json::json!({ "to": message.to, "text": body.text }))
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    SendError::Timeout
                } else {
                    SendError::Unreachable(e.without_url().to_string())
                }
            })?;
        let status = response.status();
        if status.is_success() {
            Ok(())
        } else {
            Err(SendError::from_status(status.as_u16(), status.to_string()))
        }
    }
}
```

The rules every provider keeps, so a caller can swap one for another:

1. **Classify every failure the same way.** `SendError::from_status` turns
   an answer that is not a 2xx into `Failed` (a 5xx, a 429: the message did
   not go) or `Refused` (of `RefusalKind::Other`; `SendError::refused`
   names a kind the provider's answer tells). A timeout is `Timeout`,
   never `Failed`: the message may be out.
2. **Bound every request** with a timeout the caller can set
   (`DEFAULT_TIMEOUT` unless told).
3. **Refuse what it cannot carry before sending:** `Invalid` for content the
   channel does not take (a template to a provider with none, a mail without
   a subject), and for a variable the message has no value for.
4. **Take configuration from the caller,** never from the environment; and
   never print a secret, `Debug` included.
5. **Check a webhook request before reading it:** refuse a body over its
   bound (`TooLarge`), then a missing or wrong signature, compared in
   constant time (`Unauthenticated`), and only then parse. An event of a
   kind the crate does not model, or written in a shape it does not read,
   is left out, never an error that loses the rest of the request; a
   provider without a kind of webhook does not implement its trait.

[`examples/custom_provider.rs`](examples/custom_provider.rs) is a mailer that
prints instead of sending, chosen at start-up beside `Disabled`.

### In this crate

A provider the crate carries is a cargo feature and a module, as Zoho is:

1. **A feature** in `Cargo.toml`, enabling only the optional dependencies it
   needs: `zoho = ["dep:reqwest", "dep:serde_json"]`.
2. **A module** gated by it in `src/lib.rs`: `#[cfg(feature = "zoho")] pub mod zoho;`,
   and the feature added to the `any(…)` that compiles `src/http.rs`.
3. **A builder per type** (`ZohoMail::builder(api_key, from)`), taking the
   secrets and the sender as arguments and the host and timeout as options
   with defaults (`zoho::DEFAULT_URL`, `DEFAULT_TIMEOUT`). The builder holds
   the key in `http::Secret`, which never prints; `build` turns it into the
   `Authorization` header once (`Secret::authorization`, marked sensitive)
   and checks the URL, refusing a blank or malformed setting as
   `NotConfigured`, naming it — so a bad setting fails at start-up, not on
   every send.
4. **The trait,** sending through `http::exchange`, which turns a timeout,
   a broken connection and every status into the right `SendError`; a
   provider whose refusals carry a message or a code in their own shape
   passes a reader for them (`meta.rs` does).
5. **`SettingsCheck`,** the provider's settings asked about without sending
   anything: the cheapest read its key may make, through `http::exchange`
   (or `http::answer`, when an answer that is not a 2xx can still say the
   key was taken, as Zoho's does).
6. **Tests:** the body it builds for each kind of message, in the module
   (`zoho::tests`), and its requests against a local server in
   [`tests/providers.rs`](tests/providers.rs) — path, credentials, what a
   429 and a 4xx are, and settings its check takes and refuses.
7. **CI:** the feature joins the matrix in
   [`.github/workflows/ci.yml`](.github/workflows/ci.yml); the crate builds,
   lints and tests with it alone, with none, and with all.
8. **An example** in `examples/`, with `required-features`, and a line in
   the table above.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in this crate by you, as defined in the Apache-2.0
license, shall be dual licensed as above, without any additional terms or
conditions.
