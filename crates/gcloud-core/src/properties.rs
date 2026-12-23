use crate::upstream_properties::PropertyValidator;
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub struct PropertyDef {
    pub section: &'static str,
    pub name: &'static str,
    pub is_hidden: bool,
    pub default: Option<&'static str>,
    pub is_bool: bool,
    pub is_nonneg_int: bool,
    pub is_pos_int: bool,
    pub choices: &'static [&'static str],
    pub validator: Option<PropertyValidator>,
    pub description: &'static str,
}

#[derive(Debug)]
pub struct PropertyRegistry {
    defs: BTreeMap<(String, String), PropertyDef>,
}

impl Default for PropertyRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl PropertyRegistry {
    pub fn new() -> Self {
        let mut defs = BTreeMap::new();
        for spec in crate::upstream_properties::UPSTREAM_ALL_PROPERTIES {
            defs.insert(
                (spec.section.to_string(), spec.name.to_string()),
                PropertyDef {
                    section: spec.section,
                    name: spec.name,
                    is_hidden: spec.is_hidden,
                    default: spec.default,
                    is_bool: spec.is_bool,
                    is_nonneg_int: spec.is_nonneg_int,
                    is_pos_int: spec.is_pos_int,
                    choices: spec.choices,
                    validator: spec.validator,
                    description: "",
                },
            );
        }
        Self { defs }
    }

    pub fn get(&self, section: &str, name: &str) -> Option<&PropertyDef> {
        self.defs.get(&(section.to_string(), name.to_string()))
    }

    /// Iterate all visible (non-hidden) properties (matches `gcloud config list --all`).
    pub fn all(&self) -> impl Iterator<Item = &PropertyDef> {
        self.defs.values().filter(|d| !d.is_hidden)
    }

    pub fn is_valid_section(&self, section: &str) -> bool {
        self.defs.keys().any(|(s, _)| s == section)
    }

    pub fn is_valid_property(&self, section: &str, name: &str) -> bool {
        self.defs
            .contains_key(&(section.to_string(), name.to_string()))
    }

    pub fn parse_property_name(raw: &str) -> (&str, &str) {
        if let Some((sec, prop)) = raw.split_once('/') {
            (sec, prop)
        } else {
            ("core", raw)
        }
    }
}
