// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

//! Embedded Turkish (`tr.json`) and English (`en.json`) localization catalog
//! supporting instant runtime language switching without restarting the app.

use std::collections::HashMap;

use colab_core::LanguageCode;

const TR_CATALOG_JSON: &str = include_str!("../../../locales/tr.json");
const EN_CATALOG_JSON: &str = include_str!("../../../locales/en.json");

/// Immutable in-memory lookup table for Turkish and English UI copy.
#[derive(Debug, Clone)]
pub struct I18nCatalog {
    tr: HashMap<String, String>,
    en: HashMap<String, String>,
}

impl I18nCatalog {
    /// Parses the embedded `locales/tr.json` and `locales/en.json` dictionaries.
    ///
    /// Falls back to an empty map only if an embedded asset were ever malformed,
    /// ensuring the UI never panics on startup.
    pub fn load() -> Self {
        let tr =
            serde_json::from_str::<HashMap<String, String>>(TR_CATALOG_JSON).unwrap_or_default();
        let en =
            serde_json::from_str::<HashMap<String, String>>(EN_CATALOG_JSON).unwrap_or_default();
        Self { tr, en }
    }

    /// Resolves `key` for the requested `language`, falling back to English
    /// and finally to the raw key if missing.
    pub fn text<'a>(&'a self, language: LanguageCode, key: &'a str) -> &'a str {
        let primary = match language {
            LanguageCode::Tr => &self.tr,
            LanguageCode::En => &self.en,
        };
        if let Some(value) = primary.get(key) {
            return value.as_str();
        }
        if let Some(value) = self.en.get(key) {
            return value.as_str();
        }
        key
    }
}

#[cfg(test)]
mod tests {
    use super::I18nCatalog;
    use colab_core::LanguageCode;

    #[test]
    fn tr_and_en_catalogs_have_identical_keys() {
        let catalog = I18nCatalog::load();
        assert!(!catalog.tr.is_empty());
        assert!(!catalog.en.is_empty());
        assert_eq!(catalog.tr.len(), catalog.en.len());

        for key in catalog.en.keys() {
            assert!(
                catalog.tr.contains_key(key),
                "Turkish catalog missing key '{key}'"
            );
        }
        for key in catalog.tr.keys() {
            assert!(
                catalog.en.contains_key(key),
                "English catalog missing key '{key}'"
            );
        }
        assert_eq!(
            catalog.text(LanguageCode::Tr, "app.title"),
            "Colab Dashboard"
        );
        assert_eq!(catalog.text(LanguageCode::En, "toolbar.refresh"), "Refresh");
    }
}
