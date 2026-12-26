//! The open-source components of the running release, published by the server as plain text. Development builds carry a
//! version that has none. The text is fetched only when the user asks for it, kept until the app quits, and requested
//! without the account. The interfaces cancel by hand because a Swift task does not cancel the future it waits for.
use crate::app::{App, AppError, app_error};
use crate::errors::cloud_error;
use crate::i18n::Text;
use rokan_core::cloud::CloudError;
use rokan_https::Cancel;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub(crate) struct Components(Mutex<(Option<String>, Arc<Cancel>)>);

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl App {
    /// `None` when this release has not been published.
    pub async fn components(&self) -> Result<Option<String>, AppError> {
        let cancel = Arc::new(Cancel::default());
        {
            let mut state = self.components.0.lock().unwrap();
            if state.0.is_some() {
                return Ok(state.0.clone());
            }
            std::mem::replace(&mut state.1, cancel.clone()).abort();
        }
        let core = self.core.clone();
        let fetched = self.core.exec(async move { Ok(core.backend.components(cancel).await) }).await?;
        match fetched {
            Ok(text) => Ok(self.components.0.lock().unwrap().0.insert(text).clone().into()),
            Err(CloudError::NotFound) => Ok(None),
            Err(error @ (CloudError::Network(_) | CloudError::RateLimited { .. })) => Err(app_error(&Text::new(cloud_error(&error)))),
            Err(_) => Err(app_error(&Text::new("error-cloud-server"))),
        }
    }

    pub fn cancel_components(&self) {
        self.components.0.lock().unwrap().1.abort();
    }
}

#[cfg(test)]
mod tests {
    use crate::app::AppError;
    use crate::backend::{
        BackendError,
        mock::{MockScenario, method},
    };
    use crate::{i18n, testing::make};

    #[tokio::test]
    async fn the_list_is_fetched_once_and_a_failure_can_be_retried() {
        let (app, mock, _) = make(MockScenario::Showcase).await;
        assert_eq!(mock.count(method::COMPONENTS), 0);
        mock.set_components_missing(true);
        assert_eq!(app.components().await, Ok(None));
        mock.set_components_missing(false);
        mock.fail_next(method::COMPONENTS, BackendError::Unavailable);
        let Err(AppError::Failed { message }) = app.components().await else {
            panic!("the first call fails")
        };
        assert_eq!(message, i18n::t("error-cloud-network"));
        let text = app.components().await.unwrap().unwrap();
        assert!(text.lines().count() > 10_000);
        assert_eq!(app.components().await, Ok(Some(text)));
        assert_eq!(mock.count(method::COMPONENTS), 3);
    }

    #[tokio::test]
    async fn a_cancelled_request_leaves_nothing_behind() {
        let (app, mock, _) = make(MockScenario::Showcase).await;
        let gate = mock.gate(method::COMPONENTS, 1);
        let pending = tokio::spawn({
            let app = app.clone();
            async move { app.components().await }
        });
        gate.entered().await;
        app.cancel_components();
        gate.release();
        assert!(pending.await.unwrap().is_err());
        assert!(app.components().await.unwrap().is_some());
        assert_eq!(mock.count(method::COMPONENTS), 2);
    }
}
