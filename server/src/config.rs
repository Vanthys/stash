//! Relay settings, read from `STASH_RELAY_*` environment variables.

use std::time::Duration;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// What the relay keeps and accepts. Reported by `/health`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayConfig {
    /// Unpulled mailbox messages are dropped after this long.
    pub mailbox_retention: Duration,
    /// Blobs are dropped this long after upload.
    pub blob_retention: Duration,
    /// Keep mailboxes on disk, so they survive a restart.
    pub persist_mailboxes: bool,
    pub max_blob_bytes: usize,
    pub max_message_bytes: usize,
    /// Per mailbox. The oldest message is dropped on overflow.
    pub max_mailbox_messages: usize,
}

impl Default for RelayConfig {
    fn default() -> Self {
        Self {
            mailbox_retention: 7 * DAY,
            blob_retention: 7 * DAY,
            persist_mailboxes: false,
            max_blob_bytes: 100 * 1024 * 1024,
            max_message_bytes: 1024 * 1024,
            max_mailbox_messages: 256,
        }
    }
}

impl RelayConfig {
    pub fn from_env() -> Result<Self, String> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    /// Unset or empty variables keep their default.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        fn setting<T>(
            lookup: &impl Fn(&str) -> Option<String>,
            name: &str,
            expected: &str,
            parse: impl Fn(&str) -> Option<T>,
            default: T,
        ) -> Result<T, String> {
            match lookup(name) {
                Some(raw) if !raw.trim().is_empty() => {
                    parse(raw.trim()).ok_or_else(|| format!("{name}: expected {expected}, got `{}`", raw.trim()))
                }
                _ => Ok(default),
            }
        }

        let defaults = Self::default();
        let duration = "a duration above zero like 7d, 24h, 30m or 90s";
        let size = "a size above zero like 100MB, 512KB, 1GB or a number of bytes";
        Ok(Self {
            mailbox_retention: setting(
                &lookup,
                "STASH_RELAY_MAILBOX_RETENTION",
                duration,
                parse_duration,
                defaults.mailbox_retention,
            )?,
            blob_retention: setting(
                &lookup,
                "STASH_RELAY_BLOB_RETENTION",
                duration,
                parse_duration,
                defaults.blob_retention,
            )?,
            persist_mailboxes: setting(
                &lookup,
                "STASH_RELAY_PERSIST_MAILBOXES",
                "true or false",
                parse_bool,
                defaults.persist_mailboxes,
            )?,
            max_blob_bytes: setting(
                &lookup,
                "STASH_RELAY_MAX_BLOB_SIZE",
                size,
                parse_size,
                defaults.max_blob_bytes,
            )?,
            max_message_bytes: setting(
                &lookup,
                "STASH_RELAY_MAX_MESSAGE_SIZE",
                size,
                parse_size,
                defaults.max_message_bytes,
            )?,
            max_mailbox_messages: setting(
                &lookup,
                "STASH_RELAY_MAX_MAILBOX_MESSAGES",
                "a number above zero",
                |s| s.parse().ok().filter(|n| *n > 0),
                defaults.max_mailbox_messages,
            )?,
        })
    }

    /// The settings as JSON object members, for `/health`.
    pub(crate) fn json_members(&self) -> String {
        format!(
            r#""mailbox_retention_secs":{},"blob_retention_secs":{},"mailbox_persistent":{},"max_blob_bytes":{},"max_message_bytes":{},"max_mailbox_messages":{}"#,
            self.mailbox_retention.as_secs(),
            self.blob_retention.as_secs(),
            self.persist_mailboxes,
            self.max_blob_bytes,
            self.max_message_bytes,
            self.max_mailbox_messages
        )
    }
}

/// Splits `12mb` into `(12, "mb")`.
fn split_unit(raw: &str) -> Option<(u64, String)> {
    let digits = raw.find(|c: char| !c.is_ascii_digit()).unwrap_or(raw.len());
    let number = raw[..digits].parse().ok()?;
    Some((number, raw[digits..].trim().to_ascii_lowercase()))
}

fn parse_duration(raw: &str) -> Option<Duration> {
    let (number, unit) = split_unit(raw)?;
    let secs = match unit.as_str() {
        "s" => 1,
        "m" => 60,
        "h" => 60 * 60,
        "d" => 24 * 60 * 60,
        _ => return None,
    };
    let total = number.checked_mul(secs)?;
    (total > 0).then(|| Duration::from_secs(total))
}

/// Units are binary: `1MB` is 1024 * 1024 bytes.
fn parse_size(raw: &str) -> Option<usize> {
    let (number, unit) = split_unit(raw)?;
    let bytes: u64 = match unit.as_str() {
        "" | "b" => 1,
        "kb" => 1024,
        "mb" => 1024 * 1024,
        "gb" => 1024 * 1024 * 1024,
        _ => return None,
    };
    let total = usize::try_from(number.checked_mul(bytes)?).ok()?;
    (total > 0).then_some(total)
}

fn parse_bool(raw: &str) -> Option<bool> {
    match raw.to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from(vars: &[(&str, &str)]) -> Result<RelayConfig, String> {
        RelayConfig::from_lookup(|name| vars.iter().find(|(n, _)| *n == name).map(|(_, v)| v.to_string()))
    }

    #[test]
    fn unset_and_empty_variables_keep_the_defaults() {
        assert_eq!(from(&[]).unwrap(), RelayConfig::default());
        assert_eq!(
            from(&[("STASH_RELAY_MAILBOX_RETENTION", " ")]).unwrap(),
            RelayConfig::default()
        );
        assert_eq!(RelayConfig::default().mailbox_retention, 7 * DAY);
    }

    #[test]
    fn every_setting_is_read() {
        let config = from(&[
            ("STASH_RELAY_MAILBOX_RETENTION", "36h"),
            ("STASH_RELAY_BLOB_RETENTION", "2d"),
            ("STASH_RELAY_PERSIST_MAILBOXES", "true"),
            ("STASH_RELAY_MAX_BLOB_SIZE", "1GB"),
            ("STASH_RELAY_MAX_MESSAGE_SIZE", "512 kb"),
            ("STASH_RELAY_MAX_MAILBOX_MESSAGES", "1000"),
        ])
        .unwrap();
        assert_eq!(
            config,
            RelayConfig {
                mailbox_retention: Duration::from_secs(36 * 60 * 60),
                blob_retention: 2 * DAY,
                persist_mailboxes: true,
                max_blob_bytes: 1024 * 1024 * 1024,
                max_message_bytes: 512 * 1024,
                max_mailbox_messages: 1000,
            }
        );
    }

    #[test]
    fn a_bad_value_names_its_variable() {
        for (name, value) in [
            ("STASH_RELAY_MAILBOX_RETENTION", "7"),
            ("STASH_RELAY_BLOB_RETENTION", "0d"),
            ("STASH_RELAY_PERSIST_MAILBOXES", "maybe"),
            ("STASH_RELAY_MAX_BLOB_SIZE", "big"),
            ("STASH_RELAY_MAX_MESSAGE_SIZE", "0"),
            ("STASH_RELAY_MAX_MAILBOX_MESSAGES", "0"),
        ] {
            let err = from(&[(name, value)]).unwrap_err();
            assert!(err.starts_with(name), "{err}");
        }
    }

    #[test]
    fn sizes_and_durations_parse_with_and_without_units() {
        assert_eq!(parse_size("4096"), Some(4096));
        assert_eq!(parse_size("20MB"), Some(20 * 1024 * 1024));
        assert_eq!(parse_duration("90s"), Some(Duration::from_secs(90)));
        assert_eq!(parse_duration("30m"), Some(Duration::from_secs(1800)));
        assert_eq!(parse_duration("d"), None);
    }
}
