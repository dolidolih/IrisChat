use notify_rust::{Notification, Timeout};
use std::path::Path;
use tracing::debug;

pub fn send_desktop_notification(
    room_name: &str,
    sender: &str,
    preview: &str,
    avatar_path: Option<&Path>,
) {
    let summary = room_name.to_string();
    let body = format!("{sender}: {preview}");
    let icon_path = avatar_path.map(|p| p.to_string_lossy().to_string());

    // Run on a lightweight thread so D-Bus / OS notification APIs never block the UI loop
    std::thread::spawn(move || {
        let mut notif = Notification::new();
        notif
            .appname("IrisChat")
            .summary(&summary)
            .body(&body)
            .timeout(Timeout::Milliseconds(5000));

        #[cfg(target_os = "linux")]
        {
            if let Some(path) = icon_path {
                notif.hint(notify_rust::Hint::ImagePath(path));
            } else {
                notif.icon(crate::config::APP_ID);
            }
        }

        #[cfg(not(target_os = "linux"))]
        {
            let _ = icon_path;
        }

        if let Err(err) = notif.show() {
            debug!("Desktop notification failed: {err}");
        }
    });
}
