# Security Policy

## Supported Versions
Security fixes are prioritized for the latest maintained revision on the active development and release branches (`develop` and `main`). Support for older commits, experimental branches, or historical snapshots is not guaranteed; update to the latest maintained revision unless maintainers explicitly announce otherwise.

| Version / Branch | Security support |
|---|---|
| Latest maintained revision (`main` / `develop`) | Security fixes prioritized |
| Older tags and historical snapshots | Not guaranteed |

Repository release notes, commit history, and advisories are the source of truth for current maintenance status.

## Reporting a Vulnerability
**Do not report security vulnerabilities through public issues, discussions, pull requests, or comments.**

Use GitHub **Private Vulnerability Reporting** for this repository (`Security` -> `Report a vulnerability`), if enabled, or open a private GitHub Security Advisory and request maintainer collaboration. If private GitHub reporting is unavailable, contact the maintainer privately via the e-mail address listed in [README.md](README.md) without transmitting exploit binaries or copyrighted ROM payloads over public channels.

Include, where safely possible:
- Vulnerability description, affected commit SHA, and affected crate or tool (`crates/rm64-assets`, `crates/rm64-core`, `crates/rm64-render`, `crates/rm64-platform-esp`, `crates/rm64-platform-std`, or `tools/*`).
- Target and build configuration (host `x86_64` / `aarch64` vs `xtensa-esp32s3-none-elf --release`, zero-ROM stub blob vs extracted `BlobHeader v4` archive).
- Reproduction steps or a minimal synthetic proof of concept (for example, a crafted synthetic `.rm64blob` header, MIO0 stream, `.inp` file, or save-sector payload).
- Expected trust boundary and actual impact (e.g., out-of-bounds slice read/write, integer overflow in asset offset calculation, host panic/memory corruption during ROM extraction, dual-core data race or MSPI bus deadlock on ESP32-S3, stack canary bypass, or `FlashSave` corruption).
- Relevant host backtraces or ESP32-S3 serial logs (`USB_SERIAL_JTAG` / `UART0`) with local machine paths and personal details redacted.
- Any known workaround or mitigation.

Allow maintainers a reasonable opportunity to investigate, validate on host and ESP32-S3 hardware, and publish a fix before public disclosure.

## Sensitive & Copyrighted Data: Never Publish
Never attach, upload, or commit:
- Copyrighted Nintendo 64 ROM files (`.z64`, `.n64`, `.v64`) or partial ROM slices.
- Extracted asset archives (`assets.bin`, `*.rm64blob`) or generated trigonometric LUTs containing ROM-derived data.
- Raw SPI NOR flash dumps containing user system partitions outside a minimal synthetic `savegame` test fixture.
- Personal credentials, tokens, or unredacted host environment dumps.

Always construct minimal **synthetic** binary inputs (synthetic `BlobHeader`, synthetic MIO0 compressed blocks, or synthetic 64-byte `SaveFile` sectors) when demonstrating parser or deserialization bugs.

## Security-Critical Areas
Reports are especially relevant to:
- **Host Asset & ROM Extraction Pipeline (`tools/asset-extract`, `tools/lut-extract`, `tools/inp-to-c`, `tools/trace-diff`):**
  - Bounds-checked parsing of user-supplied `.z64` / `.v64` / `.n64` ROM images, MIO0 decompression back-references and output size caps (`rom_textures.rs`), N64 `@sound ctl` / `@sound tbl` predictor tables and `.m64` sequence offsets (`rom_audio.rs`), C display-list / GeoLayout recursion depth guards (`mesh_compiler.rs`, `geo_compiler.rs`), and prevention of path traversal when resolving `#include` directives inside a reference source tree.
- **Zero-Copy Asset Deserialization (`crates/rm64-assets`):**
  - Strict validation of `BlobHeader` 8-byte magic (`"RM64BLOB"`), `SaveFile` 4-byte magic (`"RM64"`), version (`v1..=v4`), 4-byte alignment invariants, and section offset/size bounds prior to `bytemuck` zero-copy casting (`unsafe` is restricted strictly to `bytemuck` `Pod`/`Zeroable` derives and validated slice casts).
  - Checked integer arithmetic (`checked_mul`, `checked_add`) in `TextureAtlas`, vertex/index slicing, skeletal clip lookup, and `VADPCM` zone indexing so malformed or truncated blobs fail closed without out-of-bounds reads.
- **Memory-Safe Simulation & Math Core (`crates/rm64-math`, `crates/rm64-core`):**
  - Enforcement of `#![forbid(unsafe_code)]` and zero dynamic heap allocation (`ADR-012`), ensuring bounded fixed-capacity arenas (`ObjectPool`, `SpatialCollisionGrid`, `DrawList`, `AudioEngine` 16-channel `.m64` bytecode interpreter) cannot exhibit use-after-free, heap fragmentation, or unbounded recursion on malformed state or sequence bytecode.
- **Software Rasterizer & IRAM Kernels (`crates/rm64-render`):**
  - Span bounds verification (`inicio.saturating_add(tramo) <= TILE_WIDTH * TILE_HEIGHT`) prior to entering Xtensa `.rwtext` IRAM `loopnez` inline assembly kernels, POT texel shift/mask bounds (`w_log2`, `h_log2`), and `TmemCache` word-aligned copy bounds.
- **Dual-Core Bare-Metal Concurrency, Stack Safety & MSPI Flash Persistence (`crates/rm64-platform-esp`):**
  - Lock-free `Acquire` / `Release` memory ordering across `ProCpu` (Core 0) and `AppCpu` (Core 1) barriers (`FRAME_LISTO`, `BINS_LISTOS`, `NEXT_RASTER_TILE`, `TILE_READY_MASK`, `RASTER_HECHO`, `FRAME_HECHO`, `AUDIO_CMD_HEAD`/`AUDIO_CMD_TAIL`, `DualCoreFrameQueue`) ensuring `&SoftwareRenderer` is strictly immutable while shared and per-tile `TILE_COLORS` slots have a single writer, with hardware `Rwdt` (`8 s`) and safe `software_reset()` recovery on barrier timeouts.
  - Stack overflow protection via hardware-monitored `__stack_chk_guard` preservation and runtime `0xC0DE_BEEF` stack high-water mark monitoring on both cores.
  - MSPI bus coherency (`Cache_WriteBack_All()` from `.rwtext` IRAM before `esp-storage` NOR flash reads/erases/writes), atomic scratch-sector WAL backup prior to sector erase, and CRC-verified 4-slot wear-leveled `FlashSave` journaling in the `savegame` partition (`0x009000`, `28,672 B`).

This list is not exhaustive and does not imply that the ESP32-S3 NOMMU bare-metal runtime provides virtual-memory isolation against physical JTAG/USB flash access. Report observed defects and affected commit revisions.

## What to Expect
Maintainers will make reasonable efforts to acknowledge reports privately, reproduce and assess impact across host and ESP32-S3 targets, prepare and verify a fix against the test suite and golden traces, and publish an advisory and patched commit when appropriate. Response timelines depend on severity, hardware reproduction needs, upstream toolchain/HAL dependencies, and maintainer availability.

## Coordinated Disclosure
Please do not publicly disclose an unpatched vulnerability before coordinating with maintainers. Once a fix is landed, maintainers may publish a security advisory and release/changelog note detailing the affected revisions, root cause, and remediation steps.

## Scope and Good-Faith Research
This policy covers all crates and host tools in the `rm64-esp32` repository. Vulnerabilities in Espressif silicon/ROM, `esp-hal`, `esp-storage`, `bytemuck`, `libm`, `minifb`, or the Rust / Espressif Xtensa compiler toolchain should be reported upstream to their respective maintainers; privately share any `rm64-esp32`-specific impact with this project's maintainers.

All hardware testing must be non-destructive and restricted to boards and files you own or are explicitly authorized to test.
