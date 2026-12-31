//! `resolveModuleName` as a language service with no resolution of its own runs it: classic,
//! node10, and the `exports` of node16, nodenext and bundler.

use serde_json::Value;

use crate::program::{combine_paths, directory_path, normalize_path};

const TS: u8 = 1;
const JS: u8 = 2;
const DTS: u8 = 4;
const JSON: u8 = 8;

#[derive(Clone, Debug)]
pub struct Resolved {
    pub file_name: String,
    /// With its dot, as the file name ends.
    pub extension: String,
    /// The specifier was written with the TypeScript extension the file has.
    pub using_ts_extension: bool,
}

impl Resolved {
    pub fn is_external_library(&self) -> bool {
        self.file_name.contains("/node_modules/")
    }

    pub fn is_ts_or_json(&self) -> bool {
        matches!(self.extension.as_str(), ".ts" | ".tsx" | ".d.ts" | ".mts" | ".d.mts" | ".cts" | ".d.cts" | ".json") || self.extension.starts_with(".d.")
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Classic,
    Node10,
    /// node16 and nodenext.
    Node16,
    Bundler,
}

fn strip_extension(path: &str) -> &str {
    for extension in [".d.ts", ".d.mts", ".d.cts", ".ts", ".tsx", ".js", ".jsx"] {
        if let Some(stripped) = path.strip_suffix(extension) {
            return stripped;
        }
    }
    path
}

/// `getRelativePathIfInSameVolume`
fn relative_to(directory: &str, path: &str) -> Option<String> {
    let root = |p: &str| match p.find("://") {
        Some(scheme) => p[scheme + 3..].find('/').map_or(p.len(), |i| scheme + 3 + i + 1),
        None => usize::from(p.starts_with('/')),
    };
    let (from_root, to_root) = (root(directory), root(path));
    if directory[..from_root] != path[..to_root] {
        return None;
    }
    let from: Vec<&str> = directory[from_root..].split('/').filter(|p| !p.is_empty()).collect();
    let to: Vec<&str> = path[to_root..].split('/').filter(|p| !p.is_empty()).collect();
    let common = from.iter().zip(&to).take_while(|(a, b)| a == b).count();
    let mut parts = vec![".."; from.len() - common];
    parts.extend_from_slice(&to[common..]);
    Some(parts.join("/"))
}

/// `baseUrl`, `paths` and `rootDirs`: where a specifier is looked for before the usual rules.
#[derive(Default)]
pub struct Mapping {
    base_url: Option<String>,
    paths: Vec<(String, Vec<String>)>,
    root_dirs: Vec<String>,
}

impl Mapping {
    /// From the options as they were set: `paths` and `rootDirs` as JSON, or a list with commas.
    pub fn new(written: &std::collections::HashMap<String, String>) -> Mapping {
        let paths = match written.get("paths").and_then(|t| serde_json::from_str(t).ok()) {
            Some(Value::Object(paths)) => paths
                .iter()
                .map(|(key, list)| {
                    let list = list.as_array().map(|l| l.iter().filter_map(|v| v.as_str().map(str::to_string)).collect());
                    (key.clone(), list.unwrap_or_default())
                })
                .collect(),
            _ => Vec::new(),
        };
        let root_dirs = written
            .get("rootDirs")
            .map(|t| match serde_json::from_str::<Vec<String>>(t) {
                Ok(list) => list,
                Err(_) => t.split(',').map(str::to_string).collect(),
            })
            .unwrap_or_default();
        Mapping { base_url: written.get("baseUrl").filter(|b| !b.is_empty()).cloned(), paths, root_dirs }
    }

    /// `tryGetModuleNameFromRootDirs`: the shortest way from one root directory's tree to the
    /// other's, both laid over each other, without its extension handled.
    pub(crate) fn across_root_dirs(&self, from_directory: &str, to: &str) -> Option<String> {
        let inside = |path: &str| -> Vec<String> {
            let below = self.root_dirs.iter().filter_map(|root| relative_to(&normalize_path(root), path));
            below.filter(|r| r != ".." && !r.starts_with("../")).collect()
        };
        let targets = inside(to);
        let ways = inside(from_directory).into_iter().flat_map(|source| {
            targets.iter().filter_map(move |target| relative_to(&source, target)).map(|way| {
                if way.starts_with("../") { way } else { format!("./{way}") }
            })
        });
        ways.min_by_key(|way| way.matches('/').count())
    }

    /// `getLocalModuleSpecifier`: the name by `baseUrl` or `paths` that serves better than the
    /// relative one, if there is one.
    pub(crate) fn specifier(&self, to: &str, relative: &str, extension: Option<&str>) -> Option<String> {
        if self.base_url.is_none() && self.paths.is_empty() {
            return None;
        }
        // The worker's host has no current directory.
        let base = normalize_path(self.base_url.as_deref().unwrap_or(""));
        let from_base = relative_to(&base, to)?;
        let extensionless = strip_extension(&from_base);
        let minimal = extensionless.strip_suffix("/index").unwrap_or(extensionless);
        let script = format!("{extensionless}{}", extension.unwrap_or(".js"));
        let preferred = if extension.is_some() { script.as_str() } else { minimal };
        let by_paths = self.paths.iter().find_map(|(key, list)| {
            list.iter().find_map(|written| {
                let normalized = normalize_path(written);
                let pattern = relative_to(&base, &normalized).unwrap_or(normalized);
                let mut candidates = vec![preferred, minimal, extensionless, script.as_str()];
                if [".ts", ".tsx", ".js", ".jsx", ".json"].iter().any(|e| pattern.ends_with(e)) {
                    candidates.push(from_base.as_str());
                }
                match pattern.split_once('*') {
                    Some((prefix, suffix)) => candidates.iter().find_map(|value| {
                        if value.len() < prefix.len() + suffix.len() || !value.starts_with(prefix) || !value.ends_with(suffix) {
                            return None;
                        }
                        let matched = &value[prefix.len()..value.len() - suffix.len()];
                        (!matched.starts_with('.') && !matched.starts_with('/')).then(|| key.replacen('*', matched, 1))
                    }),
                    None => candidates.contains(&pattern.as_str()).then(|| key.clone()),
                }
            })
        });
        let other = match by_paths {
            Some(name) => name,
            None => {
                self.base_url.as_ref()?;
                preferred.to_string()
            }
        };
        let components = |path: &str| path.strip_prefix("./").unwrap_or(path).matches('/').count();
        (!other.starts_with("..") && components(relative) >= components(&other)).then_some(other)
    }

    /// `matchPatternOrExact`: the substitutions for a name, and what its `*` stands for.
    fn matched<'n>(&self, name: &'n str) -> Option<(&[String], Option<&'n str>)> {
        if let Some((_, list)) = self.paths.iter().find(|(key, _)| !key.contains('*') && key == name) {
            return Some((list, None));
        }
        let mut best: Option<(usize, &[String], &'n str)> = None;
        for (key, list) in &self.paths {
            let Some((prefix, suffix)) = key.split_once('*') else { continue };
            if suffix.contains('*') || best.is_some_and(|b| b.0 >= prefix.len()) {
                continue;
            }
            if name.len() >= prefix.len() + suffix.len() && name.starts_with(prefix) && name.ends_with(suffix) {
                best = Some((prefix.len(), list, &name[prefix.len()..name.len() - suffix.len()]));
            }
        }
        best.map(|(_, list, star)| (list, Some(star)))
    }
}

pub struct Resolver<'a> {
    pub mapping: &'a Mapping,
    pub exists: &'a dyn Fn(&str) -> bool,
    pub read: &'a dyn Fn(&str) -> Option<String>,
    pub kind: Kind,
    pub resolve_json: bool,
    /// The specifier is resolved as an ECMAScript module's import is.
    pub esm: bool,
}

pub fn is_relative(name: &str) -> bool {
    name.starts_with("./") || name.starts_with("../") || name == "." || name == ".." || name.starts_with('/') || name.contains("://") || name.as_bytes().get(1) == Some(&b':')
}

const KNOWN: [&str; 12] = [".d.ts", ".d.mts", ".d.cts", ".mjs", ".mts", ".cjs", ".cts", ".ts", ".js", ".tsx", ".jsx", ".json"];

fn extension_of(path: &str) -> Option<&str> {
    let base = path.rsplit('/').next().unwrap_or(path);
    KNOWN
        .iter()
        .find(|e| base.len() > e.len() && base.ends_with(*e))
        .map(|e| &path[path.len() - e.len()..])
        .or_else(|| base.rfind('.').map(|i| &path[path.len() - (base.len() - i)..]))
}

fn mangle(name: &str) -> String {
    match name.strip_prefix('@') {
        Some(scoped) => scoped.replacen('/', "__", 1),
        None => name.to_string(),
    }
}

impl Resolver<'_> {
    pub fn resolve(&self, name: &str, containing_file: &str) -> Option<Resolved> {
        let directory = directory_path(containing_file).to_string();
        let secondary = if self.resolve_json { JS | JSON } else { JS };
        [TS | DTS, secondary].into_iter().find_map(|extensions| match self.kind {
            Kind::Classic => self.classic(extensions, name, &directory),
            _ => self.node(extensions, name, &directory),
        })
    }

    /// `tryLoadModuleUsingOptionalResolutionSettings`
    fn mapped(&self, extensions: u8, name: &str, directory: &str) -> Option<Resolved> {
        let mapping = self.mapping;
        let written_relative = matches!(name, "." | "..") || ["./", "../", ".\\", "..\\"].iter().any(|p| name.starts_with(p));
        if !mapping.paths.is_empty() && !written_relative {
            if let Some((substitutions, star)) = mapping.matched(name) {
                let base = mapping.base_url.as_deref().unwrap_or("");
                return substitutions.iter().find_map(|substitution| {
                    let path = match star {
                        Some(star) if !star.is_empty() => substitution.replacen('*', star, 1),
                        _ => substitution.clone(),
                    };
                    let candidate = normalize_path(&combine_paths(base, &path));
                    if extension_of(substitution).is_some() && (self.exists)(&candidate) {
                        let extension = extension_of(&candidate)?.to_string();
                        return Some(Resolved { file_name: candidate, extension, using_ts_extension: false });
                    }
                    self.loaded(extensions, &candidate)
                });
            }
        }
        if !is_relative(name) {
            let base = mapping.base_url.as_deref()?;
            return self.loaded(extensions, &normalize_path(&combine_paths(base, name)));
        }
        let candidate = normalize_path(&combine_paths(directory, name));
        let roots: Vec<String> = mapping
            .root_dirs
            .iter()
            .map(|root| {
                let mut root = normalize_path(root);
                if !root.ends_with('/') {
                    root.push('/');
                }
                root
            })
            .collect();
        let mut longest: Option<usize> = None;
        for (i, root) in roots.iter().enumerate() {
            if candidate.starts_with(root.as_str()) && longest.is_none_or(|l| roots[l].len() < root.len()) {
                longest = Some(i);
            }
        }
        let longest = longest?;
        let suffix = &candidate[roots[longest].len()..];
        self.loaded(extensions, &candidate).or_else(|| {
            (0..roots.len())
                .filter(|&i| mapping.root_dirs[i] != mapping.root_dirs[longest])
                .find_map(|i| self.loaded(extensions, &format!("{}{suffix}", roots[i])))
        })
    }

    /// A candidate path, as the resolution kind loads it.
    fn loaded(&self, extensions: u8, candidate: &str) -> Option<Resolved> {
        if self.kind == Kind::Classic {
            return self.file(extensions, candidate);
        }
        self.file(extensions, candidate).or_else(|| self.directory(extensions, candidate, self.package_json(candidate).as_ref()))
    }

    fn classic(&self, extensions: u8, name: &str, directory: &str) -> Option<Resolved> {
        if let Some(found) = self.mapped(extensions, name, directory) {
            return Some(found);
        }
        if is_relative(name) {
            return self.file(extensions, &normalize_path(&combine_paths(directory, name)));
        }
        let mut current = directory.to_string();
        loop {
            if let Some(found) = self.file(extensions, &normalize_path(&combine_paths(&current, name))) {
                return Some(found);
            }
            let parent = directory_path(&current).to_string();
            if parent == current || parent.is_empty() {
                break;
            }
            current = parent;
        }
        if extensions & (TS | DTS) != 0 {
            let mut current = directory.to_string();
            loop {
                let types = combine_paths(&current, "node_modules/@types");
                if let Some(found) = self.in_node_modules(DTS, &mangle(name), &types) {
                    return Some(found);
                }
                let parent = directory_path(&current).to_string();
                if parent == current || parent.is_empty() {
                    break;
                }
                current = parent;
            }
        }
        None
    }

    fn node(&self, extensions: u8, name: &str, directory: &str) -> Option<Resolved> {
        if let Some(found) = self.mapped(extensions, name, directory) {
            return Some(found);
        }
        if is_relative(name) {
            let mut candidate = normalize_path(&combine_paths(directory, name));
            let trailing = name.ends_with('/') || name == "." || name == ".." || name.ends_with("/.") || name.ends_with("/..");
            if trailing {
                candidate = candidate.trim_end_matches('/').to_string();
            } else if let Some(found) = self.file(extensions, &candidate) {
                return Some(found);
            }
            return self.directory(extensions, &candidate, self.package_json(&candidate).as_ref());
        }
        if name.contains(':') {
            return None;
        }
        let mut current = directory.to_string();
        loop {
            if current.rsplit('/').next() != Some("node_modules") {
                let folder = combine_paths(&current, "node_modules");
                if let Some(found) = self.in_node_modules(extensions, name, &folder) {
                    return Some(found);
                }
                if extensions & DTS != 0 {
                    let types = combine_paths(&folder, "@types");
                    if let Some(found) = self.in_node_modules(DTS, &mangle(name), &types) {
                        return Some(found);
                    }
                }
            }
            // A relative name is in a folder of the current directory, which is looked in last.
            let parent = directory_path(&current).to_string();
            if parent == current {
                return None;
            }
            current = parent;
        }
    }

    /// `loadModuleFromFile`
    fn file(&self, extensions: u8, candidate: &str) -> Option<Resolved> {
        if let Some(written) = extension_of(candidate) {
            let stem = &candidate[..candidate.len() - written.len()];
            if let Some(found) = self.adding(extensions, stem, written) {
                return Some(found);
            }
        }
        // ECMAScript imports in Node need their extension.
        if self.kind == Kind::Node16 && self.esm {
            return None;
        }
        self.adding(extensions, candidate, "")
    }

    /// `tryAddingExtensions`
    fn adding(&self, extensions: u8, stem: &str, written: &str) -> Option<Resolved> {
        let attempt = |wanted: u8, extension: &str, using: &[&str]| -> Option<Resolved> {
            if extensions & wanted == 0 {
                return None;
            }
            let file_name = format!("{stem}{extension}");
            (self.exists)(&file_name).then(|| Resolved { file_name, extension: extension.to_string(), using_ts_extension: using.contains(&written) })
        };
        match written {
            ".mjs" | ".mts" | ".d.mts" => attempt(TS, ".mts", &[".mts", ".d.mts"]).or_else(|| attempt(DTS, ".d.mts", &[".mts", ".d.mts"])).or_else(|| attempt(JS, ".mjs", &[])),
            ".cjs" | ".cts" | ".d.cts" => attempt(TS, ".cts", &[".cts", ".d.cts"]).or_else(|| attempt(DTS, ".d.cts", &[".cts", ".d.cts"])).or_else(|| attempt(JS, ".cjs", &[])),
            ".json" => attempt(DTS, ".d.json.ts", &[]).or_else(|| attempt(JSON, ".json", &[])),
            ".tsx" | ".jsx" => attempt(TS, ".tsx", &[".tsx"])
                .or_else(|| attempt(TS, ".ts", &[".tsx"]))
                .or_else(|| attempt(DTS, ".d.ts", &[".tsx"]))
                .or_else(|| attempt(JS, ".jsx", &[]))
                .or_else(|| attempt(JS, ".js", &[])),
            ".ts" | ".d.ts" | ".js" | "" => attempt(TS, ".ts", &[".ts", ".d.ts"])
                .or_else(|| attempt(TS, ".tsx", &[]))
                .or_else(|| attempt(DTS, ".d.ts", &[".ts", ".d.ts"]))
                .or_else(|| attempt(JS, ".js", &[]))
                .or_else(|| attempt(JS, ".jsx", &[])),
            other => {
                if extensions & DTS == 0 {
                    return None;
                }
                let file_name = format!("{stem}.d{other}.ts");
                (self.exists)(&file_name).then(|| Resolved { file_name, extension: format!(".d{other}.ts"), using_ts_extension: false })
            }
        }
    }

    fn package_json(&self, directory: &str) -> Option<Value> {
        let text = (self.read)(&combine_paths(directory, "package.json"))?;
        serde_json::from_str(&text).ok()
    }

    /// A file a `package.json` field names, taken only as it is written.
    fn exact(&self, extensions: u8, path: &str) -> Option<Resolved> {
        let extension = extension_of(path)?;
        let wanted = match extension {
            ".ts" | ".tsx" | ".mts" | ".cts" => TS,
            ".d.ts" | ".d.mts" | ".d.cts" => DTS,
            ".js" | ".jsx" | ".mjs" | ".cjs" => JS,
            ".json" => JSON,
            _ => return None,
        };
        (extensions & wanted != 0 && (self.exists)(path))
            .then(|| Resolved { file_name: path.to_string(), extension: extension.to_string(), using_ts_extension: false })
    }

    /// `loadNodeModuleFromDirectoryWorker`
    fn directory(&self, extensions: u8, candidate: &str, package: Option<&Value>) -> Option<Resolved> {
        let field = |name: &str| package.and_then(|p| p.get(name)).and_then(Value::as_str).filter(|v| !v.is_empty());
        let mut named = None;
        if extensions & DTS != 0 {
            named = field("typings").or_else(|| field("types"));
        }
        if named.is_none() && extensions & (TS | JS | DTS) != 0 {
            named = field("main");
        }
        if let Some(named) = named {
            let path = normalize_path(&combine_paths(candidate, named));
            let expanded = if extensions == DTS { TS | DTS } else { extensions };
            let found = self.exact(extensions, &path).or_else(|| self.file(expanded, &path)).or_else(|| self.file(expanded, &combine_paths(&path, "index")));
            if found.is_some() {
                return found;
            }
        }
        if self.kind == Kind::Node16 && self.esm {
            return None;
        }
        self.file(extensions, &combine_paths(candidate, "index"))
    }

    /// `loadModuleFromSpecificNodeModulesDirectory`
    fn in_node_modules(&self, extensions: u8, name: &str, folder: &str) -> Option<Resolved> {
        let candidate = normalize_path(&combine_paths(folder, name));
        let mut parts = name.splitn(if name.starts_with('@') { 3 } else { 2 }, '/');
        let mut package = parts.next().unwrap_or_default().to_string();
        if name.starts_with('@') {
            if let Some(second) = parts.next() {
                package = format!("{package}/{second}");
            }
        }
        let rest = name.strip_prefix(package.as_str()).unwrap_or_default().trim_start_matches('/');
        let package_directory = combine_paths(folder, &package);
        let root = self.package_json(&package_directory);
        let exports = matches!(self.kind, Kind::Node16 | Kind::Bundler);
        if let Some(map) = root.as_ref().filter(|_| exports).and_then(|p| p.get("exports")).filter(|v| !v.is_null()) {
            let subpath = if rest.is_empty() { ".".to_string() } else { format!("./{rest}") };
            return self.exported(extensions, &package_directory, map, &subpath);
        }
        if !rest.is_empty() {
            if let Some(found) = self.file(extensions, &candidate) {
                return Some(found);
            }
            return self.directory(extensions, &candidate, self.package_json(&candidate).as_ref());
        }
        self.file(extensions, &candidate).or_else(|| self.directory(extensions, &candidate, root.as_ref()))
    }

    /// `loadModuleFromExports`
    fn exported(&self, extensions: u8, package: &str, exports: &Value, subpath: &str) -> Option<Resolved> {
        let by_path = exports.as_object().is_some_and(|map| map.keys().any(|k| k.starts_with('.')));
        if !by_path {
            return if subpath == "." { self.target(extensions, package, exports, "") } else { None };
        }
        let map = exports.as_object()?;
        if let Some(target) = map.get(subpath).filter(|_| !subpath.contains('*')) {
            return self.target(extensions, package, target, "");
        }
        let mut best: Option<(&str, &str)> = None;
        for key in map.keys() {
            let Some((head, tail)) = key.split_once('*') else { continue };
            if subpath.len() >= head.len() + tail.len() && subpath.starts_with(head) && subpath.ends_with(tail) && best.is_none_or(|(k, _)| head.len() > k.find('*').unwrap_or(0)) {
                best = Some((key, &subpath[head.len()..subpath.len() - tail.len()]));
            }
        }
        let (key, matched) = best?;
        self.target(extensions, package, map.get(key)?, matched)
    }

    fn target(&self, extensions: u8, package: &str, target: &Value, matched: &str) -> Option<Resolved> {
        match target {
            Value::String(written) => {
                let path = normalize_path(&combine_paths(package, &written.replace('*', matched)));
                // A declaration or source file beside the script stands for it.
                match extension_of(&path) {
                    Some(extension @ (".js" | ".jsx" | ".mjs" | ".cjs")) if extensions & (TS | DTS) != 0 => {
                        self.adding(extensions & (TS | DTS), &path[..path.len() - extension.len()], extension)
                    }
                    _ => self.exact(extensions, &path),
                }
            }
            Value::Object(conditions) => conditions.iter().find_map(|(condition, value)| {
                let mode = if self.esm || self.kind == Kind::Bundler { "import" } else { "require" };
                let applies = condition == "default" || condition == mode || condition == "types" || (self.kind == Kind::Node16 && condition == "node");
                applies.then(|| self.target(extensions, package, value, matched)).flatten()
            }),
            Value::Array(targets) => targets.iter().find_map(|t| self.target(extensions, package, t, matched)),
            _ => None,
        }
    }
}
