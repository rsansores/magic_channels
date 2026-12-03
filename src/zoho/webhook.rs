use crate::signature::{bounded, Key};
use crate::{
    DeliveryStatus, DeliveryUpdate, DeliveryWebhook, Webhook, WebhookError, DEFAULT_MAX_BODY,
};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::Value;
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The header Zoho signs a webhook request in:
/// `ts=<ms>;s=<signature>;s-algorithm=HmacSHA256`.
pub const SIGNATURE_HEADER: &str = "producer-signature";

/// How far a request's signing time may be from the receiver's clock
/// unless told.
pub const DEFAULT_TOLERANCE: Duration = Duration::from_secs(5 * 60);

/// The webhook of a Zoho CPaaS (ZeptoMail) agent: a [`DeliveryWebhook`] for
/// the email and WhatsApp it sends.
///
/// Zoho reports how messages fared and nothing else: it has no webhook for
/// the messages people send in, so this is no
/// [`InboundWebhook`](crate::InboundWebhook).
///
/// ```
/// use magic_channels::zoho::ZohoWebhook;
/// use magic_channels::{DeliveryStatus, DeliveryWebhook, Webhook};
///
/// # fn run(signature: Option<&str>, body: &[u8]) -> Result<(), magic_channels::WebhookError> {
/// let webhook = ZohoWebhook::builder("<the agent's authentication key>").build()?;
/// // `signature` is the request's `webhook.signature_header()`, `body` its raw bytes.
/// for update in webhook.parse_status(signature, body)? {
///     if update.status == DeliveryStatus::Failed {
///         println!("{:?} failed: {:?}", update.reference, update.reason);
///     }
/// }
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct ZohoWebhook {
    key: Key,
    tolerance: Duration,
    max_body: usize,
}

/// How a [`ZohoWebhook`] is made.
pub struct ZohoWebhookBuilder {
    key: String,
    tolerance: Duration,
    max_body: usize,
}

impl fmt::Debug for ZohoWebhookBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ZohoWebhookBuilder")
            .field("tolerance", &self.tolerance)
            .field("max_body", &self.max_body)
            .finish_non_exhaustive()
    }
}

impl ZohoWebhook {
    /// A webhook checking requests against the agent's webhook
    /// `authentication_key` (not its API key), within [`DEFAULT_TOLERANCE`]
    /// and reading bodies of up to [`DEFAULT_MAX_BODY`] unless told.
    pub fn builder(authentication_key: impl Into<String>) -> ZohoWebhookBuilder {
        ZohoWebhookBuilder {
            key: authentication_key.into(),
            tolerance: DEFAULT_TOLERANCE,
            max_body: DEFAULT_MAX_BODY,
        }
    }

    /// The JSON Zoho signed, once `signature` is the agent's and fresh at
    /// `now`. Zoho signs the body; a body posted as a form signs its
    /// `payload` field instead, and either is taken.
    fn read(
        &self,
        signature: Option<&str>,
        body: &[u8],
        now: SystemTime,
    ) -> Result<Value, WebhookError> {
        bounded(body, self.max_body)?;
        let signature = signature.ok_or_else(|| {
            WebhookError::Unauthenticated(format!("no {SIGNATURE_HEADER} header"))
        })?;
        let (signed_at, tag) = parts(signature)?;
        let millis = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        let now = now.duration_since(UNIX_EPOCH).map_or(0, millis);
        if now.abs_diff(signed_at) > millis(self.tolerance) {
            return Err(WebhookError::Unauthenticated(
                "the signature is too old, or from the future".into(),
            ));
        }
        let json = if self.key.signed(body, &tag) {
            body.to_vec()
        } else {
            form_payload(body)
                .filter(|payload| self.key.signed(payload, &tag))
                .ok_or_else(|| {
                    WebhookError::Unauthenticated(
                        "the signature is not the agent's authentication key's".into(),
                    )
                })?
        };
        serde_json::from_slice(&json).map_err(|e| WebhookError::Malformed(e.to_string()))
    }

    fn parse_status_at(
        &self,
        signature: Option<&str>,
        body: &[u8],
        now: SystemTime,
    ) -> Result<Vec<DeliveryUpdate>, WebhookError> {
        let notification = self.read(signature, body, now)?;
        let names: Vec<&str> = list(&notification["event_name"])
            .filter_map(Value::as_str)
            .collect();
        Ok(list(&notification["event_message"])
            .enumerate()
            .flat_map(|(i, message)| {
                let name = names.get(i).or(names.first()).copied().unwrap_or_default();
                list(&message["event_data"]).filter_map(move |data| update(name, message, data))
            })
            .collect())
    }
}

impl ZohoWebhookBuilder {
    /// How far a request's signing time may be from the receiver's clock,
    /// either way, before it is refused as a replay.
    pub fn tolerance(mut self, tolerance: Duration) -> Self {
        self.tolerance = tolerance;
        self
    }

    /// The largest body the webhook reads, in bytes.
    pub fn max_body(mut self, bytes: usize) -> Self {
        self.max_body = bytes;
        self
    }

    /// The webhook, or [`WebhookError::NotConfigured`] when the key is blank.
    pub fn build(self) -> Result<ZohoWebhook, WebhookError> {
        Ok(ZohoWebhook {
            key: Key::new(&self.key, "the Zoho webhook authentication key")?,
            tolerance: self.tolerance,
            max_body: self.max_body,
        })
    }
}

impl Webhook for ZohoWebhook {
    fn signature_header(&self) -> &'static str {
        SIGNATURE_HEADER
    }
}

impl DeliveryWebhook for ZohoWebhook {
    /// A WhatsApp message delivered, read or undelivered; a mail delivered
    /// (to the recipient's server), opened or clicked (read), or bounced,
    /// soft or hard (failed). A spam complaint, an SMS or a call is left
    /// out. Zoho's `request_id` is the message id, and its time is not
    /// read.
    fn parse_status(
        &self,
        signature: Option<&str>,
        body: &[u8],
    ) -> Result<Vec<DeliveryUpdate>, WebhookError> {
        self.parse_status_at(signature, body, SystemTime::now())
    }
}

/// The signing time, in Unix milliseconds, and the signature, of a
/// `producer-signature` header.
fn parts(header: &str) -> Result<(u64, Vec<u8>), WebhookError> {
    let malformed = || WebhookError::Unauthenticated(format!("{SIGNATURE_HEADER} is malformed"));
    let field = |name: &str| {
        header.split(';').find_map(|part| {
            let (key, value) = part.split_once('=')?;
            (key.trim() == name).then(|| value.trim())
        })
    };
    if field("s-algorithm") != Some("HmacSHA256") {
        return Err(WebhookError::Unauthenticated(format!(
            "{SIGNATURE_HEADER} is not signed with HmacSHA256"
        )));
    }
    let signed_at = field("ts")
        .and_then(|ts| ts.parse::<u64>().ok())
        .ok_or_else(malformed)?;
    let tag = field("s")
        .and_then(|s| percent_decoded(s.as_bytes(), false))
        .and_then(|s| STANDARD.decode(s).ok())
        .ok_or_else(malformed)?;
    Ok((signed_at, tag))
}

/// The `payload` field of a form-encoded body.
fn form_payload(body: &[u8]) -> Option<Vec<u8>> {
    body.split(|&b| b == b'&')
        .find_map(|pair| pair.strip_prefix(b"payload="))
        .and_then(|value| percent_decoded(value, true))
}

/// `text` with each `%XX` decoded, and each `+` a space when `plus_is_space`.
fn percent_decoded(text: &[u8], plus_is_space: bool) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = text.iter();
    while let Some(&b) = bytes.next() {
        out.push(match b {
            b'%' => {
                let digit = |b: Option<&u8>| (*b? as char).to_digit(16);
                (digit(bytes.next())? * 16 + digit(bytes.next())?) as u8
            }
            b'+' if plus_is_space => b' ',
            b => b,
        });
    }
    Some(out)
}

/// `value` as a list: an array's items, a single value alone, or nothing.
fn list(value: &Value) -> Box<dyn Iterator<Item = &Value> + '_> {
    match value {
        Value::Array(items) => Box::new(items.iter()),
        Value::Null => Box::new(std::iter::empty()),
        single => Box::new(std::iter::once(single)),
    }
}

/// `value` when it is a string with something in it.
fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// An event's kind, lowercase and without separators: `hard bounce`,
/// `hardbounce` and `hard_bounce` are one.
fn kind(name: &str) -> String {
    name.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn status(kind: &str) -> Option<DeliveryStatus> {
    Some(match kind {
        "whatsappdelivered" | "emaildelivery" | "emaildelivered" | "delivered" => {
            DeliveryStatus::Delivered
        }
        "whatsappread" | "emailopen" | "open" | "emaillinkclick" | "emailclick" | "click" => {
            DeliveryStatus::Read
        }
        "whatsappundelivered" | "hardbounce" | "softbounce" => DeliveryStatus::Failed,
        _ => return None,
    })
}

/// The update one `event_data` of `message` tells, the event `name`d.
fn update(name: &str, message: &Value, data: &Value) -> Option<DeliveryUpdate> {
    let status = data["object"]
        .as_str()
        .and_then(|object| status(&kind(object)))
        .or_else(|| status(&kind(name)))?;
    let details = list(&data["details"]).next().unwrap_or(&Value::Null);
    let whatsapp = &message["whatsapp_info"];
    let email = &message["email_info"];
    let info = if whatsapp.is_object() {
        whatsapp
    } else {
        email
    };
    let recipient = text(&whatsapp["to"])
        .or_else(|| text(&details["bounced_recipient"]))
        .or_else(|| list(&email["to"]).find_map(|to| text(&to["email_address"]["address"])));
    let reason = (status == DeliveryStatus::Failed).then(|| {
        [
            &details["reason"],
            &details["diagnostic_message"],
            &details["error_code"],
        ]
        .into_iter()
        .filter_map(|v| text(v).or_else(|| v.as_i64().map(|n| n.to_string())))
        .collect::<Vec<_>>()
        .join(": ")
    });
    Some(DeliveryUpdate {
        message_id: text(&message["request_id"])?,
        reference: text(&info["client_reference"]),
        recipient,
        status,
        at: None,
        reason: reason.filter(|r| !r.is_empty()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW_MS: u64 = 1_596_109_465_823;

    fn now() -> SystemTime {
        UNIX_EPOCH + Duration::from_millis(NOW_MS)
    }

    fn webhook() -> ZohoWebhook {
        ZohoWebhook::builder("auth-key")
            .max_body(64 * 1024)
            .build()
            .unwrap()
    }

    fn signature(signed: &[u8], ts: u64) -> String {
        let tag = Key::new("auth-key", "k").unwrap().sign(signed);
        let s = STANDARD.encode(tag).replace('=', "%3D");
        format!("ts={ts};s={s};s-algorithm=HmacSHA256")
    }

    const WHATSAPP_READ: &str = r#"{"event_name":["whatsapp_read"],"event_message":[{"whatsapp_info":{"to":"+15550100","client_reference":"order-42"},"event_data":[{"object":"whatsapp_read","details":[{"status":"read"}]}],"request_id":"r-1"}]}"#;

    #[test]
    fn a_signed_fresh_body_is_read() {
        let sig = signature(WHATSAPP_READ.as_bytes(), NOW_MS - 1_000);
        let updates = webhook()
            .parse_status_at(Some(&sig), WHATSAPP_READ.as_bytes(), now())
            .unwrap();
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].message_id, "r-1");
        assert_eq!(updates[0].reference.as_deref(), Some("order-42"));
        assert_eq!(updates[0].recipient.as_deref(), Some("+15550100"));
        assert_eq!(updates[0].status, DeliveryStatus::Read);
    }

    #[test]
    fn a_form_posted_body_is_read_by_its_signed_payload() {
        let encoded: String = WHATSAPP_READ
            .bytes()
            .map(|b| match b {
                b' ' => "+".to_string(),
                b if b.is_ascii_alphanumeric() => (b as char).to_string(),
                b => format!("%{b:02X}"),
            })
            .collect();
        let body = format!("payload={encoded}");
        let sig = signature(WHATSAPP_READ.as_bytes(), NOW_MS);
        let updates = webhook()
            .parse_status_at(Some(&sig), body.as_bytes(), now())
            .unwrap();
        assert_eq!(updates[0].status, DeliveryStatus::Read);
    }

    #[test]
    fn a_stale_or_future_signature_is_refused() {
        let webhook = webhook();
        for ts in [
            NOW_MS - 5 * 60_000 - 1,
            NOW_MS + 5 * 60_000 + 1,
            0,
            u64::MAX,
        ] {
            let sig = signature(WHATSAPP_READ.as_bytes(), ts);
            assert!(
                matches!(
                    webhook.parse_status_at(Some(&sig), WHATSAPP_READ.as_bytes(), now()),
                    Err(WebhookError::Unauthenticated(_))
                ),
                "{ts}"
            );
        }
    }

    #[test]
    fn a_malformed_header_is_refused() {
        let webhook = webhook();
        let good = signature(WHATSAPP_READ.as_bytes(), NOW_MS);
        for header in [
            String::new(),
            "garbage".into(),
            good.replace("HmacSHA256", "HmacSHA1"),
            good.replace("ts=", "tz="),
            good.replace("s=", "x="),
            format!("ts={NOW_MS};s=%G1;s-algorithm=HmacSHA256"),
            format!("ts={NOW_MS};s=%;s-algorithm=HmacSHA256"),
            format!("ts={NOW_MS};s=!!!;s-algorithm=HmacSHA256"),
            "ts=-1;s=AA%3D%3D;s-algorithm=HmacSHA256".into(),
        ] {
            assert!(
                matches!(
                    webhook.parse_status_at(Some(&header), WHATSAPP_READ.as_bytes(), now()),
                    Err(WebhookError::Unauthenticated(_))
                ),
                "{header}"
            );
        }
        assert!(matches!(
            webhook.parse_status_at(None, WHATSAPP_READ.as_bytes(), now()),
            Err(WebhookError::Unauthenticated(_))
        ));
    }

    #[test]
    fn hostile_bodies_are_refused_or_read_as_nothing_without_a_panic() {
        let webhook = webhook();
        let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
        for body in ["", "{", deep.as_str()] {
            let sig = signature(body.as_bytes(), NOW_MS);
            assert!(
                matches!(
                    webhook.parse_status_at(Some(&sig), body.as_bytes(), now()),
                    Err(WebhookError::Malformed(_))
                ),
                "{body:.20}"
            );
        }
        for body in [
            "null",
            "7",
            "[]",
            r#"{"event_name":7,"event_message":"x"}"#,
            r#"{"event_message":[{"event_data":[{"object":"whatsapp_read"}]}]}"#,
            r#"{"event_name":["fbl_complaint"],"event_message":[{"event_data":[{"object":"fbl_complaint"}],"request_id":"r"}]}"#,
        ] {
            let sig = signature(body.as_bytes(), NOW_MS);
            assert_eq!(
                webhook.parse_status_at(Some(&sig), body.as_bytes(), now()),
                Ok(vec![]),
                "{body}"
            );
        }
        let big = "x".repeat(64 * 1024 + 1);
        let sig = signature(big.as_bytes(), NOW_MS);
        assert_eq!(
            webhook.parse_status_at(Some(&sig), big.as_bytes(), now()),
            Err(WebhookError::TooLarge(64 * 1024))
        );
    }

    #[test]
    fn percent_decoding_refuses_a_broken_escape() {
        assert_eq!(percent_decoded(b"a%3Db+c", true), Some(b"a=b c".to_vec()));
        assert_eq!(percent_decoded(b"a+c", false), Some(b"a+c".to_vec()));
        assert_eq!(percent_decoded(b"%3", false), None);
        assert_eq!(percent_decoded(b"%zz", false), None);
    }

    #[test]
    fn a_webhook_without_its_key_is_not_built_and_never_prints_it() {
        assert_eq!(
            ZohoWebhook::builder("").build().unwrap_err(),
            WebhookError::NotConfigured("the Zoho webhook authentication key is not set".into())
        );
        let builder = ZohoWebhook::builder("s3cr3t");
        assert!(!format!("{builder:?}").contains("s3cr3t"));
        assert!(!format!("{:?}", builder.build().unwrap()).contains("s3cr3t"));
    }
}
