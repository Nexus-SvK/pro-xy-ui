//! Files for pro-xy-auto-responder: a rule's `target` is an absolute path, or a path
//! relative to `~/.auto-respond` (the plugin's own lookup rule).

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};

pub const DIR_NAME: &str = ".auto-respond";

pub fn dir(home: &Path) -> PathBuf {
    home.join(DIR_NAME)
}

#[derive(Debug)]
pub enum AutoRespondError {
    /// A name for a new file that isn't a plain file name.
    BadName(String),
    /// Deleting is only done inside ~/.auto-respond.
    OutsideDir(PathBuf),
    Io {
        path: PathBuf,
        source: io::Error,
    },
}

impl fmt::Display for AutoRespondError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadName(name) => write!(f, "\"{name}\" is not a plain file name"),
            Self::OutsideDir(path) => write!(
                f,
                "{} is outside ~/{DIR_NAME}; delete it yourself if you want it gone",
                path.display()
            ),
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
        }
    }
}

impl std::error::Error for AutoRespondError {}

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> AutoRespondError + '_ {
    move |source| AutoRespondError::Io {
        path: path.to_owned(),
        source,
    }
}

/// Where the plugin looks for `target`. Relative targets may not climb out with `..`.
pub fn resolve(home: &Path, target: &str) -> Option<PathBuf> {
    let target = target.trim();
    if target.is_empty() {
        return None;
    }
    let path = Path::new(target);
    if path.is_absolute() {
        return Some(path.to_owned());
    }
    if path
        .components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    Some(dir(home).join(path))
}

/// Writes a new response file in ~/.auto-respond; never overwrites (adds -2, -3… instead).
/// Returns the file name actually used, which becomes the rule's target.
pub fn write_new(home: &Path, name: &str, contents: &str) -> Result<String, AutoRespondError> {
    let valid = !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', '\0'])
        && Path::new(name).file_name().is_some_and(|n| n == name);
    if !valid {
        return Err(AutoRespondError::BadName(name.to_owned()));
    }
    let folder = dir(home);
    fs::create_dir_all(&folder).map_err(io_err(&folder))?;
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, Some(e)),
        _ => (name, None),
    };
    for n in 1..1000 {
        let candidate = match (n, ext) {
            (1, _) => name.to_owned(),
            (_, Some(e)) => format!("{stem}-{n}.{e}"),
            (_, None) => format!("{stem}-{n}"),
        };
        let path = folder.join(&candidate);
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                file.write_all(contents.as_bytes()).map_err(io_err(&path))?;
                return Ok(candidate);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_err(&path)(e)),
        }
    }
    Err(AutoRespondError::BadName(name.to_owned()))
}

/// The file for `target`, created empty if it doesn't exist yet (as the legacy app did
/// before opening it in an editor).
pub fn ensure_exists(home: &Path, target: &str) -> Result<PathBuf, AutoRespondError> {
    let path = resolve(home, target).ok_or_else(|| AutoRespondError::BadName(target.to_owned()))?;
    if !path.exists() {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(io_err(parent))?;
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(io_err(&path))?;
    }
    Ok(path)
}

/// Deletes the file of a relative target. Absolute targets are left alone: they may be
/// files the user keeps elsewhere. Returns false when there was no file.
pub fn delete(home: &Path, target: &str) -> Result<bool, AutoRespondError> {
    let path = resolve(home, target).ok_or_else(|| AutoRespondError::BadName(target.to_owned()))?;
    if !path.starts_with(dir(home)) {
        return Err(AutoRespondError::OutsideDir(path));
    }
    match fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_err(&path)(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_targets_like_the_plugin_and_refuses_to_climb_out() {
        let home = Path::new("/home/u");
        assert_eq!(
            resolve(home, "a/b.json"),
            Some(PathBuf::from("/home/u/.auto-respond/a/b.json"))
        );
        assert_eq!(resolve(home, "/tmp/x"), Some(PathBuf::from("/tmp/x")));
        assert_eq!(resolve(home, "../.ssh/id_rsa"), None);
        assert_eq!(resolve(home, "a/../../x"), None);
        assert_eq!(resolve(home, "  "), None);
    }

    #[test]
    fn writes_new_files_without_overwriting() {
        let home = tempfile::tempdir().unwrap();
        assert_eq!(write_new(home.path(), "a.json", "1").unwrap(), "a.json");
        assert_eq!(write_new(home.path(), "a.json", "2").unwrap(), "a-2.json");
        assert_eq!(write_new(home.path(), "noext", "3").unwrap(), "noext");
        assert_eq!(write_new(home.path(), "noext", "4").unwrap(), "noext-2");
        let read = |n: &str| fs::read_to_string(dir(home.path()).join(n)).unwrap();
        assert_eq!((read("a.json"), read("a-2.json")), ("1".into(), "2".into()));
        for bad in ["", "..", "a/b", "../x", "a\\b"] {
            assert!(
                matches!(
                    write_new(home.path(), bad, ""),
                    Err(AutoRespondError::BadName(_))
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn ensure_exists_creates_an_empty_file_once() {
        let home = tempfile::tempdir().unwrap();
        let path = ensure_exists(home.path(), "sub/new.txt").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "");
        fs::write(&path, "kept").unwrap();
        ensure_exists(home.path(), "sub/new.txt").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "kept");
    }

    #[test]
    fn deletes_only_inside_the_auto_respond_folder() {
        let home = tempfile::tempdir().unwrap();
        let name = write_new(home.path(), "x.txt", "").unwrap();
        assert!(delete(home.path(), &name).unwrap());
        assert!(!delete(home.path(), &name).unwrap());
        let outside = home.path().join("keep.txt");
        fs::write(&outside, "").unwrap();
        assert!(matches!(
            delete(home.path(), outside.to_str().unwrap()),
            Err(AutoRespondError::OutsideDir(_))
        ));
        assert!(outside.exists());
    }
}
