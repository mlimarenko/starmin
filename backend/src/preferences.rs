//! Local presentation preferences of a mail user.
//!
//! Stalwart stays the only source of truth for everything it owns: the mailbox's identities,
//! signature and Sieve rules. Only presentation choices the native server does not own — the
//! interface language, colour mode, table density, page size and the folder opened after
//! sign-in — are stored here, keyed by the same OIDC `(issuer, subject)` that owns the session.
//! Nothing in this module reaches Stalwart.

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use utoipa::ToSchema;

use crate::error::{AppError, AppResult};

/// One message page never asks the native server for an unbounded slice.
pub(crate) const MIN_MESSAGES_PER_PAGE: u16 = 10;
/// Upper bound of a message page; the personal list route clamps to the same value.
pub(crate) const MAX_MESSAGES_PER_PAGE: u16 = 100;
/// Native mailbox ids are opaque; bound only what the column can hold.
const MAX_FOLDER_ID: usize = 255;

/// Interface language of the signed-in user.
///
/// `Auto` is the default: the browser's own language decides, and no explicit choice is
/// stored. Saving `en` or `ru` overrides it until the user picks `Auto` again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Locale {
    #[default]
    Auto,
    En,
    Ru,
}

impl Locale {
    fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::En => "en",
            Self::Ru => "ru",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "auto" => Some(Self::Auto),
            "en" => Some(Self::En),
            "ru" => Some(Self::Ru),
            _ => None,
        }
    }
}

/// Colour mode the browser uses unless the user overrides it per device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

impl Theme {
    fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "system" => Some(Self::System),
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }
}

/// Row height of the personal message list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Density {
    #[default]
    Comfortable,
    Compact,
}

impl Density {
    fn as_str(self) -> &'static str {
        match self {
            Self::Comfortable => "comfortable",
            Self::Compact => "compact",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "comfortable" => Some(Self::Comfortable),
            "compact" => Some(Self::Compact),
            _ => None,
        }
    }
}

/// Presentation preferences of one mail user. Absent row means the defaults.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Preferences {
    pub(crate) locale: Locale,
    pub(crate) theme: Theme,
    pub(crate) density: Density,
    /// Messages requested per page; the personal list route clamps to this range too.
    pub(crate) messages_per_page: u16,
    /// Native mailbox id opened after sign-in; absent opens the inbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) default_folder: Option<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            locale: Locale::default(),
            theme: Theme::default(),
            density: Density::default(),
            messages_per_page: 25,
            default_folder: None,
        }
    }
}

impl Preferences {
    /// Reject values the database constraints would otherwise reject, with a stable code.
    pub(crate) fn validate(&self) -> AppResult<()> {
        if !(MIN_MESSAGES_PER_PAGE..=MAX_MESSAGES_PER_PAGE).contains(&self.messages_per_page) {
            return Err(AppError::invalid(
                "preferences.page_size",
                format!(
                    "messages_per_page must be between {MIN_MESSAGES_PER_PAGE} and {MAX_MESSAGES_PER_PAGE}"
                ),
            ));
        }
        if let Some(folder) = &self.default_folder
            && (folder.is_empty()
                || folder.len() > MAX_FOLDER_ID
                || folder.chars().any(char::is_control))
        {
            return Err(AppError::invalid(
                "preferences.default_folder",
                "default_folder must be a native mailbox id of 1 to 255 printable characters",
            ));
        }
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct Stored {
    locale: String,
    theme: String,
    density: String,
    messages_per_page: i16,
    default_folder: Option<String>,
}

impl Stored {
    fn into_preferences(self) -> AppResult<Preferences> {
        let invalid = |field: &str| {
            AppError::internal(format!("stored preferences field {field} is invalid"))
        };
        Ok(Preferences {
            locale: Locale::parse(&self.locale).ok_or_else(|| invalid("locale"))?,
            theme: Theme::parse(&self.theme).ok_or_else(|| invalid("theme"))?,
            density: Density::parse(&self.density).ok_or_else(|| invalid("density"))?,
            messages_per_page: u16::try_from(self.messages_per_page)
                .map_err(|_| invalid("messages_per_page"))?,
            default_folder: self.default_folder,
        })
    }
}

/// The user's stored preferences, or `None` when the user has never saved any.
pub(crate) async fn load(
    db: &PgPool,
    issuer: &str,
    subject: &str,
) -> AppResult<Option<Preferences>> {
    let row: Option<Stored> = sqlx::query_as(
        "SELECT locale, theme, density, messages_per_page, default_folder \
         FROM mail_preferences WHERE issuer = $1 AND subject = $2",
    )
    .bind(issuer)
    .bind(subject)
    .fetch_optional(db)
    .await?;
    row.map(Stored::into_preferences).transpose()
}

/// Upsert the user's preferences. [`Preferences::validate`] must have run first.
pub(crate) async fn save(
    db: &PgPool,
    issuer: &str,
    subject: &str,
    preferences: &Preferences,
) -> AppResult<()> {
    sqlx::query(
        "INSERT INTO mail_preferences \
             (issuer, subject, locale, theme, density, messages_per_page, default_folder, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, now()) \
         ON CONFLICT (issuer, subject) DO UPDATE SET \
             locale = EXCLUDED.locale, theme = EXCLUDED.theme, density = EXCLUDED.density, \
             messages_per_page = EXCLUDED.messages_per_page, \
             default_folder = EXCLUDED.default_folder, updated_at = now()",
    )
    .bind(issuer)
    .bind(subject)
    .bind(preferences.locale.as_str())
    .bind(preferences.theme.as_str())
    .bind(preferences.density.as_str())
    .bind(i16::try_from(preferences.messages_per_page).unwrap_or(i16::MAX))
    .bind(&preferences.default_folder)
    .execute(db)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_preferences_validate() {
        assert!(Preferences::default().validate().is_ok());
        assert_eq!(Preferences::default().messages_per_page, 25);
    }

    #[test]
    fn page_size_outside_the_bound_is_rejected() {
        for size in [0, MIN_MESSAGES_PER_PAGE - 1, MAX_MESSAGES_PER_PAGE + 1] {
            let preferences = Preferences {
                messages_per_page: size,
                ..Preferences::default()
            };
            let error = preferences.validate().unwrap_err();
            assert_eq!(error.code(), "preferences.page_size");
        }
        let boundaries = Preferences {
            messages_per_page: MAX_MESSAGES_PER_PAGE,
            ..Preferences::default()
        };
        assert!(boundaries.validate().is_ok());
    }

    #[test]
    fn a_blank_or_control_default_folder_is_rejected() {
        for folder in [
            String::new(),
            "in\nbox".to_owned(),
            "x".repeat(MAX_FOLDER_ID + 1),
        ] {
            let preferences = Preferences {
                default_folder: Some(folder),
                ..Preferences::default()
            };
            assert_eq!(
                preferences.validate().unwrap_err().code(),
                "preferences.default_folder"
            );
        }
        let ok = Preferences {
            default_folder: Some("a1b2c3".to_owned()),
            ..Preferences::default()
        };
        assert!(ok.validate().is_ok());
    }

    #[test]
    fn stored_values_round_trip_through_the_database_representation() {
        let stored = Stored {
            locale: "ru".into(),
            theme: "dark".into(),
            density: "compact".into(),
            messages_per_page: 50,
            default_folder: None,
        };
        assert_eq!(
            stored.into_preferences().unwrap(),
            Preferences {
                locale: Locale::Ru,
                theme: Theme::Dark,
                density: Density::Compact,
                messages_per_page: 50,
                default_folder: None,
            }
        );
        let detected = Stored {
            locale: "auto".into(),
            theme: "dark".into(),
            density: "compact".into(),
            messages_per_page: 50,
            default_folder: None,
        };
        assert_eq!(detected.into_preferences().unwrap().locale, Locale::Auto);
        let bad = Stored {
            locale: "de".into(),
            theme: "dark".into(),
            density: "compact".into(),
            messages_per_page: 50,
            default_folder: None,
        };
        assert_eq!(bad.into_preferences().unwrap_err().code(), "internal");
    }

    #[test]
    fn no_explicit_choice_detects_the_browser_language() {
        assert_eq!(Locale::default(), Locale::Auto);
        assert_eq!(Preferences::default().locale, Locale::Auto);
    }
}
