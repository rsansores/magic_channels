# Changelog

## 0.4.1 — 2026-12-22

What an application wrote around the crate to test its sending, to refuse
with a reason, and to meet Meta's rules, now in the crate. Every change to
the API is an addition: nothing a 0.4 caller names changed. Nothing
transient became permanent or the reverse; one refusal moved from
`Refused` to `Invalid`: a template `MetaWhatsApp::create` is handed that
breaks Meta's rules (below).

- **`testing`**, a new feature: `testing::Recorder` is a `Mailer`, a
  `WhatsApp`, a `Chat`, a `TemplateCatalog` and a `SettingsCheck` at once,
  for an application's tests. It takes every message and keeps it
  (`sent`, `sent_on`, each a `Sent`: the `Channel` and the `Message`, read
  with `Sent::rendered` and `Sent::variable`), lists the templates it
  `hold`s (`hold_only` for a provider that dropped the rest), keeps and
  holds `PENDING` the templates submitted (`created`), and counts the
  settings checks (`checks`); `forget` clears what it kept. `when` scripts
  its answer to a `Channel`'s sends as a `SendScript`, and `when_asked` to
  a `Call` — `List`, `Create` or `Check` — as a `Script`: `take`, `refuse`
  with a `SendError`, or `hang` (never answer, for the caller's timeout to
  give up on), for the next few calls (`times`, `once`), and a send's for
  one recipient's messages (`to`); the newest script that answers a call
  does.
- **`Refusing`**: every channel, the catalogue and the check, refusing with
  the one `SendError` it is made with (`Refusing::because`) — a channel
  whose settings could not give it a provider, refused with why, where
  `Disabled` is always `NotConfigured`.
- **`escape_html`**, public: how a body's HTML escapes a value, for a
  caller writing HTML of its own around a body.
- `meta`: `MetaWhatsApp`'s `create` refuses a template breaking Meta's
  rules as `SendError::Invalid`, before asking Meta: a name not of 1 to 512
  lowercase letters, digits and underscores, or a body starting or ending
  with a variable (as `variables_of` reads one: an unclosed `{{` is
  text). `meta::check_template` says which rule a template breaks
  (`meta::TemplateRule`: `Name`, `VariableAtEdge`). Meta refused such a
  template itself, as `Refused`; it is now `Invalid` and Meta is not asked
  — neither is transient.
- `meta`: `MetaWebhookBuilder::mexico_as_dialled` writes Mexican mobile
  numbers, which WhatsApp gives as `521` and ten digits, as `+52` and the
  ten, in an inbound message's sender and number and a delivery update's
  recipient. Off unless asked.

## 0.4.0 — 2026-12-16

What a provider refused, told apart, so an application can word a refusal
for a person instead of showing the provider's text. One change breaks a
caller: what `SendError::Refused` carries. No failure is classified
differently: what was refused is refused, what was transient is transient.

- **Breaking:** `SendError::Refused` carries a `Refusal` instead of a
  `String`: `said`, what the provider said (what the `String` was, and what
  the error prints), and `kind`, a `RefusalKind` — `KeyUnknown`,
  `SenderNotVerified`, `AccountNotApproved`, or `Other` when the provider
  does not tell. A caller matching `Refused(said)` reads `refusal.said`; one
  building it writes `Refusal::other(said)` or
  `SendError::refused(kind, said)`.
- `SendError::refusal` gives the `Refusal` of a refused send or check, and
  `None` for any other error.
- `zoho`: a refusal names its kind from the code in Zoho's details —
  `SERR_157` a key Zoho does not know, `SM_111` a sender the agent has not
  verified, `SM_128` an account not approved yet — on a send and on a
  check. A send always checks the sender; a check refuses it only when
  Zoho checks it before the missing recipient, which is not known. Its
  `said` is Zoho's own words, each detail's message and code
  (`Sender address not verified (SM_111)`), no longer the start of its JSON.
- `meta`: a token Meta does not take (code `190`: unknown, expired or
  revoked) is `KeyUnknown`; any other refusal is `Other`.
- `mattermost` refusals are `Other`.

## 0.3.0 — 2026-12-07

Asking a provider whether it takes its settings, without sending. Every
change to the API is an addition; one failure is classified differently:
Meta's rate limits and outages answered with a 4xx.

- **`SettingsCheck`**, a new trait: `check` asks the provider whether it
  takes the settings a sender was built with, and sends nothing — for an
  application that checks a channel's settings when they are saved. `Ok`
  is taken; `SendError::Refused` is refused (a key unknown or expired, a
  sender or an account not the key's, where the provider tells); `Failed`,
  `Timeout` and `Unreachable` are the provider unable to say. `Disabled`
  implements it, refusing as `NotConfigured`.
- `meta`: `MetaWhatsApp` reads its phone number (`GET /{phone-number-id}`);
  given a business account, it reads the account's phone numbers instead,
  every page, and refuses a number not among them.
- `zoho`: `ZohoMail` and `ZohoWhatsApp` post a request with a sender and no
  recipient. Zoho has no read its sending key may make; it checks the key
  before the request, so a key it does not know is refused (`TM_4001`, as
  `SERR_157`, an HTTP 401), and any other objection of Zoho's — `TM_3201`,
  the recipient missing — means it took the key, which is `Ok`. An answer
  not in Zoho's shape is refused.
- `mattermost`: `Mattermost` reads the bot's own user
  (`GET /api/v4/users/me`).
- **Classified differently:** a Meta answer with a 4xx whose error code
  says Meta is down or overloaded (2, 131016, 133004) or a rate limit was
  reached (4, 80007, 130429, 131056) is `Failed`, transient, where 0.2 made
  it `Refused`. A send refused with one of them is now worth trying again.

## 0.2.0 — 2026-12-03

What a provider says back: how a message fared, and the messages people
send in. Every change is an addition; nothing a 0.1 caller names changed,
and no failure is classified differently.

- **Webhooks.** A caller's HTTP server hands a provider's request — its raw
  body and its headers — to the provider's webhook as a `WebhookRequest`.
  `DeliveryWebhook::parse_status` reads it into `DeliveryUpdate`s — the
  provider's message id, a `DeliveryStatus` (`Sent`, `Delivered`, `Read`,
  `Failed`), the caller's `reference`, the account it went from, the
  recipient, when, and why it failed. `InboundWebhook::parse_inbound` reads
  it into `InboundMessage`s — sender, name, the account and number it
  reached, the group it was sent in, text, the id of the button or list
  entry chosen, `Attachment`s (`AttachmentKind`) and the message it
  answers. `DeliveryUpdate::new`, `InboundMessage::new` and
  `Attachment::new` build them, for a provider or a test outside the crate.
  A webhook refuses a body over `DEFAULT_MAX_BODY` (4 MiB) unless told,
  then checks the signature, in constant time, before it parses a byte; an
  event it does not model, or one in a shape it does not read, is left
  out without losing the rest. A refusal is a `WebhookError`:
  `Unauthenticated`, `TooLarge`, `Malformed` or `NotConfigured`. `Disabled`
  implements both traits, refusing as `NotConfigured`.
- **`Message::reference`**, a new field and its setter: the caller's own
  reference for a message, sent along and given back in each
  `DeliveryUpdate` about it. Zoho sends it as `client_reference` (at most
  100 characters), Meta as `biz_opaque_callback_data` (at most 512); a
  longer one, or a blank one, is `SendError::Invalid`. Mattermost does not
  send it.
- `meta`: `MetaWebhook` (and `MetaWebhookBuilder`, `SIGNATURE_HEADER`)
  checks `X-Hub-Signature-256` against the app secret and reads statuses —
  `played`, a voice message heard, is `Read` — and text, captioned media,
  documents, audio, stickers and a chosen button or list entry; the
  account is the business phone number's id.
  `MetaWebhook::verify_subscription` answers Meta's `hub.challenge` check.
- `zoho`: `ZohoWebhook` (and `ZohoWebhookBuilder`, `SIGNATURE_HEADER`,
  `DEFAULT_TOLERANCE`) checks `producer-signature` against the agent's
  authentication key, refusing a stated signing time more than five
  minutes from the clock unless told — Zoho does not sign that time, so
  this is no protection against a replay — and reads WhatsApp delivered,
  read and undelivered, and email delivered, opened or clicked (read) and
  bounced, soft or hard (failed); the account is the agent. Zoho has no
  webhook for messages sent in, so it is no `InboundWebhook`.
- `mattermost`: no webhook; `Mattermost` implements neither trait.
- `examples/meta_webhook.rs`, and a fifth rule for a provider in the
  README: check a webhook request before reading it.
- New dependencies, behind the features that use them: `hmac` and `sha2`
  (`zoho`, `meta`), `base64` (`zoho`), `subtle` (`meta`).

## 0.1.0 — 2026-12-03

The first release.

- **Channels.** `Mailer`, `WhatsApp` and `Chat`, each an `#[async_trait]`
  trait a caller holds as `Arc<dyn …>`; `TemplateCatalog` for the providers
  that list and create their templates; `Disabled`, which refuses every send
  as not configured.
- **One message.** `Message` is a recipient, its `Content` — a provider's
  `Template` or a `Body` with `{{variable}}` placeholders — and its
  `Variables`. `render` and `variables_of` fill and read placeholders, and
  `Message::missing` names the variables a message lacks; a variable
  without a value is `SendError::Invalid`, never sent as text, and a value
  in a body's HTML is escaped.
- **Errors.** `SendError::is_transient` is true for `Failed` alone: a
  provider that answered it failed or is busy (a 5xx, a 429). A timeout is
  never transient. `SendError::from_status` makes that classification for a
  provider written outside the crate.
- **Configuration checked at build.** A blank key, sender or URL, a key no
  header can carry, or a URL no path can follow is `NotConfigured` from the
  builder, never a failure on every send. A provider's redirect is not
  followed: it is `Refused`.
- **Providers**, one cargo feature each, configured only through their
  builders, each send bounded by a timeout (`DEFAULT_TIMEOUT`, 10 s):
  - `zoho`: `ZohoMail` (ZeptoMail or Zoho CPaaS) and `ZohoWhatsApp` (Zoho
    CPaaS templates, by key — a hyphenated UUID — or by alias);
  - `meta`: `MetaWhatsApp`, templates (named or positional variables) and
    text through the WhatsApp Cloud API (Graph v24.0 unless told), and the
    business account's `TemplateCatalog`, which reads every page or fails;
  - `mattermost`: `Mattermost`, posts in a channel by a bot's token.
