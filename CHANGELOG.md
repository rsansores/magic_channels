# Changelog

## 0.2.0 — unreleased

What a provider says back: how a message fared, and the messages people
send in. Every change is an addition; nothing a 0.1 caller names changed,
and no failure is classified differently.

- **Webhooks.** `DeliveryWebhook::parse_status` reads a provider's webhook
  body into `DeliveryUpdate`s — the provider's message id, the caller's
  `reference`, the recipient, a `DeliveryStatus` (`Sent`, `Delivered`,
  `Read`, `Failed`), when, and why it failed. `InboundWebhook::parse_inbound`
  reads it into `InboundMessage`s — sender, name, the number it reached,
  text, `Attachment`s (`AttachmentKind`) and the message it answers. Both
  extend `Webhook`, which names the header carrying the signature. Each
  checks the signature, in constant time, before it parses a byte, and
  refuses a body over `DEFAULT_MAX_BODY` (4 MiB) unless told; a refusal is
  a `WebhookError`: `Unauthenticated`, `TooLarge`, `Malformed` or
  `NotConfigured`. `Disabled` implements both, refusing as
  `NotConfigured`.
- **`Message::reference`**, a new field and its setter: the caller's own
  reference for a message, sent along and given back in each
  `DeliveryUpdate` about it. Zoho sends it as `client_reference` (at most
  100 characters), Meta as `biz_opaque_callback_data` (at most 512); a
  longer one is `SendError::Invalid`. Mattermost does not send it.
- `meta`: `MetaWebhook` (and `MetaWebhookBuilder`, `SIGNATURE_HEADER`)
  checks `X-Hub-Signature-256` against the app secret and reads statuses —
  `played`, a voice message heard, is `Read` — and text, captioned media,
  documents, audio, stickers and the label of a chosen button or list entry.
  `MetaWebhook::verify_subscription` answers Meta's `hub.challenge` check.
- `zoho`: `ZohoWebhook` (and `ZohoWebhookBuilder`, `SIGNATURE_HEADER`,
  `DEFAULT_TOLERANCE`) checks `producer-signature` against the agent's
  authentication key, refusing a signing time more than five minutes from
  the clock unless told, and reads WhatsApp delivered, read and
  undelivered, and email delivered, opened or clicked (read) and bounced
  (failed). Zoho has no webhook for messages sent in, so it is no
  `InboundWebhook`.
- `mattermost`: no webhook; `Mattermost` implements neither trait.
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
