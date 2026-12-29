use std::str::FromStr;

use crate::Error;

/// The parsed parts of an absolute Bazel label. The original spelling remains the identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Label<'a> {
    /// Repository prefix including `@` or `@@`, or `None` for the main repository.
    pub repository: Option<&'a str>,
    pub package: &'a str,
    pub target: &'a str,
}

impl<'a> Label<'a> {
    /// Parse an absolute label without applying any repository mapping or rewriting it.
    pub fn parse(label: &'a str) -> Result<Self, Error> {
        let invalid = || Error::InvalidLabel(label.to_owned());
        let Some((repository, path)) = split_absolute(label) else {
            // @repo and @@repo are valid shorthand for a repository's root-package target.
            let name = label.strip_prefix('@').ok_or_else(invalid)?;
            let name = name.strip_prefix('@').unwrap_or(name);
            if name.is_empty() || !valid_repository(name) {
                return Err(invalid());
            }
            return Ok(Self {
                repository: Some(label),
                package: "",
                target: name,
            });
        };
        let (package, target) = path
            .split_once(':')
            .unwrap_or_else(|| (path, path.rsplit('/').next().unwrap_or(path)));
        if !valid_package(package) || !valid_target(target) {
            return Err(invalid());
        }
        Ok(Self {
            repository,
            package,
            target,
        })
    }
}

/// A repository-qualified, segment-aware package prefix. `//` matches all main packages.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PackagePrefix {
    repository: Option<String>,
    package: String,
}

impl FromStr for PackagePrefix {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self, Error> {
        let (repository, package) = split_absolute(value)
            .filter(|(_, package)| valid_package(package))
            .ok_or_else(|| Error::InvalidPackage(value.to_owned()))?;
        Ok(Self {
            repository: repository.map(str::to_owned),
            package: package.to_owned(),
        })
    }
}

impl PackagePrefix {
    pub(crate) fn package(&self) -> &str {
        &self.package
    }

    /// Check the exact repository and either the package itself or a descendant package.
    pub fn matches(&self, repository: Option<&str>, package: &str) -> bool {
        self.repository.as_deref() == repository
            && (self.package.is_empty()
                || package == self.package
                || package
                    .strip_prefix(&self.package)
                    .is_some_and(|suffix| suffix.starts_with('/')))
    }
}

fn split_absolute(value: &str) -> Option<(Option<&str>, &str)> {
    let (prefix, path) = value.split_once("//")?;
    let repository = match prefix {
        "" | "@" | "@@" => None,
        _ => {
            let name = prefix.strip_prefix('@')?;
            let name = name.strip_prefix('@').unwrap_or(name);
            if !valid_repository(name) {
                return None;
            }
            Some(prefix)
        }
    };
    Some((repository, path))
}

fn valid_repository(name: &str) -> bool {
    name != "."
        && name != ".."
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_.+-".contains(&byte))
}

fn valid_package(package: &str) -> bool {
    package.is_empty()
        || (package
            .bytes()
            .all(|byte| (b' '..=b'~').contains(&byte) && !matches!(byte, b':' | b'\\'))
            && package
                .split('/')
                .all(|segment| segment.bytes().any(|byte| byte != b'.')))
}

fn valid_target(target: &str) -> bool {
    let mut segments = target.split('/').peekable();
    while let Some(segment) = segments.next() {
        if segment.is_empty() || segment == ".." || (segment == "." && segments.peek().is_some()) {
            return false;
        }
    }
    target
        .chars()
        .all(|ch| !matches!(ch, ':' | '\\' | '\u{0}'..='\u{1f}' | '\u{7f}'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_prefix_respects_segments_and_repository_spelling() {
        let prefix: PackagePrefix = "@@repo+//lib".parse().unwrap();
        assert!(prefix.matches(Some("@@repo+"), "lib"));
        assert!(prefix.matches(Some("@@repo+"), "lib/nested"));
        assert!(!prefix.matches(Some("@@repo+"), "library"));
        assert!(!prefix.matches(Some("@repo+"), "lib"));
        assert!("//lib:target".parse::<PackagePrefix>().is_err());
    }
}
