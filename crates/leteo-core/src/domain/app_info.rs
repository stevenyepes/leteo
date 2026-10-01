/// Facts about the running application that the UI displays.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    /// The product version, e.g. `0.1.0`.
    pub version: String,
}

impl AppInfo {
    /// Builds an [`AppInfo`] reporting `version`.
    pub fn new(version: impl Into<String>) -> Self {
        Self {
            version: version.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_keeps_the_version() {
        assert_eq!(AppInfo::new("1.2.3").version, "1.2.3");
    }

    #[test]
    fn serialises_to_camel_case_json() {
        let json = serde_json::to_string(&AppInfo::new("1.2.3")).unwrap();
        assert_eq!(json, r#"{"version":"1.2.3"}"#);
    }
}
