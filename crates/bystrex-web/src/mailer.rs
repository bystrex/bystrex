//! The mail and SMS event sender: takes events from the queue, substitutes fields
//! into active templates and sends them via SMTP, as `data/mail/*.eml` files or nowhere
//! (`[mail] transport`). SMS go to `data/sms/*.txt` files; providers are added as
//! a [`SmsTransport`] variant.
//!
//! An address or template error will not be fixed by a retry, so the event is `failed` at once;
//! a mail server failure is retried with a growing delay. If some mails were sent,
//! the event is `partial` and is not retried, so as not to send mails twice.

use std::path::PathBuf;
use std::sync::Weak;
use std::time::{Duration, Instant};

use bystrex_core::config::Config;
use bystrex_core::mail::{self as core_mail, Fields, Letter, MailTransport, SmsTransport};
use bystrex_core::mail::{SmtpConfig, SmtpTls};
use bystrex_db::mail::{self, Kind, MailEvent, Template};
use bystrex_db::Db;
use lettre::message::header::{ContentTransferEncoding, ContentType};
use lettre::message::{Body, Mailbox, Message};
use lettre::transport::smtp::authentication::Credentials;
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};

use crate::error::WebError;
use crate::state::{AppState, Inner};

/// How often to check the queue without a new event signal.
const IDLE: Duration = Duration::from_secs(5);
/// Events per pass.
const BATCH: u32 = 20;
/// How often to clean up old events.
const PURGE_EVERY: Duration = Duration::from_secs(3600);
const SMTP_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) fn spawn(state: Weak<Inner>) {
    tokio::spawn(async move {
        let mut purged: Option<Instant> = None;
        loop {
            let Some(inner) = state.upgrade() else { return };
            let notify = inner.mail_notify.clone();
            run_due(&inner).await;
            if purged.is_none_or(|at| at.elapsed() >= PURGE_EVERY) {
                let days = inner.project().config.mail.keep_days;
                if let Err(error) = mail::purge(&inner.db, days).await {
                    tracing::warn!(%error, "mail events: could not delete old ones");
                }
                purged = Some(Instant::now());
            }
            drop(inner);
            tokio::select! {
                () = notify.notified() => {}
                () = tokio::time::sleep(IDLE) => {}
            }
        }
    });
}

impl AppState {
    /// A mail event (like `CEvent::Send`): mails and SMS by the active templates
    /// of type `event` will leave the queue. Returns the event ID.
    pub async fn send_mail(&self, event: &str, fields: &Fields) -> Result<i64, WebError> {
        let id = mail::send(self.0.db.write(), event, fields).await?;
        self.0.mail_notify.notify_one();
        Ok(id)
    }

    /// Sends events that are due without waiting for the sender.
    pub async fn run_mail(&self) -> usize {
        run_due(&self.0).await
    }
}

enum Failure {
    /// A retry will not fix it: the address, an empty recipient.
    Permanent(String),
    /// A connection or mail server failure.
    Transient(String),
}

enum Done {
    Sent,
    NoTemplate,
    Partial(String),
    Failed(String),
}

struct Outbox {
    config: Config,
    data: PathBuf,
    smtp: Option<Result<AsyncSmtpTransport<Tokio1Executor>, String>>,
}

fn smtp_transport(c: &SmtpConfig) -> Result<AsyncSmtpTransport<Tokio1Executor>, String> {
    type Smtp = AsyncSmtpTransport<Tokio1Executor>;
    let builder = match c.tls {
        SmtpTls::Starttls => Smtp::starttls_relay(&c.host).map_err(|e| e.to_string())?,
        SmtpTls::Tls => Smtp::relay(&c.host).map_err(|e| e.to_string())?,
        SmtpTls::None => Smtp::builder_dangerous(&c.host),
    };
    let mut builder = builder.port(c.port()).timeout(Some(SMTP_TIMEOUT));
    if let Some(user) = &c.user {
        let password = match &c.password_env {
            Some(var) => std::env::var(var).map_err(|_| {
                format!("environment variable {var} with the SMTP password is not set")
            })?,
            None => String::new(),
        };
        builder = builder.credentials(Credentials::new(user.clone(), password));
    }
    Ok(builder.build())
}

fn message(letter: &Letter) -> Result<Message, String> {
    let parse = |a: &str| {
        a.parse::<Mailbox>()
            .map_err(|e| format!("address \"{a}\": {e}"))
    };
    let from = letter.from.trim();
    if from.is_empty() {
        return Err("no sender".into());
    }
    let to = core_mail::addresses(&letter.to);
    if to.is_empty() {
        return Err("no recipient".into());
    }
    let subject = letter.subject.replace(['\r', '\n'], " ");
    let mut builder = Message::builder()
        .from(parse(from)?)
        .subject(subject.trim());
    for a in &to {
        builder = builder.to(parse(a)?);
    }
    for a in core_mail::addresses(&letter.cc) {
        builder = builder.cc(parse(&a)?);
    }
    for a in core_mail::addresses(&letter.bcc) {
        builder = builder.bcc(parse(&a)?);
    }
    let kind = if letter.html {
        ContentType::TEXT_HTML
    } else {
        ContentType::TEXT_PLAIN
    };
    // 8bit reads as is in the mail file; long lines are handled automatically (base64).
    let body = Body::new_with_encoding(letter.body.clone(), ContentTransferEncoding::EightBit)
        .unwrap_or_else(Body::new);
    builder.header(kind).body(body).map_err(|e| e.to_string())
}

impl Outbox {
    fn new(config: Config, data: PathBuf) -> Self {
        let smtp = (config.mail.transport == MailTransport::Smtp).then(|| {
            config
                .mail
                .smtp
                .as_ref()
                .ok_or_else(|| "the [mail.smtp] section is not configured".to_owned())
                .and_then(smtp_transport)
        });
        Self { config, data, smtp }
    }

    async fn write(&self, dir: &str, name: String, bytes: &[u8]) -> Result<(), Failure> {
        let dir = self.data.join(dir);
        let fail = |e: std::io::Error| Failure::Transient(format!("{}: {e}", dir.display()));
        tokio::fs::create_dir_all(&dir).await.map_err(fail)?;
        tokio::fs::write(dir.join(name), bytes).await.map_err(fail)
    }

    async fn email(&self, event: i64, t: &Template, fields: &Fields) -> Result<(), Failure> {
        let mut letter = t.letter().fill(fields);
        if let Some(copy) = &self.config.mail.copy_to {
            letter.bcc = [letter.bcc.as_str(), copy.as_str()]
                .iter()
                .filter(|s| !s.trim().is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(", ");
        }
        let message = message(&letter).map_err(Failure::Permanent)?;
        match self.config.mail.transport {
            MailTransport::None => Ok(()),
            MailTransport::File => {
                let name = format!("{event}-{}.eml", t.id);
                self.write("mail", name, &message.formatted()).await
            }
            MailTransport::Smtp => match &self.smtp {
                Some(Ok(smtp)) => smtp.send(message).await.map(|_| ()).map_err(|e| {
                    if e.is_permanent() {
                        Failure::Permanent(e.to_string())
                    } else {
                        Failure::Transient(e.to_string())
                    }
                }),
                Some(Err(e)) => Err(Failure::Transient(e.clone())),
                None => Err(Failure::Transient(
                    "the [mail.smtp] section is not configured".into(),
                )),
            },
        }
    }

    async fn sms(&self, event: i64, t: &Template, fields: &Fields) -> Result<(), Failure> {
        let letter = t.letter().fill(fields);
        let to = core_mail::addresses(&letter.to);
        if to.is_empty() {
            return Err(Failure::Permanent("no recipient number".into()));
        }
        match self.config.sms.transport {
            SmsTransport::None => Ok(()),
            SmsTransport::File => {
                let text = format!(
                    "From: {}\nTo: {}\n\n{}\n",
                    letter.from.trim(),
                    to.join(", "),
                    letter.body
                );
                let name = format!("{event}-{}.txt", t.id);
                self.write("sms", name, text.as_bytes()).await
            }
        }
    }
}

async fn deliver(db: &Db, outbox: &Outbox, event: &MailEvent) -> Result<Done, String> {
    let active = |list: Vec<Template>| list.into_iter().filter(|t| t.active).collect::<Vec<_>>();
    let code = Some(event.event_code.as_str());
    let email = active(
        mail::templates(db, Kind::Email, code)
            .await
            .map_err(|e| e.to_string())?,
    );
    let sms = active(
        mail::templates(db, Kind::Sms, code)
            .await
            .map_err(|e| e.to_string())?,
    );
    if email.is_empty() && sms.is_empty() {
        return Ok(Done::NoTemplate);
    }
    let mut fields = core_mail::system_fields(&outbox.config);
    fields.extend(event.fields());
    let (mut sent, mut permanent, mut transient) = (0, Vec::new(), Vec::new());
    let templates = email.iter().map(|t| (t, Kind::Email));
    for (t, kind) in templates.chain(sms.iter().map(|t| (t, Kind::Sms))) {
        let result = match kind {
            Kind::Email => outbox.email(event.id, t, &fields).await,
            Kind::Sms => outbox.sms(event.id, t, &fields).await,
        };
        match result {
            Ok(()) => sent += 1,
            Err(Failure::Permanent(e)) => permanent.push(format!("template {}: {e}", t.id)),
            Err(Failure::Transient(e)) => transient.push(format!("template {}: {e}", t.id)),
        }
    }
    let failed = !transient.is_empty();
    let errors = [permanent, transient].concat().join("; ");
    Ok(match (errors.is_empty(), sent > 0) {
        (true, _) => Done::Sent,
        (false, true) => Done::Partial(errors),
        (false, false) if failed => return Err(errors),
        (false, false) => Done::Failed(errors),
    })
}

/// Sends events that are due; returns how many were processed.
pub(crate) async fn run_due(inner: &Inner) -> usize {
    let db = &inner.db;
    let due = match mail::due(db, BATCH).await {
        Ok(due) => due,
        Err(error) => {
            tracing::error!(%error, "mail queue unavailable");
            return 0;
        }
    };
    if due.is_empty() {
        return 0;
    }
    let project = inner.project();
    let outbox = Outbox::new(project.config.clone(), project.data_dir());
    for event in &due {
        let saved = match deliver(db, &outbox, event).await {
            Ok(Done::Sent) => mail::finish(db, event.id, "sent", None).await,
            Ok(Done::NoTemplate) => mail::finish(db, event.id, "no_template", None).await,
            Ok(Done::Partial(e)) => mail::finish(db, event.id, "partial", Some(&e)).await,
            Ok(Done::Failed(e)) => {
                tracing::warn!(event = %event.event_code, error = %e, "mail not sent");
                mail::finish(db, event.id, "failed", Some(&e)).await
            }
            Err(e) => {
                tracing::warn!(event = %event.event_code, attempt = event.attempts + 1, error = %e,
                    "mail not sent, will retry");
                mail::retry(db, event.id, &e).await
            }
        };
        if let Err(error) = saved {
            tracing::error!(%error, "mail queue: could not save the result");
        }
    }
    due.len()
}
