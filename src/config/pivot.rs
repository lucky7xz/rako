//! pivot.toml: persists the locked profile and equipped order across
//! restarts. Mirrors drako's internal/config/pivot.go.

use std::path::Path;

use crate::paths;

use super::types::PivotFile;

/// Load the pivot file; a missing file is an empty pivot, not an error.
pub fn read_pivot(config_dir: &Path) -> Result<PivotFile, String> {
    let path = paths::pivot_file(config_dir);
    let data = match std::fs::read_to_string(&path) {
        Ok(data) => data,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(PivotFile::default()),
        Err(e) => return Err(e.to_string()),
    };
    let table: toml::Table = data.parse().map_err(|e| format!("{e}"))?;
    let mut pf = PivotFile::default();
    if let Some(toml::Value::String(s)) = table.get("locked") {
        pf.locked = s.clone();
    }
    if let Some(toml::Value::Array(a)) = table.get("equipped_order") {
        pf.equipped_order = a
            .iter()
            .filter_map(|v| match v {
                toml::Value::String(s) => Some(s.clone()),
                _ => None,
            })
            .collect();
    }
    Ok(pf)
}

/// Record `name` as the locked profile, preserving the equipped order.
pub fn write_pivot_locked(config_dir: &Path, name: &str) -> Result<(), String> {
    let mut pf = read_pivot(config_dir).unwrap_or_default();
    pf.locked = name.trim().to_string();
    write_pivot(config_dir, &pf)
}

/// Record the equipped-profile order, preserving the lock.
pub fn write_pivot_equipped_order(config_dir: &Path, order: &[String]) -> Result<(), String> {
    let mut pf = read_pivot(config_dir).unwrap_or_default();
    pf.equipped_order = order.to_vec();
    write_pivot(config_dir, &pf)
}

/// Clear the lock, preserving the equipped order. When neither lock nor
/// order remain, the file itself is removed.
pub fn delete_pivot(config_dir: &Path) -> Result<(), String> {
    let mut pf = read_pivot(config_dir).unwrap_or_default();
    if pf.locked.is_empty() && pf.equipped_order.is_empty() {
        return std::fs::remove_file(paths::pivot_file(config_dir)).map_err(|e| e.to_string());
    }
    pf.locked = String::new();
    write_pivot(config_dir, &pf)
}

fn write_pivot(config_dir: &Path, pf: &PivotFile) -> Result<(), String> {
    std::fs::create_dir_all(config_dir).map_err(|e| e.to_string())?;
    let mut table = toml::Table::new();
    table.insert("locked".into(), toml::Value::String(pf.locked.clone()));
    table.insert(
        "equipped_order".into(),
        toml::Value::Array(pf.equipped_order.iter().map(|s| toml::Value::String(s.clone())).collect()),
    );
    let text = toml::to_string(&table).map_err(|e| e.to_string())?;
    std::fs::write(paths::pivot_file(config_dir), text).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tempdir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rako-pivot-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn missing_file_is_empty_pivot() {
        let dir = tempdir("missing");
        assert_eq!(read_pivot(&dir).unwrap(), PivotFile::default());
    }

    #[test]
    fn lock_and_order_roundtrip_independently() {
        let dir = tempdir("roundtrip");
        write_pivot_locked(&dir, " work ").unwrap();
        assert_eq!(read_pivot(&dir).unwrap().locked, "work"); // trimmed

        write_pivot_equipped_order(&dir, &["b".into(), "a".into()]).unwrap();
        let pf = read_pivot(&dir).unwrap();
        assert_eq!(pf.locked, "work"); // preserved
        assert_eq!(pf.equipped_order, vec!["b".to_string(), "a".to_string()]);

        write_pivot_locked(&dir, "").unwrap();
        assert_eq!(read_pivot(&dir).unwrap().equipped_order.len(), 2); // preserved
    }

    #[test]
    fn delete_removes_file_when_fully_empty() {
        let dir = tempdir("delete");
        write_pivot_locked(&dir, "x").unwrap();
        // First delete clears the lock but keeps the file (drako semantics);
        // the second, on an already-empty pivot, removes it.
        delete_pivot(&dir).unwrap();
        assert_eq!(read_pivot(&dir).unwrap(), PivotFile::default());
        assert!(paths::pivot_file(&dir).exists());
        delete_pivot(&dir).unwrap();
        assert!(!paths::pivot_file(&dir).exists());

        write_pivot_equipped_order(&dir, &["a".into()]).unwrap();
        write_pivot_locked(&dir, "x").unwrap();
        delete_pivot(&dir).unwrap();
        let pf = read_pivot(&dir).unwrap();
        assert_eq!(pf.locked, "");
        assert_eq!(pf.equipped_order, vec!["a".to_string()]);
        assert!(paths::pivot_file(&dir).exists());
    }

    #[test]
    fn reads_drako_style_pivot_file() {
        let dir = tempdir("compat");
        std::fs::write(
            paths::pivot_file(&dir),
            "locked = \"core\"\nequipped_order = [\"core\", \"git\"]\n",
        )
        .unwrap();
        let pf = read_pivot(&dir).unwrap();
        assert_eq!(pf.locked, "core");
        assert_eq!(pf.equipped_order, vec!["core".to_string(), "git".to_string()]);
    }
}
