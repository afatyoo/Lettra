//! Cek pembaruan. Pengguna memilih versi stabil saja, atau ikut versi beta.
//! Mengunduh dan memasangnya tetap lewat perintah milik tauri-plugin-updater.

use serde::Serialize;
use tauri::{Manager, ResourceId, Runtime, Url, Webview};
use tauri_plugin_updater::UpdaterExt;

const STABLE: &str = "https://github.com/afatyoo/Lettra/releases/download/updater/latest.json";
const BETA: &str = "https://github.com/afatyoo/Lettra/releases/download/updater/beta.json";

/// Alamat yang dibaca berurutan; yang kedua dipakai kalau yang pertama gagal.
fn feeds(beta: bool) -> Vec<&'static str> {
    if beta { vec![BETA, STABLE] } else { vec![STABLE] }
}

/// Bentuknya mengikuti yang dibutuhkan kelas `Update` di @tauri-apps/plugin-updater.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    rid: ResourceId,
    current_version: String,
    version: String,
    raw_json: serde_json::Value,
}

#[tauri::command]
pub async fn check_update<R: Runtime>(webview: Webview<R>, beta: bool) -> Result<Option<Found>, String> {
    let urls = feeds(beta).into_iter().map(|u| Url::parse(u).map_err(|e| e.to_string())).collect::<Result<_, _>>()?;
    find(&webview, urls).await
}

async fn find<R: Runtime>(webview: &Webview<R>, urls: Vec<Url>) -> Result<Option<Found>, String> {
    let updater = webview.updater_builder().endpoints(urls).and_then(|b| b.build()).map_err(|e| e.to_string())?;
    let update = updater.check().await.map_err(|e| e.to_string())?;
    Ok(update.map(|u| Found {
        current_version: u.current_version.clone(),
        version: u.version.clone(),
        raw_json: u.raw_json.clone(),
        rid: webview.resources_table().add(u),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versi_beta_hanya_untuk_yang_memilih() {
        assert_eq!(feeds(false), [STABLE]);
        assert_eq!(feeds(true), [BETA, STABLE]);
    }

    /// Kelas Update di sisi web membaca rid dan currentVersion.
    #[test]
    fn nama_kolom_sesuai_plugin() {
        let v = serde_json::to_value(Found { rid: 7, current_version: "0.1.0".into(), version: "0.2.0".into(), raw_json: serde_json::json!({}) }).unwrap();
        assert_eq!(v, serde_json::json!({ "rid": 7, "currentVersion": "0.1.0", "version": "0.2.0", "rawJson": {} }));
    }

    #[test]
    fn alamat_stabil_sama_dengan_konfigurasi() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(conf["plugins"]["updater"]["endpoints"], serde_json::json!([STABLE]));
    }
}
