use tauri::Manager;
use crate::errors::AppError;

#[tauri::command]
pub async fn app_ready(app: tauri::AppHandle) -> Result<(), AppError> {
    if let Some(splash) = app.get_webview_window("splashscreen") {
        let _ = splash.close();
    }
    if let Some(main) = app.get_webview_window("main") {
        let _ = main.show();
        let _ = main.set_focus();
    }

    // After DB + UI are up, refresh home-screen widget data (setup may run before the webview is ready).
    #[cfg(any(target_os = "ios", target_os = "android"))]
    crate::widget_snapshot::export_widget_snapshot_from_app(&app);

    // Re-check Subly Pro with the store in the background (Play Billing connects asynchronously,
    // so a first failure is retried once a few seconds later).
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        let license = handle.state::<crate::license::License>();
        if license.entitlement().source == crate::license::EntitlementSource::PaidPlatform {
            return;
        }
        let before = license.entitlement().verified_at;
        let _ = license.refresh().await;
        if license.entitlement().verified_at == before {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            let _ = license.refresh().await;
        }
    });

    Ok(())
}
