# HACK(Compiler) The only way we have to add a cmake define to assimp's build.
#
# `asset-importer-sys` hardcodes its cmake defines and exposes no escape hatch for extra
# ones, but the `cmake` crate does honour a CMAKE_TOOLCHAIN_FILE from the environment, and
# a toolchain file is processed before the project - early enough to seed the cache. So
# `src/.cargo/config.toml` points CMAKE_TOOLCHAIN_FILE here.
#
# Draco is `KHR_draco_mesh_compression`, the mesh compression used by most "optimize for
# web" glTF pipelines. assimp defaults it OFF, so without this a dozen perfectly ordinary
# glTF files fail to import.
#
# TODO(Compiler) Delete this once `asset-importer-sys` grows a `draco` cargo feature. That
# is where it belongs; https://github.com/Latias94/asset-importer is the place to propose it.
#
# `ASSIMP_BUILD_DRACO_STATIC` is not an optional extra: outside MSVC/WIN32, assimp names
# the draco target `draco_shared` unless it is set, and draco only defines that target when
# `BUILD_SHARED_LIBS` is ON - which `asset-importer-sys` forces OFF. Without it, cmake
# configure fails on Linux/macOS with "Can not find target to add properties to:
# draco_shared". With it, the target is `draco_static`, whose output is `libdraco.a` - what
# `compiler`'s `build.rs` links.
#
# Caveat: CMAKE_TOOLCHAIN_FILE is not scoped to one crate, so this applies to every
# cmake-crate build script in the workspace. Only `asset-importer-sys` uses one today.
#
# See `153-Assimp Build.md`.

set(ASSIMP_BUILD_DRACO ON CACHE BOOL "" FORCE)
set(ASSIMP_BUILD_DRACO_STATIC ON CACHE BOOL "" FORCE)
