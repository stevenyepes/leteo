/// Whether removing an Item is safe by default or needs the user's judgement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Safety {
    /// Emerald: the space regenerates on its own once removed.
    Regenerates,
    /// Amber: the user's decision. Such an Item is never pre-selected.
    YourCall,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serialises_to_kebab_case() {
        assert_eq!(
            serde_json::to_string(&Safety::Regenerates).unwrap(),
            r#""regenerates""#
        );
        assert_eq!(
            serde_json::to_string(&Safety::YourCall).unwrap(),
            r#""your-call""#
        );
    }
}
