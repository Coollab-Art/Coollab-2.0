//! Modules a part imports from, each added once per shader. The composer knows no library: a
//! [`ModuleResolver`] its caller hands it says what a module path names.

use super::copy::{Item, MemberNames, copy_items};
use super::imports::{Import, ModulePath, imported_modules, read_imports};
use super::stubs::stubs_of;
use super::{WgslComposer, aliases_wgsl, verify_declares_no_interface};
use crate::parse_wgsl::parse_validated_wgsl;
use naga::front::wgsl::parse_str;
use serde::{Deserialize, Serialize};
use slots::{Dimension, ParameterBindings};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use utils::{Error, Result, ResultExt, user_error};

/// Says what module a path names, as whoever holds a part or a module sees it: a library its
/// packages, a project its copies.
pub trait ModuleResolver {
    /// The module `path` names, for code bound as `bindings` says: a module may differ from one
    /// dimension to the other (`coollab::dimension`), or from one binding of its importer's
    /// generic parameter to the other (`coollab::mix`) - a user error for such a module imported
    /// by code binding no such thing ([`module_file_read_by`]). `None` when `path` names no
    /// module.
    fn resolve(
        &self,
        path: &ModulePath,
        bindings: &GenericBindings,
    ) -> Result<Option<ResolvedModule<'_>>>;
}

/// What code is composed for: the dimension it is placed in, `None` for code of no dimension,
/// and the ValueType each of its generic parameters is bound to. Code names the ValueType
/// families and its parameters as WGSL types (`aliases_wgsl`), and a module written per variant
/// is read in the file of its variant ([`ModuleVariant`]).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct GenericBindings {
    pub dimension: Option<Dimension>,
    pub parameters: ParameterBindings,
}

impl GenericBindings {
    pub fn of_dimension(dimension: Option<Dimension>) -> Self {
        Self {
            dimension,
            parameters: BTreeMap::new(),
        }
    }
}

/// What a file of a module written in variants - a folder of files - is written for, told by its
/// name without the extension: `2d` and `3d` a dimension, a name starting with an uppercase
/// letter a binding of its importer's generic parameter - a ValueType (`Angle`), a family
/// standing for each of its members (`Direction`), or `Any` for every binding no other file names.
/// See `317-Dimension Generic.md`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub enum ModuleVariant {
    Dimension(Dimension),
    Binding(Cow<'static, str>),
}

/// The file of a module written per binding read by every binding no other file names.
pub const ANY_BINDING_FILE: &str = "Any";

impl ModuleVariant {
    /// The variant a module's file named `file_stem` is written for; `None` for a module of one
    /// file.
    pub fn of_file_stem(file_stem: &str) -> Option<Self> {
        match file_stem {
            "2d" => Some(Self::Dimension(Dimension::Two)),
            "3d" => Some(Self::Dimension(Dimension::Three)),
            stem if stem.starts_with(|first: char| first.is_ascii_uppercase()) => {
                Some(Self::Binding(Cow::Owned(stem.to_owned())))
            }
            _ => None,
        }
    }

    /// The name of its file without the extension.
    pub fn file_stem(&self) -> &str {
        match self {
            Self::Dimension(Dimension::Two) => "2d",
            Self::Dimension(Dimension::Three) => "3d",
            Self::Binding(name) => name,
        }
    }
}

impl From<ModuleVariant> for String {
    fn from(variant: ModuleVariant) -> String {
        variant.file_stem().to_owned()
    }
}

impl TryFrom<String> for ModuleVariant {
    type Error = Error;
    fn try_from(file_stem: String) -> Result<Self> {
        Self::of_file_stem(&file_stem).ok_or_else(|| {
            user_error!("`{file_stem}` names no variant of a module")
                .fix("name it `2d`, `3d`, or after a ValueType, starting with an uppercase letter")
        })
    }
}

pub struct ResolvedModule<'a> {
    /// Shared with its holder: never copied.
    pub wgsl: Arc<str>,
    /// What the module's own imports resolve through: two copies of a module may resolve one
    /// path to two versions.
    pub imports: Box<dyn ModuleResolver + 'a>,
}

impl<T: ModuleResolver + ?Sized> ModuleResolver for &T {
    fn resolve(
        &self,
        path: &ModulePath,
        bindings: &GenericBindings,
    ) -> Result<Option<ResolvedModule<'_>>> {
        (**self).resolve(path, bindings)
    }
}

impl<T: ModuleResolver + ?Sized> ModuleResolver for Arc<T> {
    fn resolve(
        &self,
        path: &ModulePath,
        bindings: &GenericBindings,
    ) -> Result<Option<ResolvedModule<'_>>> {
        (**self).resolve(path, bindings)
    }
}

/// The file of the module `path` that code bound as `bindings` reads, among its `files`, each
/// with the variant it is written for - `None` for a module of one file. A user error for a module
/// of one file beside the files of one written in variants, two modules of one path, for a module
/// of files of a dimension and of a binding both, for one written per dimension imported by code
/// of no dimension, for one written per binding imported by code of no single generic parameter,
/// and for no file reading the binding. `None` when it has no file.
pub fn module_file_read_by<T>(
    path: &ModulePath,
    files: impl IntoIterator<Item = (Option<ModuleVariant>, T)>,
    bindings: &GenericBindings,
) -> Result<Option<T>> {
    let files: Vec<(Option<ModuleVariant>, T)> = files.into_iter().collect();
    let is_of_one_file = files.iter().any(|(written_for, _)| written_for.is_none());
    let is_per_dimension = (files.iter())
        .any(|(written_for, _)| matches!(written_for, Some(ModuleVariant::Dimension(_))));
    let is_per_binding = (files.iter())
        .any(|(written_for, _)| matches!(written_for, Some(ModuleVariant::Binding(_))));
    if is_of_one_file && (is_per_dimension || is_per_binding) {
        return Err(user_error!(
            "two modules are `{path}`: a file, and a folder of one file per variant"
        )
        .fix("rename one of them"));
    }
    if is_per_dimension && is_per_binding {
        return Err(user_error!(
            "`{path}` is written both per dimension and per binding of a generic parameter"
        )
        .fix("write it per dimension or per binding, as two modules"));
    }
    let read = if is_per_binding {
        let Some(name) = file_read_by_binding(path, &files, bindings)? else {
            return Ok(None);
        };
        Some(ModuleVariant::Binding(Cow::Owned(name)))
    } else if is_per_dimension {
        let dimension = bindings.dimension.ok_or_else(|| {
            user_error!("`{path}`, written once per dimension, is imported by code of no dimension")
                .fix("import it from code naming a ValueType without its dimension, which a placement binds to one")
        })?;
        Some(ModuleVariant::Dimension(dimension))
    } else {
        None
    };
    Ok((files.into_iter())
        .find(|(written_for, _)| *written_for == read)
        .map(|(_, file)| file))
}

/// The name of the file of `path`, written per binding, that `bindings` reads: its single generic
/// parameter's ValueType's, else that ValueType's family's, else [`ANY_BINDING_FILE`]. `None`
/// when `files` is empty.
fn file_read_by_binding<T>(
    path: &ModulePath,
    files: &[(Option<ModuleVariant>, T)],
    bindings: &GenericBindings,
) -> Result<Option<String>> {
    if files.is_empty() {
        return Ok(None);
    }
    let mut parameters = bindings.parameters.iter();
    let (Some((_, &value_type)), None) = (parameters.next(), parameters.next()) else {
        return Err(user_error!(
            "`{path}`, written once per binding of a generic parameter, is imported by code of {} generic parameters",
            bindings.parameters.len()
        )
        .fix("import it from code of a single generic parameter, `generics: {T: \"Interpolable\"}`"));
    };
    let family = value_type.family().map(|(family, _)| family);
    let candidates = [
        Some(format!("{value_type:?}")),
        family.map(|family| family.to_string()),
    ]
    .into_iter()
    .flatten()
    .chain([ANY_BINDING_FILE.to_owned()]);
    for candidate in candidates {
        let written = (files.iter()).any(|(written_for, _)| {
            matches!(written_for, Some(ModuleVariant::Binding(name)) if *name == candidate)
        });
        if written {
            return Ok(Some(candidate));
        }
    }
    Err(user_error!("`{path}` has no file for a {}", value_type.label()).fix(format!(
        "add one named after it, `{value_type:?}.wgsl`, or `{ANY_BINDING_FILE}.wgsl` for every binding no file names"
    )))
}

/// Resolves no path: for a part that imports nothing.
struct NoModules;

impl ModuleResolver for NoModules {
    fn resolve(&self, _: &ModulePath, _: &GenericBindings) -> Result<Option<ResolvedModule<'_>>> {
        Ok(None)
    }
}

/// What code is composed in: what its imports resolve through, and what it is bound to
/// ([`GenericBindings`]).
#[derive(Clone, Debug)]
pub struct CodeEnvironment {
    pub modules: SharedModuleResolver,
    pub bindings: GenericBindings,
}

impl CodeEnvironment {
    pub fn new(modules: SharedModuleResolver, dimension: Option<Dimension>) -> Self {
        Self {
            modules,
            bindings: GenericBindings::of_dimension(dimension),
        }
    }

    /// It, its generic parameters bound to `parameters`.
    pub fn with_parameters(self, parameters: ParameterBindings) -> Self {
        Self {
            bindings: GenericBindings {
                parameters,
                ..self.bindings
            },
            ..self
        }
    }

    pub fn dimension(&self) -> Option<Dimension> {
        self.bindings.dimension
    }

    /// Feeds `hasher` what `wgsl` composes into in it, without composing it: `wgsl`, what it is
    /// bound to, and the text of each module it imports, transitively, as resolved through it.
    pub(crate) fn hash_code(&self, wgsl: &str, hasher: &mut impl Hasher) -> Result<()> {
        self.bindings.hash(hasher);
        hash_with_imports(
            &self.modules,
            wgsl,
            &self.bindings,
            hasher,
            &mut HashSet::new(),
        )
    }

    /// Code importing nothing, of no dimension.
    pub fn none() -> Self {
        Self::new(SharedModuleResolver::none(), None)
    }

    /// Code importing nothing, of `dimension`.
    pub fn of_dimension(dimension: Dimension) -> Self {
        Self::new(SharedModuleResolver::none(), Some(dimension))
    }
}

/// Feeds `hasher` `wgsl`, and the path and text of each module it imports through `resolver`,
/// transitively: each (path, text) once, so an import cycle ends - the composer refuses it.
fn hash_with_imports(
    resolver: &dyn ModuleResolver,
    wgsl: &str,
    bindings: &GenericBindings,
    hasher: &mut impl Hasher,
    hashed: &mut HashSet<(String, u64)>,
) -> Result<()> {
    wgsl.hash(hasher);
    for path in imported_modules(wgsl)? {
        let path_text = path.to_string();
        path_text.hash(hasher);
        let Some(module) = resolver.resolve(&path, bindings)? else {
            // Composing it errs on the module it names nothing.
            continue;
        };
        if hashed.insert((path_text, utils::session_hash(&module.wgsl))) {
            hash_with_imports(module.imports.as_ref(), &module.wgsl, bindings, hasher, hashed)?;
        }
    }
    Ok(())
}

/// A resolver that code read through it keeps until it is composed: a `HirValueFunction` holds the
/// one its holder read it with - a library its packages, a project its copies - so composing it
/// later, in a compile task, resolves its imports as reading it did.
#[derive(Clone)]
pub struct SharedModuleResolver(Arc<dyn ModuleResolver + Send + Sync>);

impl SharedModuleResolver {
    pub fn new(resolver: impl ModuleResolver + Send + Sync + 'static) -> Self {
        Self(Arc::new(resolver))
    }

    /// Resolves no path: for code read where no module can be imported.
    pub fn none() -> Self {
        Self::new(NoModules)
    }
}

impl ModuleResolver for SharedModuleResolver {
    fn resolve(
        &self,
        path: &ModulePath,
        bindings: &GenericBindings,
    ) -> Result<Option<ResolvedModule<'_>>> {
        self.0.resolve(path, bindings)
    }
}

/// Modules by path, each file with the variant it is written for - `None` for a module of one
/// file - and its WGSL, resolved as a library resolves its own ([`module_file_read_by`]).
#[cfg(any(test, feature = "test-support"))]
pub struct StaticModules(pub &'static [(&'static str, Option<ModuleVariant>, &'static str)]);

#[cfg(any(test, feature = "test-support"))]
impl ModuleResolver for StaticModules {
    fn resolve(
        &self,
        path: &ModulePath,
        bindings: &GenericBindings,
    ) -> Result<Option<ResolvedModule<'_>>> {
        let path_text = path.to_string();
        let files = (self.0.iter())
            .filter(|(module, _, _)| *module == path_text)
            .map(|(_, written_for, wgsl)| (written_for.clone(), *wgsl));
        Ok(
            module_file_read_by(path, files, bindings)?.map(|wgsl| ResolvedModule {
                wgsl: Arc::from(wgsl),
                imports: Box::new(self),
            }),
        )
    }
}

impl std::fmt::Debug for SharedModuleResolver {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("SharedModuleResolver")
    }
}

/// The modules added to a shader.
#[derive(Default)]
pub(super) struct Modules {
    added_modules: Vec<AddedModule>,
    /// The index in `added_modules` of each.
    added: HashMap<ModuleIdentity, usize>,
}

/// A module is the same when its path, its WGSL, its bindings and what its imports resolve to
/// are: two versions of one module are two identities, two copies of one version (`user::a`
/// imported by two parts) one, and one imported by code of two dimensions, or two bindings of its
/// generic parameter, two, each naming the families and the parameters as they bind them. What its imports resolve to tells apart two copies of one text
/// importing two versions of another module, as a project may hold (`310-Module Imports.md`).
#[derive(PartialEq, Eq, Hash)]
struct ModuleIdentity {
    path: ModulePath,
    wgsl: Arc<str>,
    bindings: GenericBindings,
    imported: Vec<(String, Item)>,
}

struct AddedModule {
    /// Its items, by the name it declares them with.
    items: HashMap<String, Item>,
    /// What naga parsed: its WGSL, imports blanked, and its stubs.
    parsed_source: String,
}

impl WgslComposer {
    /// The item each of `imports` names, under the name it is imported as, each module added once
    /// per `bindings`, the importing code's. `importers` holds the modules whose imports are
    /// being resolved, the last one importing these.
    pub(super) fn resolve_imports(
        &mut self,
        imports: &[Import],
        resolver: &dyn ModuleResolver,
        bindings: &GenericBindings,
        importers: &mut Vec<(ModulePath, Arc<str>)>,
    ) -> Result<Vec<(String, Item)>> {
        let mut paths: Vec<&ModulePath> = Vec::new();
        for import in imports {
            if !paths.contains(&&import.module) {
                paths.push(&import.module);
            }
        }
        let mut bound = Vec::with_capacity(imports.len());
        for path in paths {
            let imported: Vec<&Import> = (imports.iter())
                .filter(|import| import.module == *path)
                .collect();
            let line = imported.first().map_or(0, |import| import.line);
            let module = (resolver.resolve(path, bindings))
                .with_context(|| format!("line {line}: importing `{path}`"))?;
            let Some(module) = module else {
                for import in &imported {
                    verify_imports_no_module(import, resolver, bindings)?;
                }
                return Err(user_error!("line {line}: no module `{path}`").fix(
                    "name a module by its package, then its folders and its file: `package::folder::file`",
                ));
            };
            let index = self.add_module(path, &module, bindings, importers)?;
            for import in imported {
                let module = &self.modules.added_modules[index];
                let Some(item) = module.items.get(&import.item).copied() else {
                    verify_imports_no_module(import, resolver, bindings)?;
                    return Err(module.no_item_error(import));
                };
                if bound.iter().any(|(name, _)| *name == import.name) {
                    return Err(user_error!(
                        "line {}: a second import named `{}`",
                        import.line,
                        import.name
                    )
                    .fix(format!(
                        "import it under another name: `{} as other_name`",
                        import.item
                    )));
                }
                bound.push((import.name.clone(), item));
            }
        }
        Ok(bound)
    }

    fn add_module(
        &mut self,
        path: &ModulePath,
        module: &ResolvedModule,
        bindings: &GenericBindings,
        importers: &mut Vec<(ModulePath, Arc<str>)>,
    ) -> Result<usize> {
        let importing = (path.clone(), module.wgsl.clone());
        if let Some(start) = importers.iter().position(|importer| *importer == importing) {
            let cycle = (importers[start..].iter())
                .map(|(importer, _)| format!("`{importer}`"))
                .chain([format!("`{path}`")])
                .collect::<Vec<_>>()
                .join(" -> ");
            return Err(user_error!("modules importing each other: {cycle}")
                .fix("move what they share into a module of its own, which each of them imports"));
        }
        let (body, imports) = read_imports(&module.wgsl)
            .with_context(|| format!("reading the imports of `{path}`"))?;
        importers.push(importing);
        let imported = self
            .resolve_imports(&imports, &*module.imports, bindings, importers)
            .with_context(|| format!("importing into `{path}`"));
        importers.pop();
        let identity = ModuleIdentity {
            path: path.clone(),
            wgsl: module.wgsl.clone(),
            bindings: bindings.clone(),
            imported: imported?,
        };
        if let Some(&index) = self.modules.added.get(&identity) {
            return Ok(index);
        }
        let (stubs, bound_by_stubs) = stubs_of(&self.composed, &identity.imported, HashMap::new())?;
        let what = format!("the module `{path}`");
        // After its body, so it keeps its own line numbers.
        let aliases = aliases_wgsl(bindings)?;
        let parsed_source = format!("{body}\n{aliases}{stubs}");
        let (parsed, _) = parse_validated_wgsl(&parsed_source, &what)?;
        verify_declares_no_interface(&parsed, &what, &HashMap::new())?;
        let bound: HashMap<String, Item> = (identity.imported.iter().cloned())
            .chain(bound_by_stubs)
            .collect();
        let prefix = format!("m{}_", self.modules.added_modules.len());
        let items = copy_items(
            &parsed,
            &mut self.composed,
            &bound,
            &prefix,
            MemberNames::Kept,
        )?;
        self.modules.added_modules.push(AddedModule {
            items,
            parsed_source,
        });
        let index = self.modules.added_modules.len() - 1;
        self.modules.added.insert(identity, index);
        Ok(index)
    }
}

impl AddedModule {
    /// Why `import` names none of the module's items.
    fn no_item_error(&self, import: &Import) -> Error {
        let Import {
            module, item, line, ..
        } = import;
        // naga keeps no untyped constant, which it folds where it is used: the module declares
        // one when a use of it parses.
        let used = format!("{}\nconst used_by_an_import = {item};", self.parsed_source);
        if parse_str(&used).is_ok() {
            return user_error!(
                "line {line}: `{module}` declares `{item}` as a constant of no type, which cannot be imported"
            )
            .fix(format!("give it a type: `const {item}: f32 = ...;`"));
        }
        let mut names: Vec<String> = (self.items.keys())
            .map(|name| format!("`{name}`"))
            .collect();
        names.sort();
        let declared = if names.is_empty() {
            "it declares nothing".to_owned()
        } else {
            format!("import one of what it declares: {}", names.join(", "))
        };
        user_error!("line {line}: `{module}` declares no `{item}`").fix(declared)
    }
}

/// Errs when `import`, which names no item, names a module: a path naga cannot parse would call
/// its items.
fn verify_imports_no_module(
    import: &Import,
    resolver: &dyn ModuleResolver,
    bindings: &GenericBindings,
) -> Result<()> {
    let as_module = import.module.joined(&import.item);
    if resolver.resolve(&as_module, bindings)?.is_some() {
        return Err(module_only_import(&as_module, import.line));
    }
    Ok(())
}

/// Shared with the reader, which refuses `package::module` alone without asking any resolver.
pub(super) fn module_only_import(module: &impl std::fmt::Display, line: usize) -> Error {
    user_error!("line {line}: an import of the module `{module}`, not of an item of it").fix(format!(
        "import each item you use from it, `import {module}::{{item, other}};`, and call it by its name: a path in the code, as `module::item(p)`, is not supported"
    ))
}
