//! Each provider's webhook against the bodies its documentation shows (see
//! `tests/fixtures/README.md`), signed as the provider signs them.

#![cfg(any(feature = "zoho", feature = "meta"))]

use hmac::{Hmac, Mac};
use magic_channels::{
    DeliveryStatus, DeliveryUpdate, DeliveryWebhook, WebhookError, WebhookRequest,
};
use sha2::Sha256;

/// `body`, signed with `signature` in `header`.
fn request<'a>(header: &'a str, signature: Option<&'a str>, body: &'a [u8]) -> WebhookRequest<'a> {
    let request = WebhookRequest::new(body).header("Content-Type", "application/json");
    match signature {
        Some(signature) => request.header(header, signature),
        None => request,
    }
}

fn hmac(key: &str, body: &[u8]) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes()).unwrap();
    mac.update(body);
    mac.finalize().into_bytes().to_vec()
}

#[cfg(feature = "meta")]
mod meta {
    use super::*;
    use magic_channels::meta::{MetaWebhook, SIGNATURE_HEADER};
    use magic_channels::{AttachmentKind, InboundMessage, InboundWebhook};
    use std::time::{Duration, UNIX_EPOCH};

    const SECRET: &str = "the app secret";

    fn webhook() -> MetaWebhook {
        MetaWebhook::builder(SECRET).build().unwrap()
    }

    fn signature(body: &[u8]) -> String {
        let hex: String = hmac(SECRET, body)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        format!("sha256={hex}")
    }

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!(
            "{}/tests/fixtures/meta/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    fn status(
        webhook: &MetaWebhook,
        signature: Option<&str>,
        body: &[u8],
    ) -> Result<Vec<DeliveryUpdate>, WebhookError> {
        webhook.parse_status(&request(SIGNATURE_HEADER, signature, body))
    }

    fn inbound(
        webhook: &MetaWebhook,
        signature: Option<&str>,
        body: &[u8],
    ) -> Result<Vec<InboundMessage>, WebhookError> {
        webhook.parse_inbound(&request(SIGNATURE_HEADER, signature, body))
    }

    #[test]
    fn the_signature_header_is_found_whatever_its_case() {
        let body = fixture("text");
        let signature = signature(&body);
        let lower = WebhookRequest::new(&body).header("x-hub-signature-256", &signature);
        assert_eq!(webhook().parse_inbound(&lower).unwrap().len(), 1);
    }

    #[test]
    fn sent_delivered_and_failed_statuses() {
        let body = fixture("status_sent");
        let sent = status(&webhook(), Some(&signature(&body)), &body).unwrap();
        assert_eq!(sent.len(), 1);
        assert_eq!(
            sent[0].message_id,
            "wamid.HBgLMTY1MDM4Nzk0MzkVAgASGBQzQUFERjg0NDEzNDdFODU3MUMxMAA="
        );
        assert_eq!(sent[0].status, DeliveryStatus::Sent);
        assert_eq!(sent[0].recipient.as_deref(), Some("+16505551234"));
        assert_eq!(
            sent[0].at,
            UNIX_EPOCH.checked_add(Duration::from_secs(1_750_030_073))
        );
        assert_eq!(sent[0].reason, None);
        assert_eq!(sent[0].account.as_deref(), Some("106540352242922"));

        let body = fixture("status_delivered");
        let delivered = status(&webhook(), Some(&signature(&body)), &body).unwrap();
        assert_eq!(delivered[0].status, DeliveryStatus::Delivered);
        assert_eq!(
            delivered[0].recipient.as_deref(),
            Some("US.13491208655302741918")
        );

        let body = fixture("status_failed");
        let failed = status(&webhook(), Some(&signature(&body)), &body).unwrap();
        assert_eq!(failed[0].status, DeliveryStatus::Failed);
        assert_eq!(
            failed[0].reason.as_deref(),
            Some("131049: In order to maintain a healthy ecosystem engagement, the message failed to be delivered.")
        );
    }

    #[test]
    fn a_status_is_no_inbound_message_and_a_message_no_status() {
        let failed = fixture("status_failed");
        assert!(inbound(&webhook(), Some(&signature(&failed)), &failed)
            .unwrap()
            .is_empty());
        let text = fixture("text");
        assert!(status(&webhook(), Some(&signature(&text)), &text)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn a_text_from_a_phone_number_or_a_username() {
        let body = fixture("text");
        let messages = inbound(&webhook(), Some(&signature(&body)), &body).unwrap();
        assert_eq!(messages.len(), 1);
        let text = &messages[0];
        assert_eq!(
            text.id,
            "wamid.HBgLMTY1MDM4Nzk0MzkVAgASGBQzQTRBNjU5OUFFRTAzODEwMTQ0RgA="
        );
        assert_eq!(text.from, "+16505551234");
        assert_eq!(text.name.as_deref(), Some("Sheena Nelson"));
        assert_eq!(text.to.as_deref(), Some("+15550783881"));
        assert_eq!(text.account.as_deref(), Some("106540352242922"));
        assert_eq!(text.group, None);
        assert_eq!(text.choice, None);
        assert_eq!(text.text.as_deref(), Some("Does it come in another color?"));
        assert!(text.attachments.is_empty());
        assert_eq!(text.reply_to, None);
        assert_eq!(
            text.at,
            UNIX_EPOCH.checked_add(Duration::from_secs(1_749_416_383))
        );

        let body = fixture("text_username");
        let messages = inbound(&webhook(), Some(&signature(&body)), &body).unwrap();
        assert_eq!(messages[0].from, "US.13491208655302741918");
        assert_eq!(messages[0].name.as_deref(), Some("Sheena Nelson"));
    }

    #[test]
    fn files_come_as_attachments_their_caption_as_the_text() {
        let body = fixture("image");
        let image = &inbound(&webhook(), Some(&signature(&body)), &body).unwrap()[0];
        assert_eq!(image.text.as_deref(), Some("Taj Mahal"));
        let attachment = &image.attachments[0];
        assert_eq!(attachment.kind, AttachmentKind::Image);
        assert_eq!(attachment.id, "1003383421387256");
        assert_eq!(attachment.mime_type.as_deref(), Some("image/jpeg"));
        assert!(attachment
            .url
            .as_deref()
            .unwrap()
            .starts_with("https://lookaside.fbsbx.com/"));

        let body = fixture("document");
        let document = &inbound(&webhook(), Some(&signature(&body)), &body).unwrap()[0];
        assert_eq!(document.text.as_deref(), Some("my receipt"));
        assert_eq!(document.attachments[0].kind, AttachmentKind::Document);
        assert_eq!(
            document.attachments[0].filename.as_deref(),
            Some("receipt.pdf")
        );

        let body = fixture("audio");
        let audio = &inbound(&webhook(), Some(&signature(&body)), &body).unwrap()[0];
        assert_eq!(audio.text, None);
        assert_eq!(audio.attachments[0].kind, AttachmentKind::Audio);
        assert_eq!(
            audio.attachments[0].mime_type.as_deref(),
            Some("audio/ogg; codecs=opus")
        );
    }

    #[test]
    fn a_chosen_button_or_list_entry_is_its_label_and_id_answering_the_message_it_was_on() {
        for (name, label, id, answers) in [
            (
                "button",
                "Unsubscribe",
                "Unsubscribe",
                "wamid.HBgLMTQxMjU1NTA4MjkVAgASGBQzQUNCNjk5RDUwNUZGMUZEM0VBRAA=",
            ),
            (
                "interactive_button_reply",
                "Cancel",
                "cancel-button",
                "wamid.HBgLMTY1MDM4Nzk0MzkVAgARGBI3MEM2RUJFNkI0RENGQTVDRjUA",
            ),
            (
                "interactive_list_reply",
                "Priority Mail Express",
                "priority_express",
                "wamid.HBgLMTQxMjU1NTA4MjkVAgASGBQzQUNCNjk5RDUwNUZGMUZEM0VBRAA=",
            ),
        ] {
            let body = fixture(name);
            let messages = inbound(&webhook(), Some(&signature(&body)), &body).unwrap();
            assert_eq!(messages[0].text.as_deref(), Some(label), "{name}");
            assert_eq!(messages[0].choice.as_deref(), Some(id), "{name}");
            assert_eq!(messages[0].reply_to.as_deref(), Some(answers), "{name}");
        }
    }

    #[test]
    fn a_reaction_carries_no_message() {
        let body = fixture("reaction");
        assert!(inbound(&webhook(), Some(&signature(&body)), &body)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn a_bad_signature_is_refused_before_the_body_is_read() {
        let body = fixture("text");
        let webhook = webhook();
        let mut tampered = body.clone();
        let at = tampered.len() / 2;
        tampered[at] ^= 1;
        let other_secret: String = hmac("another secret", &body)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        for (signature, body) in [
            (Some(signature(&body)), &tampered),
            (Some(format!("sha256={other_secret}")), &body),
            (Some(signature(&body).replace("sha256=", "sha1=")), &body),
            (Some("sha256=zz".to_string()), &body),
            (Some(String::new()), &body),
            (None, &body),
        ] {
            assert!(
                matches!(
                    inbound(&webhook, signature.as_deref(), body),
                    Err(WebhookError::Unauthenticated(_))
                ),
                "{signature:?}"
            );
        }
        let garbage = b"not json at all".to_vec();
        assert!(matches!(
            inbound(&webhook, Some(&super::meta::signature(&garbage)), &garbage),
            Err(WebhookError::Malformed(_))
        ));
        assert!(matches!(
            inbound(&webhook, Some("sha256=00"), &garbage),
            Err(WebhookError::Unauthenticated(_))
        ));
    }

    #[test]
    fn an_uppercase_signature_is_the_same_signature() {
        let body = fixture("text");
        let upper = signature(&body)
            .to_uppercase()
            .replace("SHA256=", "sha256=");
        assert_eq!(inbound(&webhook(), Some(&upper), &body).unwrap().len(), 1);
    }
}

#[cfg(feature = "zoho")]
mod zoho {
    use super::*;
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;
    use magic_channels::zoho::{ZohoWebhook, SIGNATURE_HEADER};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    const KEY: &str = "the agent's authentication key";

    fn webhook() -> ZohoWebhook {
        ZohoWebhook::builder(KEY).build().unwrap()
    }

    fn now_ms() -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis()
    }

    fn signature_at(key: &str, body: &[u8], ts: u128) -> String {
        let s = STANDARD.encode(hmac(key, body)).replace('=', "%3D");
        format!("ts={ts};s={s};s-algorithm=HmacSHA256")
    }

    fn signature(body: &[u8]) -> String {
        signature_at(KEY, body, now_ms())
    }

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!(
            "{}/tests/fixtures/zoho/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    }

    fn status(
        webhook: &ZohoWebhook,
        signature: Option<&str>,
        body: &[u8],
    ) -> Result<Vec<DeliveryUpdate>, WebhookError> {
        webhook.parse_status(&request(SIGNATURE_HEADER, signature, body))
    }

    #[test]
    fn whatsapp_read_and_undelivered() {
        let body = fixture("whatsapp_read");
        let read = status(&webhook(), Some(&signature(&body)), &body).unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].status, DeliveryStatus::Read);
        assert_eq!(
            read[0].message_id,
            "2d6f.72c1a4b0e8f3d5a1.m1.9b2e4c60-b191-11f1-95b1-aaa8828ce996.19a3f5c2d41"
        );
        assert_eq!(read[0].reference.as_deref(), Some("order-42"));
        assert_eq!(read[0].account.as_deref(), Some("2d6f.72c1a4b0e8f3d5a1"));
        assert_eq!(read[0].recipient.as_deref(), Some("+15550100"));
        assert_eq!(read[0].reason, None);

        let body = fixture("whatsapp_undelivered");
        let undelivered = status(&webhook(), Some(&signature(&body)), &body).unwrap();
        assert_eq!(undelivered[0].status, DeliveryStatus::Failed);
        assert_eq!(
            undelivered[0].reason.as_deref(),
            Some("131047: Message failed to send because more than 24 hours have passed since the customer last replied to this number.")
        );
    }

    #[test]
    fn a_mail_bounced_or_opened_and_a_complaint_left_out() {
        let body = fixture("hardbounce");
        let bounced = status(&webhook(), Some(&signature(&body)), &body).unwrap();
        assert_eq!(bounced[0].status, DeliveryStatus::Failed);
        assert_eq!(bounced[0].recipient.as_deref(), Some("nobody@example.net"));
        assert_eq!(bounced[0].reference.as_deref(), Some("invoice-7"));
        assert_eq!(
            bounced[0].reason.as_deref(),
            Some("Mailbox does not exist: 550 5.1.1 <nobody@example.net>: Recipient address rejected: User unknown")
        );

        let body = fixture("email_open");
        let opened = status(&webhook(), Some(&signature(&body)), &body).unwrap();
        assert_eq!(opened[0].status, DeliveryStatus::Read);
        assert_eq!(opened[0].recipient.as_deref(), Some("ana@example.com"));

        let body = fixture("fbl_complaint");
        assert!(status(&webhook(), Some(&signature(&body)), &body)
            .unwrap()
            .is_empty());
    }

    #[test]
    fn a_bad_signature_is_refused_before_the_body_is_read() {
        let body = fixture("whatsapp_read");
        let mut tampered = body.clone();
        let at = tampered.len() / 2;
        tampered[at] ^= 1;
        let webhook = webhook();
        let stale = now_ms() - Duration::from_secs(6 * 60).as_millis();
        for (signature, body) in [
            (Some(signature(&body)), &tampered),
            (Some(signature_at("another key", &body, now_ms())), &body),
            (Some(signature_at(KEY, &body, stale)), &body),
            (
                Some(signature(&body).replace("HmacSHA256", "HmacSHA1")),
                &body,
            ),
            (Some("ts=1;s=;s-algorithm=HmacSHA256".to_string()), &body),
            (None, &body),
        ] {
            assert!(
                matches!(
                    status(&webhook, signature.as_deref(), body),
                    Err(WebhookError::Unauthenticated(_))
                ),
                "{signature:?}"
            );
        }
    }

    #[test]
    fn the_tolerance_is_the_callers() {
        let body = fixture("whatsapp_read");
        let old = now_ms() - Duration::from_secs(20 * 60).as_millis();
        let lenient = ZohoWebhook::builder(KEY)
            .tolerance(Duration::from_secs(30 * 60))
            .build()
            .unwrap();
        assert_eq!(
            status(&lenient, Some(&signature_at(KEY, &body, old)), &body)
                .unwrap()
                .len(),
            1
        );
    }
}
