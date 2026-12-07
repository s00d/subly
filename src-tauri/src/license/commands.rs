//! IPC for Subly Pro. Thin wrappers: all rules live in `License`.

use serde::Serialize;
use tauri::State;

use super::backend::ProOffer;
use super::catalog::Plan;
use super::{Entitlement, License, FREE_SUBSCRIPTION_LIMIT};
use crate::errors::AppResult;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LicenseView {
    #[serde(flatten)]
    pub entitlement: Entitlement,
    /// Purchases are possible in this build (store build).
    pub store_available: bool,
    pub free_subscription_limit: usize,
}

fn view(lic: &License, entitlement: Entitlement) -> LicenseView {
    LicenseView {
        entitlement,
        store_available: lic.backend.is_store(),
        free_subscription_limit: FREE_SUBSCRIPTION_LIMIT,
    }
}

#[tauri::command]
pub fn license_get(license: State<'_, License>) -> LicenseView {
    view(&license, license.entitlement())
}

#[tauri::command]
pub async fn license_refresh(license: State<'_, License>) -> AppResult<LicenseView> {
    let e = license.refresh().await?;
    Ok(view(&license, e))
}

#[tauri::command]
pub async fn license_restore(license: State<'_, License>) -> AppResult<LicenseView> {
    let e = license.restore().await?;
    Ok(view(&license, e))
}

#[tauri::command]
pub async fn license_products(license: State<'_, License>) -> AppResult<Vec<ProOffer>> {
    license.products().await
}

#[tauri::command]
pub async fn license_purchase(license: State<'_, License>, plan: Plan) -> AppResult<LicenseView> {
    let e = license.purchase(plan).await?;
    Ok(view(&license, e))
}

#[tauri::command]
pub fn license_manage_subscription_url(license: State<'_, License>) -> String {
    license.manage_subscription_url()
}
