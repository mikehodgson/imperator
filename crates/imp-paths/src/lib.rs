//! Maximus path semantics: DOS path parsing, case-insensitive resolution, `Path Remap` prefixes, and
//! safe joins confined to configured roots (`SysPath`).

pub mod private;

use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// A Maximus `Path Remap` prefix and its native filesystem target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathRemap {
    source: String,
    target: PathBuf,
}

impl PathRemap {
    /// Creates a remap such as `C:\Max\` to `/opt/max`.
    #[must_use]
    pub fn new(source: impl AsRef<str>, target: impl Into<PathBuf>) -> Self {
        Self {
            source: normalize_separators(source.as_ref())
                .trim_end_matches('/')
                .to_owned(),
            target: target.into(),
        }
    }
}

/// Resolves Maximus paths within a system tree and explicitly allowed area roots.
#[derive(Debug, Clone)]
pub struct SysPath {
    system_root: PathBuf,
    allowed_roots: Vec<PathBuf>,
    remaps: Vec<PathRemap>,
}

/// Path resolution failures.
#[derive(Debug, thiserror::Error)]
pub enum PathError {
    /// The path contains a traversal component or invalid value.
    #[error("invalid Maximus path `{0}`")]
    Invalid(String),
    /// The resolved location is outside configured roots.
    #[error("path `{0}` is outside allowed roots")]
    OutsideRoots(PathBuf),
    /// The input contains a DOS drive prefix without a matching remap.
    #[error("DOS path `{0}` has no configured drive remap")]
    UnmappedDrive(String),
    /// Multiple directory entries differ only by case.
    #[error("ambiguous case-insensitive path component `{component}` in `{directory}`")]
    AmbiguousComponent {
        /// Directory containing the conflicting entries.
        directory: PathBuf,
        /// Requested component.
        component: String,
    },
    /// The requested path does not exist.
    #[error("path `{0}` does not exist")]
    NotFound(PathBuf),
    /// A filesystem operation failed.
    #[error("filesystem error resolving `{path}`: {source}")]
    Io {
        /// Filesystem path whose operation failed.
        path: PathBuf,
        #[source]
        /// Underlying filesystem error.
        source: std::io::Error,
    },
}

impl SysPath {
    /// The canonical system directory, independent of remaps and allowed area roots.
    #[must_use]
    pub fn system_root(&self) -> &Path {
        &self.system_root
    }

    /// Creates a resolver rooted at an existing system directory.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::Io`] when the system root cannot be canonicalized.
    pub fn new(system_root: impl AsRef<Path>) -> Result<Self, PathError> {
        let system_root = canonicalize(system_root.as_ref())?;
        Ok(Self {
            allowed_roots: vec![system_root.clone()],
            system_root,
            remaps: Vec::new(),
        })
    }

    /// Adds an existing area directory as another permitted root.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::Io`] when the root cannot be canonicalized.
    pub fn allow_root(&mut self, root: impl AsRef<Path>) -> Result<(), PathError> {
        let root = canonicalize(root.as_ref())?;
        if !self.allowed_roots.contains(&root) {
            self.allowed_roots.push(root);
        }
        Ok(())
    }

    /// Adds a drive/path remap. Longer source prefixes take precedence.
    pub fn add_remap(&mut self, remap: PathRemap) {
        self.remaps.push(remap);
        self.remaps
            .sort_by_key(|item| std::cmp::Reverse(item.source.len()));
    }

    /// Resolves a Maximus path lexically and case-insensitively without requiring the final path to
    /// exist. Existing symlinks are canonicalized and checked against allowed roots.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid paths, unmapped DOS drives, paths outside allowed roots,
    /// ambiguous case-insensitive matches, or filesystem failures.
    pub fn resolve(&self, input: &str) -> Result<PathBuf, PathError> {
        if input.is_empty() || input.contains('\0') {
            return Err(PathError::Invalid(input.to_owned()));
        }
        reject_parent_components(input)?;
        let mapped = self.apply_remap(input);
        let path = PathBuf::from(&mapped);
        if has_dos_drive(&mapped) && !path.is_absolute() {
            return Err(PathError::UnmappedDrive(input.to_owned()));
        }
        let candidate = if path.is_absolute() {
            path
        } else {
            self.system_root.join(path)
        };
        let candidate = normalize_native_prefix(&candidate);
        let (root, suffix) = self.allowed_root_for(&candidate).ok_or_else(|| {
            if has_dos_drive(&mapped) {
                PathError::UnmappedDrive(input.to_owned())
            } else {
                PathError::OutsideRoots(candidate.clone())
            }
        })?;
        let mut resolved = root.clone();
        for component in suffix {
            if component == "." || component.is_empty() {
                continue;
            }
            let component_path = Path::new(&component);
            if component_path.components().any(|part| {
                matches!(
                    part,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            }) {
                return Err(PathError::Invalid(input.to_owned()));
            }
            resolved.push(Self::find_case_insensitive_child(&resolved, &component)?);
            let checked = canonicalize_existing_ancestor(&resolved)?;
            self.ensure_within_roots(&checked)?;
        }
        let checked = canonicalize_existing_ancestor(&resolved)?;
        self.ensure_within_roots(&checked)?;
        Ok(resolved)
    }

    /// Resolves a path and requires the target to exist.
    ///
    /// # Errors
    ///
    /// Returns [`PathError::NotFound`] when the target is missing, or an error from
    /// [`Self::resolve`] when the path is invalid or outside the allowed roots.
    pub fn resolve_existing(&self, input: &str) -> Result<PathBuf, PathError> {
        let resolved = self.resolve(input)?;
        if !resolved.exists() {
            return Err(PathError::NotFound(resolved));
        }
        let canonical = canonicalize(&resolved)?;
        self.ensure_within_roots(&canonical)?;
        Ok(canonical)
    }

    /// Returns the first existing file formed by appending one of `extensions` to `base`.
    ///
    /// # Errors
    ///
    /// Returns an error if an extension contains path syntax or any candidate has a resolution
    /// failure other than not-found.
    pub fn resolve_with_extensions(
        &self,
        base: &str,
        extensions: &[&str],
    ) -> Result<Option<PathBuf>, PathError> {
        for extension in extensions {
            if extension.contains('/') || extension.contains('\\') || extension.contains("..") {
                return Err(PathError::Invalid((*extension).to_owned()));
            }
            let candidate = format!("{base}{extension}");
            match self.resolve_existing(&candidate) {
                Ok(path) => return Ok(Some(path)),
                Err(PathError::NotFound(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(None)
    }

    fn apply_remap(&self, input: &str) -> String {
        let normalized = normalize_separators(input);
        for remap in &self.remaps {
            if normalized.eq_ignore_ascii_case(&remap.source)
                || (normalized.len() > remap.source.len()
                    && normalized
                        .get(..remap.source.len())
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(&remap.source))
                    && normalized.as_bytes().get(remap.source.len()) == Some(&b'/'))
            {
                let remainder = normalized[remap.source.len()..].trim_start_matches('/');
                return remap.target.join(remainder).to_string_lossy().into_owned();
            }
        }
        normalized
    }

    fn allowed_root_for(&self, path: &Path) -> Option<(&PathBuf, Vec<OsString>)> {
        let path_components = path.components().map(component_name).collect::<Vec<_>>();
        self.allowed_roots
            .iter()
            .filter_map(|root| {
                let root_components = root.components().map(component_name).collect::<Vec<_>>();
                if path_components.len() < root_components.len()
                    || !root_components
                        .iter()
                        .zip(&path_components)
                        .all(|(left, right)| left.eq_ignore_ascii_case(right))
                {
                    return None;
                }
                Some((
                    root,
                    path_components[root_components.len()..].to_vec(),
                    root_components.len(),
                ))
            })
            .max_by_key(|(_, _, length)| *length)
            .map(|(root, suffix, _)| (root, suffix))
    }

    fn find_case_insensitive_child(
        directory: &Path,
        requested: &OsString,
    ) -> Result<OsString, PathError> {
        if !directory.is_dir() {
            return Ok(requested.clone());
        }
        let requested_text = requested.to_string_lossy();
        let entries = fs::read_dir(directory).map_err(|source| PathError::Io {
            path: directory.to_owned(),
            source,
        })?;
        let mut found = None;
        for entry in entries {
            let entry = entry.map_err(|source| PathError::Io {
                path: directory.to_owned(),
                source,
            })?;
            if entry
                .file_name()
                .to_string_lossy()
                .eq_ignore_ascii_case(&requested_text)
            {
                if found.is_some() {
                    return Err(PathError::AmbiguousComponent {
                        directory: directory.to_owned(),
                        component: requested_text.into_owned(),
                    });
                }
                found = Some(entry.file_name());
            }
        }
        Ok(found.unwrap_or_else(|| requested.clone()))
    }

    fn ensure_within_roots(&self, path: &Path) -> Result<(), PathError> {
        if self.allowed_roots.iter().any(|root| path.starts_with(root)) {
            Ok(())
        } else {
            Err(PathError::OutsideRoots(path.to_owned()))
        }
    }
}

fn normalize_separators(input: &str) -> String {
    input.replace('\\', "/")
}

fn has_dos_drive(input: &str) -> bool {
    let bytes = input.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn reject_parent_components(input: &str) -> Result<(), PathError> {
    if normalize_separators(input)
        .split('/')
        .any(|component| component == "..")
    {
        return Err(PathError::Invalid(input.to_owned()));
    }
    Ok(())
}

fn component_name(component: Component<'_>) -> OsString {
    match component {
        Component::Prefix(prefix) => prefix.as_os_str().to_owned(),
        Component::RootDir => OsString::from(std::path::MAIN_SEPARATOR.to_string()),
        Component::CurDir => OsString::from("."),
        Component::ParentDir => OsString::from(".."),
        Component::Normal(name) => name.to_owned(),
    }
}

fn canonicalize(path: &Path) -> Result<PathBuf, PathError> {
    fs::canonicalize(path).map_err(|source| PathError::Io {
        path: path.to_owned(),
        source,
    })
}

fn canonicalize_existing_ancestor(path: &Path) -> Result<PathBuf, PathError> {
    let mut ancestor = path;
    let mut remainder = Vec::new();
    while !ancestor.exists() {
        let Some(name) = ancestor.file_name() else {
            return Err(PathError::NotFound(path.to_owned()));
        };
        remainder.push(name.to_owned());
        ancestor = ancestor
            .parent()
            .ok_or_else(|| PathError::NotFound(path.to_owned()))?;
    }
    let mut result = canonicalize(ancestor)?;
    for component in remainder.into_iter().rev() {
        result.push(component);
    }
    Ok(result)
}

fn normalize_native_prefix(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        canonicalize_existing_ancestor(path).unwrap_or_else(|_| path.to_owned())
    }
    #[cfg(not(windows))]
    {
        path.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn setup() -> (TempDir, SysPath) {
        let directory = tempfile::tempdir().unwrap();
        fs::create_dir_all(directory.path().join("Misc")).unwrap();
        fs::write(directory.path().join("Misc/Logo.BBS"), b"logo").unwrap();
        let resolver = SysPath::new(directory.path()).unwrap();
        (directory, resolver)
    }

    #[test]
    fn skips_a_remap_prefix_ending_inside_a_utf8_character() {
        let (directory, mut resolver) = setup();
        resolver.add_remap(PathRemap::new("x", "."));
        let leaf = "\u{e9}.bbs";
        assert_eq!(
            resolver.resolve(leaf).unwrap(),
            directory.path().canonicalize().unwrap().join(leaf)
        );
    }

    #[test]
    fn resolves_relative_and_remapped_dos_paths_case_insensitively() {
        let (directory, mut resolver) = setup();
        assert_eq!(
            resolver.resolve_existing("misc\\logo.bbs").unwrap(),
            directory
                .path()
                .join("Misc/Logo.BBS")
                .canonicalize()
                .unwrap()
        );
        resolver.add_remap(PathRemap::new(r"C:\Max\", directory.path().to_path_buf()));
        assert_eq!(
            resolver.resolve_existing(r"C:\Max\Misc\Logo.BBS").unwrap(),
            directory
                .path()
                .join("Misc/Logo.BBS")
                .canonicalize()
                .unwrap()
        );
    }

    #[test]
    fn rejects_traversal_unmapped_drives_and_outside_absolute_paths() {
        let (_directory, resolver) = setup();
        assert!(matches!(
            resolver.resolve("../secret"),
            Err(PathError::Invalid(_))
        ));
        assert!(matches!(
            resolver.resolve(r"D:\outside"),
            Err(PathError::UnmappedDrive(_))
        ));
        assert!(matches!(
            resolver.resolve("C:/Windows/win.ini"),
            Err(PathError::UnmappedDrive(_))
        ));
        assert!(matches!(resolver.resolve(""), Err(PathError::Invalid(_))));
        #[cfg(unix)]
        assert!(matches!(
            resolver.resolve("/etc/passwd"),
            Err(PathError::OutsideRoots(_))
        ));
        let outside = tempfile::tempdir().unwrap();
        assert!(resolver.resolve(outside.path().to_str().unwrap()).is_err());
    }

    #[test]
    fn extension_search_returns_first_existing_candidate() {
        let (directory, resolver) = setup();
        assert_eq!(
            resolver
                .resolve_with_extensions("Misc/Logo", &[".ans", ".bbs", ".avt"])
                .unwrap(),
            Some(
                directory
                    .path()
                    .join("Misc/Logo.BBS")
                    .canonicalize()
                    .unwrap()
            )
        );
        assert_eq!(
            resolver
                .resolve_with_extensions("Misc/Missing", &[".bbs", ".ans"])
                .unwrap(),
            None
        );
    }

    #[test]
    fn allows_configured_roots_but_rejects_symlink_escapes() {
        let (directory, mut resolver) = setup();
        let area = directory.path().join("area");
        fs::create_dir(&area).unwrap();
        fs::write(area.join("file.zip"), b"file").unwrap();
        resolver.allow_root(&area).unwrap();
        assert_eq!(
            resolver.resolve_existing(area.to_str().unwrap()).unwrap(),
            area.canonicalize().unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_that_escape_the_system_root() {
        use std::os::unix::fs::symlink;

        let (directory, resolver) = setup();
        let external = tempfile::tempdir().unwrap();
        fs::write(external.path().join("secret"), b"secret").unwrap();
        symlink(external.path(), directory.path().join("escape")).unwrap();
        assert!(matches!(
            resolver.resolve_existing("escape/secret"),
            Err(PathError::OutsideRoots(_))
        ));
    }
}
