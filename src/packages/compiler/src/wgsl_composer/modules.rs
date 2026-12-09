//! Modules a part imports from, each added once per shader. The composer knows no library: a
//! [`ModuleResolver`] its caller hands it says what a module path names.

use super::copy::{Item, copy_items};
use super::imports::{Import, ModulePath, imported_modules, read_imports};
use super::mix::{MIX_SPACE_FUNCTION, is_mix_module, mix_module_wgsl};
use super::stubs::stubs_of;
use super::{WgslComposer, aliases_wgsl, verify_declares_no_interface};
use crate::builtin_modules::{BUILTIN_PACKAGE, builtin_module, builtin_module_names, is_builtin};
use crate::parse_wgsl::parse_validated_wgsl;
use naga::front::wgsl::parse_str;
use slots::{CodeEncoding, Dimension, ParameterEncodings, SlotId};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use utils::{Error, OptionExt, Result, ResultExt, user_error};

/// Says what module a path names, as whoever holds a part or a module sees it: a library its
/// packages, a project its copies.
pub trait ModuleResolver {
    /// The module `path` names, for code bound as `bindings` says: a module may differ from one
    /// dimension to the other (`coollab::dimension`) - a user error for such a module imported
    /// by code of no dimension ([`module_file_read_by`]). `None` when `path` names no module.
    fn resolve(
        &self,
        path: &ModulePath,
        bindings: &GenericBindings,
    ) -> Result<Option<ResolvedModule<'_>>>;
}

/// What code is composed for: the dimension it is placed in, `None` for code of no dimension,
/// the encoding each of its generic parameters is bound to, and the encoding it computes its value
/// in. Code names the ValueType families and its parameters as WGSL types (`aliases_wgsl`), a
/// module written per dimension is read in the file of its dimension
/// ([`module_file_dimension`]), and `coollab::mix` is written for the encoding it computes
/// (`mix.rs`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct GenericBindings {
    pub dimension: Option<Dimension>,
    pub parameters: ParameterEncodings,
    /// `None` for code computing no single value of one encoding: a particle rule whose outputs
    /// write several (`ParticleRuleSource::environment`).
    pub computes: Option<CodeEncoding>,
    /// The id of the input - a `ColorSpace` Enum - naming the space `computes` is in, which
    /// `coollab::mix` calls as `mix_space`: `Some` exactly when `computes` is a colour in a space
    /// known only at runtime.
    pub computes_in_space_of: Option<SlotId>,
}

impl GenericBindings {
    pub fn of_dimension(dimension: Option<Dimension>) -> Self {
        Self {
            dimension,
            ..Self::default()
        }
    }
}

/// The dimension a file of a module written once per dimension - a folder of files - is written
/// for, told by its name without the extension, `2d` or `3d`; `None` for a module of one file.
/// See `317-Dimension Generic.md`.
pub fn module_file_dimension(file_stem: &str) -> Option<Dimension> {
    match file_stem {
        "2d" => Some(Dimension::Two),
        "3d" => Some(Dimension::Three),
        _ => None,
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

/// The module `path` names for code bound as `bindings`: the compiler's own for a path of the
/// package `builtin` (`crate::builtin_modules`), which no resolver can shadow, the one the
/// composer writes for `coollab::mix` ([`mix_module_wgsl`]), else the one `resolver` resolves.
fn resolve_module<'a>(
    resolver: &'a dyn ModuleResolver,
    path: &ModulePath,
    bindings: &GenericBindings,
) -> Result<Option<ResolvedModule<'a>>> {
    if is_builtin(path) {
        return Ok(builtin_module(path).map(|wgsl| ResolvedModule {
            wgsl: Arc::from(wgsl),
            imports: Box::new(NoModules),
        }));
    }
    if is_mix_module(path) {
        return Ok(Some(ResolvedModule {
            wgsl: Arc::from(mix_module_wgsl(bindings.computes.as_ref())?),
            imports: Box::new(NoModules),
        }));
    }
    resolver.resolve(path, bindings)
}

/// The file of the module `path` that code bound as `bindings` reads, among its `files`, each
/// with the dimension it is written for - `None` for a module of one file. A user error for a
/// module of one file beside the files of one written per dimension, two modules of one path, and
/// for one written per dimension imported by code of no dimension. `None` when it has no file.
pub fn module_file_read_by<T>(
    path: &ModulePath,
    files: impl IntoIterator<Item = (Option<Dimension>, T)>,
    bindings: &GenericBindings,
) -> Result<Option<T>> {
    let files: Vec<(Option<Dimension>, T)> = files.into_iter().collect();
    let is_of_one_file = files.iter().any(|(written_for, _)| written_for.is_none());
    let is_per_dimension = (files.iter()).any(|(written_for, _)| written_for.is_some());
    if is_of_one_file && is_per_dimension {
        return Err(user_error!(
            "two modules are `{path}`: a file, and a folder of one file per dimension"
        )
        .fix("rename one of them"));
    }
    let read = if is_per_dimension {
        let dimension = bindings.dimension.ok_or_else(|| {
            user_error!("`{path}`, written once per dimension, is imported by code of no dimension")
                .fix("import it from code naming a ValueType without its dimension, which a placement binds to one")
        })?;
        Some(dimension)
    } else {
        None
    };
    Ok((files.into_iter())
        .find(|(written_for, _)| *written_for == read)
        .map(|(_, file)| file))
}

/// The bindings the module `path` is added with, imported by code bound as `importer`: none for a
/// builtin module, written for no dimension and no encoding, so a shader holds it once whatever
/// imports it: `builtin::footprint`'s variable is the one an entry point sets.
fn module_bindings<'a>(
    path: &ModulePath,
    importer: &'a GenericBindings,
) -> Cow<'a, GenericBindings> {
    if is_builtin(path) {
        Cow::Owned(GenericBindings::default())
    } else {
        Cow::Borrowed(importer)
    }
}

/// Resolves no path: for a part that imports nothing.
pub(super) struct NoModules;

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
    pub fn with_parameters(self, parameters: ParameterEncodings) -> Self {
        Self {
            bindings: GenericBindings {
                parameters,
                ..self.bindings
            },
            ..self
        }
    }

    /// It, its code computing its value in `encoding`, which `coollab::mix` mixes in: in the space
    /// the input `space_of` names where known only at runtime.
    pub fn computing(self, encoding: impl Into<CodeEncoding>, space_of: Option<&SlotId>) -> Self {
        Self {
            bindings: GenericBindings {
                computes: Some(encoding.into()),
                computes_in_space_of: space_of.cloned(),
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
        let Some(module) = resolve_module(resolver, &path, bindings)? else {
            // Composing it errs on the module it names nothing.
            continue;
        };
        if hashed.insert((path_text, utils::session_hash(&module.wgsl))) {
            hash_with_imports(
                module.imports.as_ref(),
                &module.wgsl,
                bindings,
                hasher,
                hashed,
            )?;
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
pub struct StaticModules(pub &'static [(&'static str, Option<Dimension>, &'static str)]);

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
            .map(|(_, written_for, wgsl)| (*written_for, *wgsl));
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
/// generic parameter, two, each naming the families and the parameters as they bind them. What
/// its imports resolve to tells apart two copies of one text importing two versions of another
/// module, as a project may hold (`310-Module Imports.md`).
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

impl Modules {
    /// The item `item` of `builtin::<module>`, once added to the shader.
    pub(super) fn builtin_item(&self, module: &str, item: &str) -> Result<Item> {
        let path = builtin_module_path(module)?;
        let added = (self.added.iter())
            .find(|(identity, _)| identity.path == path)
            .map(|(_, &index)| &self.added_modules[index])
            .with_internal_context(|| {
                format!("`{path}` is not in the shader: nothing imports it, nor added it")
            })?;
        (added.items.get(item).copied())
            .with_internal_context(|| format!("`{path}` declares no `{item}`"))
    }
}

/// The path of `builtin::<module>`.
fn builtin_module_path(module: &str) -> Result<ModulePath> {
    ModulePath::new(vec![BUILTIN_PACKAGE.to_owned(), module.to_owned()])
}

impl WgslComposer {
    /// Adds `builtin::<module>` to the shader, once per shader, so its entry point names its items
    /// ([`super::WrittenNames::builtin_item`]) where no code imports them.
    pub(crate) fn add_builtin_module(&mut self, module: &str) -> Result<()> {
        let path = builtin_module_path(module)?;
        let bindings = GenericBindings::default();
        let resolved = (resolve_module(&NoModules, &path, &bindings)?)
            .with_internal_context(|| format!("no module `{path}`"))?;
        self.add_module(&path, &resolved, &bindings, None, &mut Vec::new())?;
        Ok(())
    }

    /// The item each of `imports` names, under the name it is imported as, each module added once
    /// per `bindings`, the importing code's. `importers` holds the modules whose imports are
    /// being resolved, the last one importing these.
    pub(super) fn resolve_imports(
        &mut self,
        imports: &[Import],
        resolver: &dyn ModuleResolver,
        bindings: &GenericBindings,
        mix_space: Option<Item>,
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
            let module_bindings = module_bindings(path, bindings);
            let imported: Vec<&Import> = (imports.iter())
                .filter(|import| import.module == *path)
                .collect();
            let line = imported.first().map_or(0, |import| import.line);
            let module = resolve_module(resolver, path, &module_bindings)
                .with_context(|| format!("line {line}: importing `{path}`"))?;
            let Some(module) = module else {
                for import in &imported {
                    verify_imports_no_module(import, resolver, &module_bindings)?;
                }
                let fix = if is_builtin(path) {
                    let modules: Vec<String> = (builtin_module_names())
                        .map(|module| format!("`{BUILTIN_PACKAGE}::{module}`"))
                        .collect();
                    format!(
                        "import from one of the modules `{BUILTIN_PACKAGE}` holds: {}",
                        modules.join(", ")
                    )
                } else {
                    "name a module by its package, then its folders and its file: `package::folder::file`".to_owned()
                };
                return Err(user_error!("line {line}: no module `{path}`").fix(fix));
            };
            let index = self.add_module(path, &module, &module_bindings, mix_space, importers)?;
            for import in imported {
                let module = &self.modules.added_modules[index];
                let Some(item) = module.items.get(&import.item).copied() else {
                    verify_imports_no_module(import, resolver, &module_bindings)?;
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
        mix_space: Option<Item>,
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
            .resolve_imports(&imports, &*module.imports, bindings, mix_space, importers)
            .with_context(|| format!("importing into `{path}`"))
            .map(|mut imported| {
                // `coollab::mix` calls the space it mixes in, known only at runtime.
                if let Some(space) = mix_space.filter(|_| is_mix_module(path)) {
                    imported.push((MIX_SPACE_FUNCTION.to_owned(), space));
                }
                imported
            });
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
    bindings: &GenericBindings,
) -> Result<()> {
    let as_module = import.module.joined(&import.item);
    if resolve_module(resolver, &as_module, bindings)?.is_some() {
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
