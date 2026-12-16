use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapturedAlertRule {
    pub signature: String,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum FilterMode {
    #[default]
    Passthrough,
    AllowOnly,
    Exclude,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct EffectiveFilterConfig {
    pub mode: FilterMode,
    pub listening: bool,
    pub signatures: Vec<String>,
}

#[derive(Debug, Clone)]
struct SourceRoutingEntry {
    normalized_url: String,
    special_mode: bool,
    listening: bool,
    rules: Vec<CapturedAlertRule>,
}

/// Normalizes an alert endpoint URL so two layers sharing the same alert box URL match reliably
/// regardless of whitespace or host casing while preserving tokens/query params.
pub fn normalize_alert_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let Some(scheme_end) = trimmed.find("://") else {
        return trimmed.to_string();
    };
    let scheme = trimmed[..scheme_end].to_ascii_lowercase();
    let after_scheme = &trimmed[scheme_end + 3..];
    let (host_port, rest) = match after_scheme.find(['/', '?', '#']) {
        Some(idx) => (&after_scheme[..idx], &after_scheme[idx..]),
        None => (after_scheme, ""),
    };
    let norm_host = host_port.to_ascii_lowercase();
    let norm_rest = if rest == "/" { "" } else { rest };
    format!("{scheme}://{norm_host}{norm_rest}")
}

pub fn parse_rules_json(raw: &str) -> Vec<CapturedAlertRule> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let parsed: Vec<CapturedAlertRule> = serde_json::from_str(trimmed).unwrap_or_default();
    dedup_rules(parsed)
}

pub fn serialize_rules_json(rules: &[CapturedAlertRule]) -> String {
    serde_json::to_string(rules).unwrap_or_else(|_| "[]".to_string())
}

pub fn dedup_rules(rules: Vec<CapturedAlertRule>) -> Vec<CapturedAlertRule> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for mut r in rules {
        let sig = r.signature.trim().to_string();
        if sig.is_empty() || !seen.insert(sig.clone()) {
            continue;
        }
        r.signature = sig;
        if r.label.trim().is_empty() {
            r.label = r.signature.clone();
        } else {
            r.label = r.label.trim().to_string();
        }
        out.push(r);
    }
    out
}

pub fn format_tags_summary(rules: &[CapturedAlertRule]) -> String {
    if rules.is_empty() {
        return "None captured yet".to_string();
    }
    rules
        .iter()
        .map(|r| format!("[{}]", r.label))
        .collect::<Vec<String>>()
        .join("  ")
}

pub fn format_listen_status(listening: bool, count: usize) -> String {
    if listening {
        "LISTENING — Send an alert now...".to_string()
    } else if count == 0 {
        "Idle — click 'Listen for Alert' then send one alert.".to_string()
    } else {
        format!("{count} alert tag(s) active — click 'Manage / Delete Tags (x)' to remove with ×.")
    }
}

#[derive(Debug, Default)]
pub struct AlertRoutingRegistry {
    sources: BTreeMap<u64, SourceRoutingEntry>,
}

impl AlertRoutingRegistry {
    pub fn register_or_update(
        &mut self,
        source_id: u64,
        url: &str,
        special_mode: bool,
        listening: bool,
        rules: Vec<CapturedAlertRule>,
    ) -> Vec<(u64, EffectiveFilterConfig)> {
        let norm_url = normalize_alert_url(url);
        let prev_url = self
            .sources
            .get(&source_id)
            .map(|e| e.normalized_url.clone())
            .unwrap_or_default();

        self.sources.insert(
            source_id,
            SourceRoutingEntry {
                normalized_url: norm_url.clone(),
                special_mode,
                listening,
                rules: dedup_rules(rules),
            },
        );

        let mut affected_ids = BTreeSet::new();
        affected_ids.insert(source_id);
        for (&id, entry) in &self.sources {
            if (!norm_url.is_empty() && entry.normalized_url == norm_url)
                || (!prev_url.is_empty() && entry.normalized_url == prev_url)
            {
                affected_ids.insert(id);
            }
        }

        affected_ids
            .into_iter()
            .filter_map(|id| self.effective_for(id).map(|cfg| (id, cfg)))
            .collect()
    }

    pub fn remove(&mut self, source_id: u64) -> Vec<(u64, EffectiveFilterConfig)> {
        let Some(removed) = self.sources.remove(&source_id) else {
            return Vec::new();
        };
        if removed.normalized_url.is_empty() {
            return Vec::new();
        }
        self.sources
            .iter()
            .filter(|(_, entry)| entry.normalized_url == removed.normalized_url)
            .filter_map(|(&id, _)| self.effective_for(id).map(|cfg| (id, cfg)))
            .collect()
    }

    pub fn effective_for(&self, source_id: u64) -> Option<EffectiveFilterConfig> {
        let entry = self.sources.get(&source_id)?;
        if entry.special_mode {
            return Some(EffectiveFilterConfig {
                mode: FilterMode::AllowOnly,
                listening: entry.listening,
                signatures: entry.rules.iter().map(|r| r.signature.clone()).collect(),
            });
        }

        if entry.normalized_url.is_empty() {
            return Some(EffectiveFilterConfig {
                mode: FilterMode::Passthrough,
                listening: false,
                signatures: Vec::new(),
            });
        }

        let mut blacklist = BTreeSet::new();
        for other in self.sources.values() {
            if other.special_mode && other.normalized_url == entry.normalized_url {
                for rule in &other.rules {
                    blacklist.insert(rule.signature.clone());
                }
            }
        }

        if blacklist.is_empty() {
            Some(EffectiveFilterConfig {
                mode: FilterMode::Passthrough,
                listening: false,
                signatures: Vec::new(),
            })
        } else {
            Some(EffectiveFilterConfig {
                mode: FilterMode::Exclude,
                listening: false,
                signatures: blacklist.into_iter().collect(),
            })
        }
    }
}

static GLOBAL_ROUTING: OnceLock<Arc<Mutex<AlertRoutingRegistry>>> = OnceLock::new();

pub fn shared_routing_registry() -> &'static Arc<Mutex<AlertRoutingRegistry>> {
    GLOBAL_ROUTING.get_or_init(|| Arc::new(Mutex::new(AlertRoutingRegistry::default())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_layer_auto_blacklists_special_layer_signatures_on_same_url() {
        let mut reg = AlertRoutingRegistry::default();
        let url_a = "https://STREAMLABS.com/widgets/alert-box/v1/SECRET123";
        let url_b = "https://streamlabs.com/widgets/alert-box/v1/OTHER";

        // 1. Two normal layers on same URL start in Passthrough.
        let updates = reg.register_or_update(1, url_a, false, false, vec![]);
        assert_eq!(
            updates,
            vec![(
                1,
                EffectiveFilterConfig {
                    mode: FilterMode::Passthrough,
                    listening: false,
                    signatures: vec![]
                }
            )]
        );

        let updates = reg.register_or_update(2, url_a, false, false, vec![]);
        assert_eq!(updates[0].1.mode, FilterMode::Passthrough);

        // Unrelated URL source.
        reg.register_or_update(3, url_b, false, false, vec![]);

        // 2. Make source 2 a Special Alert Layer capturing "rose_gift".
        let updates = reg.register_or_update(
            2,
            "https://streamlabs.com/widgets/alert-box/v1/SECRET123",
            true,
            false,
            vec![CapturedAlertRule {
                signature: "gift:rose".into(),
                label: "Rose".into(),
            }],
        );

        let map: BTreeMap<u64, EffectiveFilterConfig> = updates.into_iter().collect();
        // Source 1 automatically excludes gift:rose.
        assert_eq!(
            map.get(&1).unwrap(),
            &EffectiveFilterConfig {
                mode: FilterMode::Exclude,
                listening: false,
                signatures: vec!["gift:rose".into()],
            }
        );
        // Source 2 only allows gift:rose.
        assert_eq!(
            map.get(&2).unwrap(),
            &EffectiveFilterConfig {
                mode: FilterMode::AllowOnly,
                listening: false,
                signatures: vec!["gift:rose".into()],
            }
        );
        // Source 3 on a different URL stays Passthrough.
        assert_eq!(reg.effective_for(3).unwrap().mode, FilterMode::Passthrough);

        // 3. Delete the tag from Source 2 -> Source 1 returns to Passthrough.
        let updates = reg.register_or_update(2, url_a, true, false, vec![]);
        let map: BTreeMap<u64, EffectiveFilterConfig> = updates.into_iter().collect();
        assert_eq!(map.get(&1).unwrap().mode, FilterMode::Passthrough);

        // 4. Add tag back then remove Source 2 entirely -> Source 1 returns to Passthrough.
        reg.register_or_update(
            2,
            url_a,
            true,
            false,
            vec![CapturedAlertRule {
                signature: "gift:galaxy".into(),
                label: "Galaxy".into(),
            }],
        );
        assert_eq!(reg.effective_for(1).unwrap().mode, FilterMode::Exclude);
        let after_remove = reg.remove(2);
        let map: BTreeMap<u64, EffectiveFilterConfig> = after_remove.into_iter().collect();
        assert_eq!(map.get(&1).unwrap().mode, FilterMode::Passthrough);
    }

    #[test]
    fn url_normalization_and_rules_json_roundtrip() {
        assert_eq!(
            normalize_alert_url(" HTTPS://Widgets.Example.COM/ "),
            "https://widgets.example.com"
        );
        assert_eq!(
            normalize_alert_url("https://StreamElements.com/overlay/abc/def"),
            "https://streamelements.com/overlay/abc/def"
        );

        let rules = vec![
            CapturedAlertRule {
                signature: "a".into(),
                label: "Alpha".into(),
            },
            CapturedAlertRule {
                signature: "a".into(),
                label: "Duplicate".into(),
            },
            CapturedAlertRule {
                signature: "b".into(),
                label: "".into(),
            },
        ];
        let json = serialize_rules_json(&rules);
        let parsed = parse_rules_json(&json);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].label, "Alpha");
        assert_eq!(parsed[1].label, "b");
        assert_eq!(format_tags_summary(&parsed), "[Alpha]  [b]");
        assert_eq!(format_tags_summary(&[]), "None captured yet");
        assert_eq!(
            format_listen_status(true, 1),
            "LISTENING — Send an alert now..."
        );
        assert!(format_listen_status(false, 2).contains("2 alert tag(s)"));
    }
}
