# Changelog

## 0.1.0 — unreleased

The first release.

- **Channels.** `Mailer`, `WhatsApp` and `Chat`, each an `#[async_trait]`
  trait a caller holds as `Arc<dyn …>`; `TemplateCatalog` for the providers
  that list and create their templates; `Disabled`, which refuses every send
  as not configured.
- **One message.** `Message` is a recipient, its `Content` — a provider's
  `Template` or a `Body` with `{{variable}}` placeholders — and its
  `Variables`. `render` and `variables_of` fill and read placeholders; a
  variable without a value is `SendError::Invalid`, never sent as text, and
  a value in a body's HTML is escaped.
- **Errors.** `SendError::is_transient` is true for `Failed` alone: a
  provider that answered it failed or is busy (a 5xx, a 429). A timeout is
  never transient.
- **Providers**, one cargo feature each, configured only through their
  builders, each send bounded by a timeout (`DEFAULT_TIMEOUT`, 10 s):
  - `zoho`: `ZohoMail` (ZeptoMail or Zoho CPaaS) and `ZohoWhatsApp` (Zoho
    CPaaS templates, by key or by alias);
  - `meta`: `MetaWhatsApp`, templates (named or positional variables) and
    text through the WhatsApp Cloud API, and the business account's
    `TemplateCatalog`;
  - `mattermost`: `Mattermost`, posts in a channel by a bot's token.
