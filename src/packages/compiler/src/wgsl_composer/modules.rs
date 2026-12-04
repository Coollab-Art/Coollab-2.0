//! Modules a part imports from, each added once per shader. The composer knows no library: a
//! [`ModuleResolver`] its caller hands it says what a module path names.

use super::copy::{Item, copy_items};
use super::imports::{Import, ModulePath, read_imports};
use super::stubs::stubs_of;
use super::{WgslComposer, family_aliases_wgsl, verify_declares_no_interface};
use crate::parse_wgsl::parse_validated_wgsl;
use naga::front::wgsl::parse_str;
use slots::Dimension;
use std::collections::HashMap;
use std::sync::Arc;
use utils::{Error, Result, ResultExt, user_error};

/// Says what module a path names, as whoever holds a part or a module sees it: a library its
/// packages, a project its copies.
pub trait ModuleResolver {
    /// The module `path` names, for code of `dimension` (`None` for code of no dimension): a
    /// module may differ from one dimension to the other (`coollab::dimension`) - a user error
    /// for a module written per dimension imported by code of no dimension
    /// ([`module_file_read_by`]). `None` when `path` names no module.
    fn resolve(
        &self,
        path: &ModulePath,
        dimension: Option<Dimension>,
    ) -> Result<Option<ResolvedModule<'_>>>;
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
        dimension: Option<Dimension>,
    ) -> Result<Option<ResolvedModule<'_>>> {
        (**self).resolve(path, dimension)
    }
}

impl<T: ModuleResolver + ?Sized> ModuleResolver for Arc<T> {
    fn resolve(
        &self,
        path: &ModulePath,
        dimension: Option<Dimension>,
    ) -> Result<Option<ResolvedModule<'_>>> {
        (**self).resolve(path, dimension)
    }
}

/// The file of the module `path` that code of `dimension` reads, among its `files`, each with the
/// dimension it is written for - `None` for a module of one file. A user error for a module written
/// once per dimension imported by code of no dimension, and for a module of one file beside the
/// files of one written per dimension, two modules of one path. `None` when it has no file.
pub fn module_file_read_by<T>(
    path: &ModulePath,
    files: impl IntoIterator<Item = (Option<Dimension>, T)>,
    dimension: Option<Dimension>,
) -> Result<Option<T>> {
    let files: Vec<(Option<Dimension>, T)> = files.into_iter().collect();
    let is_of_one_file = files.iter().any(|(written_for, _)| written_for.is_none());
    let is_per_dimension = files.iter().any(|(written_for, _)| written_for.is_some());
    if is_of_one_file && is_per_dimension {
        return Err(user_error!(
            "two modules are `{path}`: a file, and a folder of one file per dimension"
        )
        .fix("rename one of them"));
    }
    if is_per_dimension && dimension.is_none() {
        return Err(user_error!(
            "`{path}`, written once per dimension, is imported by code of no dimension"
        )
        .fix("import it from code naming a ValueType without its dimension, which a placement binds to one"));
    }
    Ok((files.into_iter())
        .find(|(written_for, _)| written_for.is_none() || *written_for == dimension)
        .map(|(_, file)| file))
}

/// Resolves no path: for a part that imports nothing.
struct NoModules;

impl ModuleResolver for NoModules {
    fn resolve(&self, _: &ModulePath, _: Option<Dimension>) -> Result<Option<ResolvedModule<'_>>> {
        Ok(None)
    }
}

/// What code is composed in: what its imports resolve through, and its dimension, which names the
/// ValueType families (`family_aliases_wgsl`) and picks the file of a module written per dimension;
/// `None` for code of no dimension.
#[derive(Clone, Debug)]
pub struct CodeEnvironment {
    pub modules: SharedModuleResolver,
    pub dimension: Option<Dimension>,
}

impl CodeEnvironment {
    pub fn new(modules: SharedModuleResolver, dimension: Option<Dimension>) -> Self {
        Self { modules, dimension }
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
        dimension: Option<Dimension>,
    ) -> Result<Option<ResolvedModule<'_>>> {
        self.0.resolve(path, dimension)
    }
}

/// Modules by path, each file with the dimension it is written for - `None` for a module of one
/// file - and its WGSL, resolved as a library resolves its own ([`module_file_read_by`]).
#[cfg(any(test, feature = "test-support"))]
pub struct StaticModules(pub &'static [(&'static str, Option<Dimension>, &'static str)]);

#[cfg(any(test, feature = "test-support"))]
impl ModuleResolver for StaticModules {
    fn resolve(
        &self,
        path: &ModulePath,
        dimension: Option<Dimension>,
    ) -> Result<Option<ResolvedModule<'_>>> {
        let path_text = path.to_string();
        let files = (self.0.iter())
            .filter(|(module, _, _)| *module == path_text)
            .map(|(_, written_for, wgsl)| (*written_for, *wgsl));
        Ok(
            module_file_read_by(path, files, dimension)?.map(|wgsl| ResolvedModule {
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

/// A module is the same when its path, its WGSL, its dimension and what its imports resolve to
/// are: two versions of one module are two identities, two copies of one version (`user::a`
/// imported by two parts) one, and one imported by code of two dimensions two, each naming the
/// families as its dimension does. What its imports resolve to tells apart two copies of one text
/// importing two versions of another module, as a project may hold (`310-Module Imports.md`).
#[derive(PartialEq, Eq, Hash)]
struct ModuleIdentity {
    path: ModulePath,
    wgsl: Arc<str>,
    dimension: Option<Dimension>,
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
    /// per `dimension`, the importing code's. `importers` holds the modules whose imports are
    /// being resolved, the last one importing these.
    pub(super) fn resolve_imports(
        &mut self,
        imports: &[Import],
        resolver: &dyn ModuleResolver,
        dimension: Option<Dimension>,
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
            let module = (resolver.resolve(path, dimension))
                .with_context(|| format!("line {line}: importing `{path}`"))?;
            let Some(module) = module else {
                for import in &imported {
                    verify_imports_no_module(import, resolver, dimension)?;
                }
                return Err(user_error!("line {line}: no module `{path}`").fix(
                    "name a module by its package, then its folders and its file: `package::folder::file`",
                ));
            };
            let index = self.add_module(path, &module, dimension, importers)?;
            for import in imported {
                let module = &self.modules.added_modules[index];
                let Some(item) = module.items.get(&import.item).copied() else {
                    verify_imports_no_module(import, resolver, dimension)?;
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
        dimension: Option<Dimension>,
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
            .resolve_imports(&imports, &*module.imports, dimension, importers)
            .with_context(|| format!("importing into `{path}`"));
        importers.pop();
        let identity = ModuleIdentity {
            path: path.clone(),
            wgsl: module.wgsl.clone(),
            dimension,
            imported: imported?,
        };
        if let Some(&index) = self.modules.added.get(&identity) {
            return Ok(index);
        }
        let (stubs, bound_by_stubs) = stubs_of(&self.composed, &identity.imported, HashMap::new())?;
        let what = format!("the module `{path}`");
        // After its body, so it keeps its own line numbers.
        let aliases = (dimension.map(family_aliases_wgsl).transpose()?).unwrap_or_default();
        let parsed_source = format!("{body}\n{aliases}{stubs}");
        let (parsed, _) = parse_validated_wgsl(&parsed_source, &what)?;
        verify_declares_no_interface(&parsed, &what, &HashMap::new())?;
        let bound: HashMap<String, Item> = (identity.imported.iter().cloned())
            .chain(bound_by_stubs)
            .collect();
        let prefix = format!("m{}_", self.modules.added_modules.len());
        let items = copy_items(&parsed, &mut self.composed, &bound, &prefix)?;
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
    dimension: Option<Dimension>,
) -> Result<()> {
    let as_module = import.module.joined(&import.item);
    if resolver.resolve(&as_module, dimension)?.is_some() {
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
