//! Template preparation for explicitly selected JetStream operations, not topology administration.
use rustman_domain::request::NatsDefinition;
use rustman_protocol_api::nats::NatsCommand;

use crate::environment::TemplateContext;

pub fn prepare_jetstream_publish(
    input: &NatsDefinition,
    context: &TemplateContext,
) -> Result<NatsCommand, String> {
    if !input.reply.is_empty() {
        return Err(
            "Clear Reply before JetStream Publish; confirmation uses an owned inbox".into(),
        );
    }
    let settings = input
        .jetstream
        .as_ref()
        .ok_or("JetStream settings are missing")?;
    let NatsCommand::Publish {
        subject,
        headers,
        payload,
        ..
    } = super::prepare_send(input, super::SendKind::Publish, context)?
    else {
        return Err("Expected prepared publish input".into());
    };
    let resolve = |value: &str| context.resolve(value).map_err(|error| error.to_string());
    let command = NatsCommand::JetStreamPublish {
        stream: resolve(&settings.stream)?,
        subject,
        headers,
        payload,
        message_id: if settings.message_id.is_empty() {
            None
        } else {
            Some(resolve(&settings.message_id)?)
        },
    };
    command.validate().map_err(|error| error.to_string())?;
    Ok(command)
}

pub fn prepare_jetstream_fetch(
    input: &NatsDefinition,
    context: &TemplateContext,
) -> Result<NatsCommand, String> {
    input.validate_for_save()?;
    let settings = input
        .jetstream
        .as_ref()
        .ok_or("JetStream settings are missing")?;
    let resolve = |value: &str| context.resolve(value).map_err(|error| error.to_string());
    let command = NatsCommand::JetStreamFetch {
        stream: resolve(&settings.stream)?,
        consumer: resolve(&settings.consumer)?,
        max_messages: settings.max_messages.into(),
    };
    command.validate().map_err(|error| error.to_string())?;
    Ok(command)
}
