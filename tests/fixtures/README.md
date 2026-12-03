# Webhook fixtures

Bodies each provider's webhook sends, read by [`tests/webhooks.rs`](../webhooks.rs)
offline. The tests sign each one with a test secret the way the provider
does, so a body is checked byte for byte as it is here.

## Meta (`meta/`)

Copied verbatim from the examples in Meta's WhatsApp Cloud API webhook
reference, retrieved 2026-12-03:

| File | Source |
| --- | --- |
| `status_sent.json` | [Status messages](https://developers.facebook.com/documentation/business-messaging/whatsapp/webhooks/reference/messages/status), first example (a marketing message sent) |
| `status_delivered.json` | same page, second example (delivered to a user known by username only) |
| `status_failed.json` | same page, fourth example (a message that failed) |
| `text.json` | [Text messages](https://developers.facebook.com/documentation/business-messaging/whatsapp/webhooks/reference/messages/text), "Text message" |
| `text_username.json` | same page, "Text message from a user with a username" |
| `image.json` | [Image messages](https://developers.facebook.com/documentation/business-messaging/whatsapp/webhooks/reference/messages/image), the example |
| `document.json` | [Document messages](https://developers.facebook.com/documentation/business-messaging/whatsapp/webhooks/reference/messages/document), the example |
| `audio.json` | [Audio messages](https://developers.facebook.com/documentation/business-messaging/whatsapp/webhooks/reference/messages/audio), the example |
| `button.json` | [Button messages](https://developers.facebook.com/documentation/business-messaging/whatsapp/webhooks/reference/messages/button), the quick-reply example |
| `interactive_list_reply.json` | [Interactive messages](https://developers.facebook.com/documentation/business-messaging/whatsapp/webhooks/reference/messages/interactive), the list reply |
| `interactive_button_reply.json` | same page, the reply button |
| `reaction.json` | [Reaction messages](https://developers.facebook.com/documentation/business-messaging/whatsapp/webhooks/reference/messages/reaction), the example |

The signature scheme (`X-Hub-Signature-256: sha256=<hex HMAC-SHA256 of the
body under the app secret>`) and the subscription check are from
[Create a webhook endpoint](https://developers.facebook.com/documentation/business-messaging/whatsapp/webhooks/create-webhook-endpoint).

## Zoho (`zoho/`)

Zoho publishes no verbatim webhook body: the
[webhook reference](https://www.zoho.com/cpaas/help/webhooks.html) of Zoho
CPaaS (where ZeptoMail's own webhook page, `zoho.com/zeptomail/help/webhooks.html`,
now serves the same content; retrieved 2026-12-03) lists every field of each
event, and these bodies are assembled from that list, field for field, with
example values. `event_name`, `event_message`, `event_data` and `details`
are arrays, as integrations that read Zoho's real requests model them; the
reference does not say so, and the webhook reads a single object in their
place too.

| File | Event |
| --- | --- |
| `whatsapp_read.json` | WhatsApp message read |
| `whatsapp_undelivered.json` | WhatsApp message undelivered |
| `hardbounce.json` | a mail hard-bounced |
| `email_open.json` | a mail opened |
| `fbl_complaint.json` | a spam complaint (feedback loop): not a delivery update |

The signature scheme (`producer-signature: ts=<ms>;s=<URL-encoded base64
HMAC-SHA256 of the body under the agent's authentication key>;s-algorithm=HmacSHA256`)
is the reference's "Securing Webhooks" section and its sample code, which
sign the raw body. A third-party integration
([supercheck-io/supercheck#785](https://github.com/supercheck-io/supercheck/pull/785))
met the body posted as a form, its JSON in a `payload` field and that field
signed; the webhook takes either.
