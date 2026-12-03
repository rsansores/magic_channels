//! A provider written outside the crate: a mailer that prints instead of
//! sending, held as `Arc<dyn Mailer>` like any other, and chosen at start-up.
//!
//! ```sh
//! cargo run --example custom_provider
//! ```

use magic_channels::{async_trait, Body, Content, Disabled, Mailer, Message, SendError};
use std::sync::Arc;

/// Prints each mail instead of sending it.
struct Printer;

#[async_trait]
impl Mailer for Printer {
    async fn send(&self, message: &Message) -> Result<(), SendError> {
        let Content::Body(body) = &message.content else {
            return Err(SendError::Invalid("the printer takes bodies only".into()));
        };
        let body = body.render(&message.variables)?;
        println!("to: {}", message.to);
        println!("subject: {}", body.subject.unwrap_or_default());
        println!("{}", body.text);
        Ok(())
    }
}

#[tokio::main]
async fn main() {
    let provider = std::env::args().nth(1).unwrap_or_else(|| "printer".into());
    let mailer: Arc<dyn Mailer> = match provider.as_str() {
        "printer" => Arc::new(Printer),
        _ => Arc::new(Disabled),
    };
    let message = Message::new(
        "ana@example.com",
        Body::text("Hello {{name}}").subject("Hi {{name}}"),
    )
    .with("name", "Ana");
    match mailer.send(&message).await {
        Ok(()) => println!("sent"),
        Err(e) => println!(
            "not sent ({}): {e}",
            if e.is_transient() {
                "transient"
            } else {
                "final"
            }
        ),
    }
}
