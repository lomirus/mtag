use super::Database;
use super::types::AppSettings;
use anyhow::{Result, anyhow};
use rusqlite::{OptionalExtension, params};

impl Database {
    pub fn get_settings(&self) -> Result<AppSettings> {
        let mut settings = AppSettings::default();
        if let Some(lang) = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'language'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            if matches!(lang.as_str(), "en" | "zh-CN" | "zh-TW") {
                settings.language = lang;
            }
        }
        if let Some(action) = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'double_click_action'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            if matches!(action.as_str(), "web" | "system") {
                settings.double_click_action = action;
            }
        }
        if let Some(hide_filtered) = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'hide_filtered_tags'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            settings.hide_filtered_tags = matches!(hide_filtered.as_str(), "1" | "true");
        }
        if let Some(lan_share) = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = 'lan_share'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            settings.lan_share = matches!(lan_share.as_str(), "1" | "true");
        }
        Ok(settings)
    }

    pub fn update_settings(&self, settings: &AppSettings) -> Result<AppSettings> {
        if !matches!(settings.language.as_str(), "en" | "zh-CN" | "zh-TW") {
            return Err(anyhow!(
                "Unsupported language '{}'. Allowed: en, zh-CN, zh-TW",
                settings.language
            ));
        }
        if !matches!(settings.double_click_action.as_str(), "web" | "system") {
            return Err(anyhow!(
                "Unsupported double_click_action '{}'. Allowed: web, system",
                settings.double_click_action
            ));
        }
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES ('language', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![settings.language],
        )?;
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES ('double_click_action', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![settings.double_click_action],
        )?;
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES ('hide_filtered_tags', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![if settings.hide_filtered_tags { "1" } else { "0" }],
        )?;
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES ('lan_share', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![if settings.lan_share { "1" } else { "0" }],
        )?;
        self.get_settings()
    }
}
