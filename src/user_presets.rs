//! Presets saved by the player: one JSON file each, holding the value of every
//! parameter that makes the sound, by id. Read and written by the UI thread.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::{env, fs};

use serde_json::{Map, Value, json};

use crate::presets::PRESETS;

const LONGEST_NAME: usize = 40;

/// Plain value of each parameter, by id.
pub type Values = BTreeMap<String, f32>;

/// The folder of presets, and the names found in it.
pub struct Library {
    folder: Option<PathBuf>,
    names: Vec<String>,
}

impl Default for Library {
    fn default() -> Self {
        Self::at(default_folder())
    }
}

impl Library {
    fn at(folder: Option<PathBuf>) -> Self {
        let mut library = Self { folder, names: Vec::new() };
        library.refresh();
        library
    }

    /// Sorted names of the saved presets.
    pub fn names(&self) -> &[String] {
        &self.names
    }

    pub fn contains(&self, name: &str) -> bool {
        self.names.iter().any(|other| other == name)
    }

    /// Reads the folder again: another instance may have changed it.
    pub fn refresh(&mut self) {
        self.names = self
            .folder
            .iter()
            .filter_map(|folder| fs::read_dir(folder).ok())
            .flatten()
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
            .filter_map(|path| Some(path.file_stem()?.to_str()?.to_string()))
            .filter(|name| check_name(name).is_ok())
            .collect();
        self.names.sort_by_key(|name| name.to_lowercase());
    }

    /// Name to suggest for a sound made from `current`: always free, so that
    /// saving works without typing anything.
    pub fn free_name(&self, current: &str) -> String {
        let base = match current.rsplit_once(' ') {
            Some((base, number)) if number.parse::<u32>().is_ok() => base,
            _ => current,
        };
        // Leaves room for the number.
        let base: String = base.chars().take(LONGEST_NAME - 6).collect();
        let base = if check_characters(&base).is_ok() { base.trim() } else { "My preset" };
        (2..)
            .map(|number| format!("{base} {number}"))
            .find(|name| !self.names.iter().any(|other| same_name(other, name)))
            .unwrap_or_default()
    }

    /// Saves under `name`, replacing the preset that has exactly this name.
    /// Returns the name used.
    pub fn save(&mut self, name: &str, values: &Values) -> Result<String, String> {
        let name = name.trim();
        check_name(name)?;
        self.refresh();
        // Some systems would silently write over the other one.
        if let Some(other) = self.names.iter().find(|other| same_name(other, name) && *other != name) {
            return Err(format!("\"{other}\" already exists"));
        }
        let folder = self.folder.as_ref().ok_or("No folder for presets")?;
        fs::create_dir_all(folder).map_err(|error| error.to_string())?;

        let parameters: Map<String, Value> =
            values.iter().map(|(id, &value)| (id.clone(), readable(value))).collect();
        let text = format!("{:#}\n", json!({ "parameters": parameters }));
        // Renamed once complete: a failure never damages the existing preset.
        let partial = folder.join(format!(".{name}.{}.tmp", std::process::id()));
        fs::write(&partial, text)
            .and_then(|()| fs::rename(&partial, self.path(name)?))
            .map_err(|error| {
                let _ = fs::remove_file(&partial);
                error.to_string()
            })?;
        self.refresh();
        Ok(name.to_string())
    }

    pub fn load(&self, name: &str) -> Result<Values, String> {
        let text = self
            .path(name)
            .and_then(fs::read_to_string)
            .map_err(|error| error.to_string())?;
        let json: Value = serde_json::from_str(&text).map_err(|error| error.to_string())?;
        let parameters = json["parameters"].as_object().ok_or("Not a preset")?;
        Ok(parameters
            .iter()
            .filter_map(|(id, value)| Some((id.clone(), value.as_f64()? as f32)))
            .collect())
    }

    pub fn delete(&mut self, name: &str) -> Result<(), String> {
        let result = self.path(name).and_then(fs::remove_file);
        self.refresh();
        result.map_err(|error| error.to_string())
    }

    fn path(&self, name: &str) -> std::io::Result<PathBuf> {
        let folder = self.folder.as_ref().ok_or(std::io::ErrorKind::NotFound)?;
        Ok(folder.join(format!("{name}.json")))
    }
}

/// 0.7 rather than 0.699999988079071.
fn readable(value: f32) -> Value {
    value.to_string().parse::<f64>().map_or(Value::Null, Value::from)
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// A name is also a file name, on any system.
fn check_name(name: &str) -> Result<(), String> {
    check_characters(name)?;
    if name.chars().count() > LONGEST_NAME {
        return Err(format!("{LONGEST_NAME} characters at most"));
    }
    if PRESETS.iter().any(|preset| same_name(preset.name, name)) {
        return Err("This is a factory preset: choose another name".to_string());
    }
    Ok(())
}

fn check_characters(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("Type a name".to_string());
    }
    if name.starts_with('.') || name.ends_with('.') {
        return Err("A name cannot start or end with a dot".to_string());
    }
    if let Some(c) = name.chars().find(|&c| c.is_control() || r#"/\:*?"<>|"#.contains(c)) {
        return Err(format!("A name cannot contain {c:?}"));
    }
    Ok(())
}

fn default_folder() -> Option<PathBuf> {
    let variable = |name: &str| {
        env::var_os(name).map(PathBuf::from).filter(|path| path.is_absolute())
    };
    let data = if cfg!(target_os = "windows") {
        variable("APPDATA")
    } else if cfg!(target_os = "macos") {
        variable("HOME").map(|home| home.join("Library/Application Support"))
    } else {
        variable("XDG_DATA_HOME").or_else(|| Some(variable("HOME")?.join(".local/share")))
    };
    Some(data?.join("bass-synth").join("presets"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Removed at the end of the test, even when it fails.
    struct Folder(PathBuf);

    impl Folder {
        fn new(test: &str) -> Self {
            let name = format!("bass-synth-test-{test}-{}", std::process::id());
            Self(env::temp_dir().join(name))
        }

        fn library(&self) -> Library {
            Library::at(Some(self.0.clone()))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn values(cutoff: f32) -> Values {
        [("cutoff".to_string(), cutoff), ("fm".to_string(), 0.7)].into()
    }

    #[test]
    fn saves_replaces_and_deletes() {
        let folder = Folder::new("save");
        let mut library = folder.library();
        assert!(library.names().is_empty());
        assert_eq!(library.save(" Gros son é ", &values(440.0)).unwrap(), "Gros son é");
        library.save("Gros son é", &values(500.0)).unwrap();
        library.save("Autre", &values(100.0)).unwrap();

        let mut other = folder.library();
        assert_eq!(other.names(), ["Autre", "Gros son é"]);
        assert_eq!(other.load("Gros son é").unwrap(), values(500.0));
        // No temporary file left behind.
        assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 2);

        other.delete("Autre").unwrap();
        assert_eq!(folder.library().names(), ["Gros son é"]);
    }

    #[test]
    fn refuses_unsafe_or_taken_names() {
        let folder = Folder::new("names");
        let mut library = folder.library();
        for name in ["", "  ", "../x", "a/b", "a\\b", ".x", "organ bass", &"x".repeat(41)] {
            assert!(library.save(name, &values(1.0)).is_err(), "{name:?}");
        }
        library.save("Mine", &values(1.0)).unwrap();
        assert!(library.save("mine", &values(2.0)).is_err());
        assert_eq!(library.load("Mine").unwrap(), values(1.0));
    }

    #[test]
    fn suggests_free_names() {
        let folder = Folder::new("free");
        let mut library = folder.library();
        assert_eq!(library.free_name("Organ Bass"), "Organ Bass 2");
        library.save("Organ Bass 2", &values(1.0)).unwrap();
        assert_eq!(library.free_name("Organ Bass"), "Organ Bass 3");
        assert_eq!(library.free_name("Organ Bass 2"), "Organ Bass 3");
        assert!(check_name(&library.free_name(&"x".repeat(200))).is_ok());
        assert!(check_name(&library.free_name("a/b")).is_ok());
    }

    #[test]
    fn a_damaged_file_is_an_error() {
        let folder = Folder::new("damaged");
        fs::create_dir_all(&folder.0).unwrap();
        fs::write(folder.0.join("Bad.json"), "{ \"param").unwrap();
        fs::write(folder.0.join("Other.json"), "[1, 2]").unwrap();
        let library = folder.library();
        assert!(library.load("Bad").is_err());
        assert!(library.load("Other").is_err());
        assert!(library.load("Missing").is_err());
    }
}
