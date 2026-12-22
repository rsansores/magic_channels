//! The recording provider, as an application's tests drive it through the
//! channel traits.

#![cfg(feature = "testing")]

use magic_channels::testing::{Call, Channel, Recorder};
use magic_channels::{
    Body, Category, Chat, Mailer, Message, NewTemplate, Refusal, RemoteTemplate, SendError,
    SettingsCheck, Template, TemplateCatalog, WhatsApp,
};
use std::sync::Arc;
use std::time::Duration;

fn mail(to: &str) -> Message {
    Message::new(to, Body::text("Hi {{name}}").subject("For {{name}}")).with("name", "Ana")
}

fn remote(name: &str, status: &str) -> RemoteTemplate {
    RemoteTemplate {
        id: format!("id-{name}"),
        name: name.into(),
        language: "en_US".into(),
        status: status.into(),
        category: Some("UTILITY".into()),
        body: "Order {{order}} is ready.".into(),
        rejected_reason: None,
    }
}

fn failed() -> SendError {
    SendError::Failed("HTTP 503 Service Unavailable: ".into())
}

#[tokio::test]
async fn unscripted_it_takes_every_message_and_keeps_it_by_channel() {
    let provider = Arc::new(Recorder::new());
    let mailer: Arc<dyn Mailer> = provider.clone();
    let whatsapp: Arc<dyn WhatsApp> = provider.clone();
    let chat: Arc<dyn Chat> = provider.clone();
    let order = Message::new(
        "+15550100",
        Template::new("order_ready")
            .language("en_US")
            .uses(["order"]),
    )
    .with("order", "A-1042")
    .reference("job:7");
    mailer.send(&mail("ana@example.com")).await.unwrap();
    whatsapp.send(&order).await.unwrap();
    let deployed = Message::new("town-square", Body::text("Deployed {{v}}")).with("v", "1.2");
    chat.post(&deployed).await.unwrap();

    let sent = provider.sent();
    let channels: Vec<_> = sent.iter().map(|s| s.channel).collect();
    assert_eq!(channels, [Channel::Email, Channel::WhatsApp, Channel::Chat]);
    assert_eq!(sent[1].message, order, "kept as it was handed");
    assert_eq!(sent[1].variable("order"), Some("A-1042"));
    assert_eq!(sent[1].variable("name"), None);
    assert_eq!(sent[1].message.reference.as_deref(), Some("job:7"));

    let email = &provider.sent_on(Channel::Email)[0];
    let body = email.rendered().unwrap();
    assert_eq!(body.subject.as_deref(), Some("For Ana"));
    assert_eq!(body.text, "Hi Ana");
    assert_eq!(
        provider.sent_on(Channel::Chat)[0].rendered().unwrap().text,
        "Deployed 1.2"
    );
    assert_eq!(
        provider.sent_on(Channel::WhatsApp)[0].rendered(),
        Err(SendError::Invalid(
            "the message is the template `order_ready`, not a body".into()
        ))
    );
}

#[tokio::test]
async fn a_message_it_cannot_fill_is_taken_and_reads_as_invalid() {
    let provider = Recorder::new();
    let unfilled = Message::new("ana@example.com", Body::text("Hi {{name}}"));
    Mailer::send(&provider, &unfilled).await.unwrap();
    assert_eq!(
        provider.sent()[0].rendered(),
        Err(SendError::Invalid("no value for `name`".into()))
    );
}

#[tokio::test]
async fn a_scripted_refusal_answers_every_send_of_its_channel_and_keeps_nothing() {
    let provider = Recorder::new();
    let unreachable = SendError::Unreachable("connection refused".into());
    provider.when(Channel::WhatsApp).refuse(unreachable.clone());
    let to = Message::new("+15550100", Body::text("Hi"));
    for _ in 0..3 {
        assert_eq!(
            WhatsApp::send(&provider, &to).await,
            Err(unreachable.clone())
        );
    }
    let sent = Mailer::send(&provider, &mail("ana@example.com")).await;
    assert_eq!(sent, Ok(()));
    assert!(provider.sent_on(Channel::WhatsApp).is_empty());
    assert_eq!(provider.sent_on(Channel::Email).len(), 1);
}

#[tokio::test]
async fn the_newest_script_answers_and_a_take_undoes_a_refusal() {
    let provider = Recorder::new();
    provider.when(Channel::Email).refuse(SendError::Timeout);
    let first = Mailer::send(&provider, &mail("a@example.com")).await;
    assert_eq!(first, Err(SendError::Timeout));
    provider.when(Channel::Email).take();
    let second = Mailer::send(&provider, &mail("a@example.com")).await;
    assert_eq!(second, Ok(()));
    assert_eq!(provider.sent().len(), 1);
}

#[tokio::test]
async fn a_counted_script_answers_its_calls_then_the_one_before_answers() {
    let provider = Recorder::new();
    provider.when(Channel::Email).times(2).refuse(failed());
    let mut answers = Vec::new();
    for _ in 0..4 {
        answers.push(Mailer::send(&provider, &mail("a@example.com")).await);
    }
    assert_eq!(answers, [Err(failed()), Err(failed()), Ok(()), Ok(())]);

    provider.when(Channel::Email).refuse(SendError::Timeout);
    provider.when(Channel::Email).once().take();
    let once = Mailer::send(&provider, &mail("a@example.com")).await;
    assert_eq!(once, Ok(()));
    let after = Mailer::send(&provider, &mail("a@example.com")).await;
    assert_eq!(after, Err(SendError::Timeout));

    provider.when(Channel::Email).times(0).take();
    let none = Mailer::send(&provider, &mail("a@example.com")).await;
    assert_eq!(
        none,
        Err(SendError::Timeout),
        "a script of no calls answers none"
    );
}

#[tokio::test]
async fn a_script_to_a_recipient_answers_only_their_messages() {
    let provider = Recorder::new();
    provider
        .when(Channel::Email)
        .to("juan@example.com")
        .once()
        .refuse(failed());
    provider
        .when(Channel::Email)
        .to("luis@example.com")
        .refuse(SendError::Timeout);
    let mut answers = Vec::new();
    for to in ["rosa", "juan", "luis", "ana", "juan", "luis"] {
        let message = mail(&format!("{to}@example.com"));
        answers.push(Mailer::send(&provider, &message).await);
    }
    assert_eq!(
        answers,
        [
            Ok(()),
            Err(failed()),
            Err(SendError::Timeout),
            Ok(()),
            Ok(()),
            Err(SendError::Timeout)
        ]
    );
    let took: Vec<_> = provider.sent().into_iter().map(|s| s.message.to).collect();
    assert_eq!(
        took,
        ["rosa@example.com", "ana@example.com", "juan@example.com"]
    );
    provider
        .when(Channel::WhatsApp)
        .to("juan@example.com")
        .refuse(failed());
    let post = Message::new("juan@example.com", Body::text("Hi"));
    assert_eq!(
        Chat::post(&provider, &post).await,
        Ok(()),
        "another channel"
    );
}

#[tokio::test]
async fn a_hanging_provider_never_answers_and_the_callers_timeout_gives_up() {
    let provider = Recorder::new();
    provider.when(Channel::Email).hang();
    let message = mail("a@example.com");
    let slow =
        tokio::time::timeout(Duration::from_millis(50), Mailer::send(&provider, &message)).await;
    assert!(slow.is_err(), "no answer in time");
    assert!(provider.sent().is_empty());
    provider.when(Channel::Email).take();
    assert_eq!(Mailer::send(&provider, &message).await, Ok(()));

    provider.when_asked(Call::List).once().hang();
    let listing = tokio::time::timeout(Duration::from_millis(50), provider.list()).await;
    assert!(listing.is_err());
    assert_eq!(provider.list().await, Ok(vec![]));
}

#[tokio::test]
async fn it_lists_the_templates_it_holds_in_the_order_held() {
    let provider = Recorder::new();
    assert_eq!(provider.list().await, Ok(vec![]));
    provider.hold(remote("order_ready", "PENDING"));
    provider.hold(remote("welcome", "APPROVED"));
    provider.hold(remote("order_ready", "APPROVED"));
    let mut spanish = remote("welcome", "APPROVED");
    spanish.language = "es_MX".into();
    provider.hold(spanish.clone());
    let listed = provider.list().await.unwrap();
    let held: Vec<_> = listed
        .iter()
        .map(|t| (t.name.as_str(), t.language.as_str(), t.status.as_str()))
        .collect();
    assert_eq!(
        held,
        [
            ("welcome", "en_US", "APPROVED"),
            ("order_ready", "en_US", "APPROVED"),
            ("welcome", "es_MX", "APPROVED")
        ]
    );
    assert_eq!(provider.templates(), listed);

    provider.hold_only([remote("welcome", "APPROVED"), spanish]);
    assert_eq!(provider.list().await.unwrap().len(), 2);
    provider.hold_only([]);
    assert_eq!(provider.list().await, Ok(vec![]));

    provider.when_asked(Call::List).refuse(SendError::Timeout);
    assert_eq!(provider.list().await, Err(SendError::Timeout));
}

#[tokio::test]
async fn a_template_submitted_is_kept_and_held_pending() {
    let provider = Arc::new(Recorder::new());
    let catalog: Arc<dyn TemplateCatalog> = provider.clone();
    let template = NewTemplate::new("order_ready", "en_US", "Order {{order}} is ready.")
        .example("order", "A-1042");
    let created = catalog.create(template.clone()).await.unwrap();
    assert_eq!(
        created,
        RemoteTemplate {
            id: "created-1".into(),
            name: "order_ready".into(),
            language: "en_US".into(),
            status: "PENDING".into(),
            category: Some("UTILITY".into()),
            body: "Order {{order}} is ready.".into(),
            rejected_reason: None,
        }
    );
    let promo = NewTemplate::new("promo", "en_US", "Sale.").category(Category::Marketing);
    let second = catalog.create(promo.clone()).await.unwrap();
    assert_eq!(second.id, "created-2");
    assert_eq!(second.category.as_deref(), Some("MARKETING"));
    assert_eq!(provider.created(), [template, promo]);
    assert_eq!(catalog.list().await.unwrap(), [created, second]);

    let refused = SendError::Refused(Refusal::other("no new templates"));
    provider.when_asked(Call::Create).refuse(refused.clone());
    let third = NewTemplate::new("third", "en_US", "Hi.");
    assert_eq!(catalog.create(third).await, Err(refused));
    assert_eq!(provider.created().len(), 2, "a refused one is not kept");
    assert_eq!(catalog.list().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_check_takes_the_settings_unless_scripted_and_every_one_is_counted() {
    let provider = Arc::new(Recorder::new());
    let check: Arc<dyn SettingsCheck> = provider.clone();
    assert_eq!(check.check().await, Ok(()));
    let expired = SendError::Refused(Refusal::other("the access token has expired"));
    provider.when_asked(Call::Check).refuse(expired.clone());
    assert_eq!(check.check().await, Err(expired));
    assert_eq!(provider.checks(), 2);
}

#[tokio::test]
async fn forgetting_clears_what_was_kept_and_keeps_the_scripts_and_templates() {
    let provider = Recorder::new();
    provider.when(Channel::WhatsApp).refuse(SendError::Timeout);
    provider.hold(remote("welcome", "APPROVED"));
    let sent = Mailer::send(&provider, &mail("a@example.com")).await;
    assert_eq!(sent, Ok(()));
    let template = NewTemplate::new("n", "en_US", "Hi.");
    provider.create(template).await.unwrap();
    provider.check().await.unwrap();
    provider.forget();
    assert!(provider.sent().is_empty());
    assert!(provider.created().is_empty());
    assert_eq!(provider.checks(), 0);
    assert_eq!(provider.templates().len(), 2);
    let again = NewTemplate::new("m", "en_US", "Hi.");
    assert_eq!(provider.create(again).await.unwrap().id, "created-2");
    let ids: Vec<_> = provider.templates().into_iter().map(|t| t.id).collect();
    assert_eq!(ids, ["id-welcome", "created-1", "created-2"], "no id twice");
    let to = Message::new("+15550100", Body::text("Hi"));
    assert_eq!(
        WhatsApp::send(&provider, &to).await,
        Err(SendError::Timeout)
    );
}

#[tokio::test]
async fn one_recorder_is_shared_by_concurrent_senders() {
    let provider = Arc::new(Recorder::new());
    let sends: Vec<_> = (0..32)
        .map(|i| {
            let mailer: Arc<dyn Mailer> = provider.clone();
            tokio::spawn(async move { mailer.send(&mail(&format!("{i}@example.com"))).await })
        })
        .collect();
    for send in sends {
        send.await.unwrap().unwrap();
    }
    assert_eq!(provider.sent().len(), 32);
}
