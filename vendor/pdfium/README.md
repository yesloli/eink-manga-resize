# vendored PDFium (node 11)

- File: `pdfium.dll` (7,381,504 bytes)
- sha256: `69f1e860f6742fbaafcc4db80e785eec9a4ee0da36ea6d1dc0867ea0f18baea6`
- Version: PDFium **156.0.8076.0** (`{"major":156,"minor":0,"build":8076,"patch":0}`), origin `pdfium-binaries`
- Source: copied unmodified from the installed `pypdfium2_raw` wheel (pypdfium2 **5.14.0**, Python 3.14.7 site-packages)
  which bundles the official `pdfium-binaries` build for Windows x64.
- License: PDFium is **BSD-3-Clause** (Copyright 2014 The PDFium Authors); the build also includes third-party components
  (FreeType, ICU, libjpeg-turbo, libpng, lcms, zlib, …). Full texts are in `licenses/` (copied from the wheel's
  `BUILD_LICENSES` directory).
- Rust binding: `pdfium-render = "=0.9.7"` (MIT OR Apache-2.0) with API feature `pdfium_7881`
  (highest available feature <= the DLL's build 8076) + `image_025` + `thread_safe`.
- Probe/load order at runtime (`mrz-core/src/env_tools.rs::find_pdfium_in`): explicit argument →
  `MRZ_PDFIUM_PATH` → EXE dir (`pdfium.dll`, `lib/`, `resources/`) → dev-vendored path (this directory; compile-time
  repo path only) → each `PATH` entry.
- Packaging (node 34): ship `pdfium.dll` next to the final EXE (or in `resources/`) and include `licenses/` in the
  distribution; do not rely on the dev-vendored compile-time path. Updating PDFium requires: replacing the DLL +
  `licenses/`, updating this README/version, re-running the node 11 oracle baseline, and checking the `pdfium_*`
  feature flag in `Cargo.toml` (must be <= the new build number).
- The DLL is committed with Git LFS-free binary attributes (`*.dll binary` in `.gitattributes`).
