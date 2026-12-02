//! Pemakaian penyimpanan dari `Quota/get`.

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct QuotaInfo {
    pub used: u64,
    pub limit: Option<u64>,
    pub name: String,
}

/// Ambil kuota jenis `octets` saja; jenis lain diabaikan.
pub fn parse_quota(v: &Value) -> Vec<QuotaInfo> {
    v["list"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["resourceType"].as_str() == Some("octets"))
        .map(|item| {
            let limit = item["hardLimit"].as_u64().filter(|n| *n > 0);
            QuotaInfo {
                used: item["used"].as_u64().unwrap_or(0),
                limit,
                name: item["name"].as_str().unwrap_or("Penyimpanan").to_string(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn daftar_kosong() {
        assert!(parse_quota(&json!({ "list": [] })).is_empty());
        assert!(parse_quota(&json!({})).is_empty());
    }

    #[test]
    fn satu_item_dengan_batas() {
        let v = json!({ "list": [{ "resourceType": "octets", "used": 1024, "hardLimit": 2048, "name": "Akun" }] });
        assert_eq!(parse_quota(&v), vec![QuotaInfo { used: 1024, limit: Some(2048), name: "Akun".into() }]);
    }

    #[test]
    fn tanpa_batas_hardlimit_nol_dianggap_tidak_terbatas() {
        let v = json!({ "list": [{ "resourceType": "octets", "used": 5 }] });
        assert_eq!(parse_quota(&v)[0].limit, None);
        let nol = json!({ "list": [{ "resourceType": "octets", "used": 5, "hardLimit": 0 }] });
        assert_eq!(parse_quota(&nol)[0].limit, None);
    }

    #[test]
    fn jenis_lain_diabaikan() {
        let v = json!({ "list": [{ "resourceType": "count", "used": 3, "hardLimit": 10 }] });
        assert!(parse_quota(&v).is_empty());
    }
}
