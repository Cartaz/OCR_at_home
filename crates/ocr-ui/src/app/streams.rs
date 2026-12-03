//! Event sources for the `iced` subscriptions.

use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;

use super::Message;

/// Receiver a subscription reads from. Its identity is the shared slot, so the
/// subscription stays the same one for the whole life of the application.
pub(super) struct Source<T>(pub(super) Arc<Mutex<Option<mpsc::UnboundedReceiver<T>>>>);

impl<T> std::hash::Hash for Source<T> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

pub(super) fn stream_from_source<T: Send + 'static>(
    source: &Source<T>,
) -> impl iced::futures::Stream<Item = T> + use<T> {
    let rx_slot = Arc::clone(&source.0);
    iced::stream::channel(
        64,
        move |mut output: iced::futures::channel::mpsc::Sender<T>| async move {
            let rx = rx_slot.lock().ok().and_then(|mut g| g.take());
            if let Some(mut rx) = rx {
                while let Some(item) = rx.recv().await {
                    if iced::futures::SinkExt::send(&mut output, item)
                        .await
                        .is_err()
                    {
                        break;
                    }
                }
            }
            std::future::pending::<()>().await;
        },
    )
}

pub(super) fn unix_signals_stream() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(
        4,
        |mut output: iced::futures::channel::mpsc::Sender<Message>| async move {
            let mut sigterm =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).ok();
            let mut sigint =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt()).ok();

            let wait_term = async {
                if let Some(s) = sigterm.as_mut() {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            let wait_int = async {
                if let Some(s) = sigint.as_mut() {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            };

            tokio::select! {
                _ = wait_term => {
                    tracing::info!("Segnale SIGTERM ricevuto, arresto in corso...");
                    let _ = iced::futures::SinkExt::send(&mut output, Message::SignalQuit).await;
                }
                _ = wait_int => {
                    tracing::info!("Segnale SIGINT ricevuto, arresto in corso...");
                    let _ = iced::futures::SinkExt::send(&mut output, Message::SignalQuit).await;
                }
            }

            // Second signal forces immediate termination if graceful shutdown stalls.
            let wait_term2 = async {
                if let Some(s) = sigterm.as_mut() {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            let wait_int2 = async {
                if let Some(s) = sigint.as_mut() {
                    s.recv().await;
                } else {
                    std::future::pending::<()>().await;
                }
            };
            tokio::select! {
                _ = wait_term2 => std::process::exit(143),
                _ = wait_int2 => std::process::exit(130),
            }
        },
    )
}
