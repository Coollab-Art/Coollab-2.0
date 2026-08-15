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
# Caveat: CMAKE_TOOLCHAIN_FILE is not scoped to one crate, so this applies to every
# cmake-crate build script in the workspace. Only `asset-importer-sys` uses one today.
#
# See `153-Assimp Build.md`.

set(ASSIMP_BUILD_DRACO ON CACHE BOOL "" FORCE)
