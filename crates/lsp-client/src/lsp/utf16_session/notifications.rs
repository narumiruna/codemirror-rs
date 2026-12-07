use super::{SessionError, Utf16Session, Utf16SessionHost, command::bound};
use crate::lsp::{
    Utf16NotificationAction, Utf16NotificationConfig, Utf16NotificationExtension,
    Utf16WindowMessage,
};

impl Utf16Session {
    /// The current bundle inserts diagnostics in the extension list. The
    /// deprecated bundle does not. Clients may insert handlers on either side.
    pub fn notification_config<'a>(&self) -> Utf16NotificationConfig<'a> {
        let mut config = Utf16NotificationConfig::default();
        if self.bundle.diagnostics_sync_delay().is_some() {
            config
                .extensions
                .push(Utf16NotificationExtension::Diagnostics);
        }
        config
    }

    pub(super) fn route_notification(
        &self,
        host: &mut impl Utf16SessionHost,
        handlers: &mut Utf16NotificationConfig<'_>,
        method: &str,
        params: Option<&str>,
    ) -> Result<(), SessionError> {
        let action = self
            .client
            .route_notification(handlers, method, params, || {
                let mut displayed = self.client.with_workspace(|ws| ws.document_ids());
                displayed.retain(|id| {
                    host.view(id.uri())
                        .is_some_and(|v| bound(&self.client, v, id))
                });
                displayed
            })?;
        match action {
            None => (),
            Some(Utf16NotificationAction::Diagnostics(batch)) => {
                if let Some(view) =
                    super::command::authorized_view(&self.client, batch.target(), host)
                    && self.client.with_workspace(|ws| batch.is_current(ws))
                {
                    let plan = crate::lint::utf16::batch::set_diagnostics(
                        view.state(),
                        batch.diagnostics,
                    )?;
                    view.dispatch(&[plan.as_spec()])?;
                }
            }
            Some(Utf16NotificationAction::Window(Utf16WindowMessage::Log { level, message })) => {
                host.log_message(level, &message)
            }
            Some(Utf16NotificationAction::Window(action)) => {
                if let Utf16WindowMessage::Show { target, .. } = &action
                    && let Some(view) = super::command::authorized_view(&self.client, target, host)
                    && let Some(dialog) = self
                        .client
                        .with_workspace(|ws| action.dialog(ws, target, view.state()))
                {
                    view.dispatch(&[dialog.transaction()])?;
                }
            }
        }
        Ok(())
    }
}
