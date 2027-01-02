# Contributing to RM64 (`rm64-esp32`)

Thank you for considering a contribution. **RM64 (`rm64-esp32`)** is a ground-up, clean-room `no_std` Rust engine that recreates *Super Mario 64* on the **ESP32-S3-N16R8** (`Xtensa LX7` dual-core @ 240 MHz, 512 KB internal SRAM, 8 MB Octal PSRAM, 16 MB SPI NOR flash), sustaining **30.0–30.3 FPS** (`TE`-locked; `24.6–27.9 FPS` in fill-heavy outdoor/water courses) on a 3.5" `320×480` IPS Capacitive Touch display (`Sitronix ST77922` 40 MHz Quad-SPI + `ST7123` Touch + `ES8311` 24 kHz stereo I2S audio) while compiling the exact same core and renderer natively on desktop (`x86_64` / `aarch64`) for `cargo test` and bit-exact golden-trace verification.

Contributions must preserve clean-room intellectual property boundaries, deterministic numerical fidelity, `#![forbid(unsafe_code)]` guarantees in the math and game core, zero heap allocation, and measured ESP32-S3 cycle and memory budgets.

Please read the [Code of Conduct](CODE_OF_CONDUCT.md). For security vulnerabilities, do not open a public issue; follow [SECURITY.md](SECURITY.md).

## 1. Ways to Contribute
You can report reproducible physics, rendering, audio, or hardware bugs; optimize `.rwtext` IRAM / Xtensa LX7 cycle hotspots with `CCOUNT` evidence; expand host integration and golden-trace tests; refine actor behaviors or camera edge cases against the C decompilation specification; add board display/input adapters; or improve engineering documentation.

## 2. Clean-Room & Intellectual Property Rules (Mandatory)
1. **Never commit, attach, or link copyrighted assets:** Do **not** include Nintendo 64 ROM images (`.z64`, `.n64`, `.v64`), extracted `.rm64blob` / `assets.bin` archives, ROM-extracted trigonometric LUT headers (`crates/rm64-math/generated/`), or copied files from the *Super Mario 64* C decompilation in any commit, pull request, test fixture, or issue comment.
2. **Extractor, never output:** This repository ships the pure-Rust build-time compiler (`tools/asset-extract` and `tools/lut-extract`), never its ROM-derived output.
3. **Zero-ROM CI compatibility:** Every pull request must compile and pass `cargo test` cleanly in **zero-ROM mode** (with `RM64_DECOMP` pointing to a clean `n64decomp/sm64` reference clone as configured in `.github/workflows/ci.yml`, and with **no** `.z64` ROM file present).

## 3. Workspace Architecture & Non-Negotiable Boundaries
RM64 is organized as a **6-crate workspace DAG** plus **4 host CLI tools**, enforced automatically in CI (`.github/workflows/ci.yml`):

```text
rm64-math          (no_std, #![forbid(unsafe_code)], depends ONLY on libm w/ force-soft-floats)
rm64-assets        (no_std, depends ONLY on bytemuck for validated zero-copy Pod casts)
   ├──► rm64-core        (no_std, #![forbid(unsafe_code)], zero alloc; NEVER depends on rm64-render)
   └──► rm64-render      (no_std, zero alloc; NEVER depends on rm64-core)
           ├──► rm64-platform-esp  (xtensa-esp32s3-none-elf, esp-hal 1.1.1, bare-metal dual-core)
           └──► rm64-platform-std  (std desktop & Raspberry Pi runner, benchmarks, golden tests)
```

Architectural invariants you must preserve:
- **No `unsafe` in math or simulation:** `crates/rm64-math` and `crates/rm64-core` carry `#![forbid(unsafe_code)]`. Do not remove, weaken, or work around this lint.
- **Strict DAG isolation:** `rm64-core` and `rm64-render` communicate solely through the shared plain-data vocabulary in `rm64-assets` (`DrawList`, `DrawCmd`, `Hud2DList`, `Vertex`, `AssetArchive`). Neither crate may depend on the other.
- **Zero runtime heap allocation (`ADR-012`):** None of the four core crates link `alloc`. All buffers (`ObjectPool`, `SpatialCollisionGrid`, `DrawList`, `SoftwareRenderer`, `TileBinning`, `AudioEngine`) are statically sized and allocation-free.
- **Deterministic `f32` & `s16` math (`ADR-014`, `ADR-020`):**
  - Use `s16` binary angles (`0x10000 = 360°`, `sins`/`coss` 4,096-entry LUTs and `atan2s` `0x401`-entry octant LUT) and `±80` quantized analog stick coordinates matching N64 hardware.
  - Never introduce `f64` arithmetic in `rm64-math` or `rm64-core`.
  - All square roots must go through `rm64_math::sqrtf` (`libm::sqrtf` with `force-soft-floats`), preserving the canonical conformance fingerprint `0x02be27d46f06d1dd` across `x86_64`, `aarch64`, and `xtensa-esp32s3-none-elf`.
  - Keep `codegen-units = 1` in `[profile.release]` so floating-point codegen and cycle measurements remain reproducible.
- **Host-testable logic first (`ADR-001`):** Pure logic (N64 wire button decoding, `ADC1` stick quantization, `TouchGamepad` mapping, `SaveSession` wear-leveling journal, `ConsolaN64` state machine) belongs in `rm64-core` or `rm64-render` with host unit tests — keep `rm64-platform-esp` as a thin hardware/DMA adapter.

## 4. Development Environment
Inspect `README.md`, `Cargo.toml`, `rust-toolchain.toml`, `.cargo/config.toml`, and `crates/rm64-platform-esp/.cargo/config.toml` for the supported setup:
- **Host Rust toolchain:** `rust-toolchain.toml` selects the `esp` channel (`rust-src`, `rustfmt`, `clippy`) when `espup` is installed locally; standard stable Rust (`+stable`, `edition = "2021"`) also compiles and tests all host crates, tools, `ver`, and zero-ROM CI gates.
- **ESP32-S3 Xtensa toolchain:** Espressif Rust `esp` toolchain pinned to **`1.95.0.0`** (`espup install --toolchain-version 1.95.0.0 --targets esp32s3`), required for `esp-hal 1.1.1` `.rwtext` `l32r` literal placement under `lto = "fat"`. Building `rm64_esp32` requires a pre-extracted `target/assets.bin` (`cargo run --release -p asset-extract` with `RM64_DECOMP` pointing to `../sm64`).
- **Flashing & Serial Monitor:** `espflash` (`--release` is mandatory on `ESP32-S3-N16R8` so `8 MB` Octal PSRAM initializes and `.rwtext` IRAM kernels meet the 30 FPS budget).

## 5. Coding Standards & Documentation Hygiene
- Follow existing module conventions, data-oriented struct layouts, and `#[repr(C)]` / `bytemuck::Pod` compile-time `size_of` assertions.
- Handle malformed inputs and capacity limits explicitly (saturating counters like `FrameStats::dropped` and `TileBinning::desbordados`, never panicking on untrusted asset bytes or full render pools).
- Avoid speculative abstractions, trait objects on hot paths, or unrelated formatting sweeps.
- Inside repository-tracked files (`README.md`, `CONTRIBUTING.md`, `SECURITY.md`, `CODE_OF_CONDUCT.md`, `docs/*.md`), always use **repository-relative paths** (e.g., `crates/rm64-core/src/lib.rs`) rather than host-specific machine paths or local filesystem URIs.

## 6. Performance, Memory Budgets & Golden-Trace Discipline
Changes touching `rm64-core`, `rm64-render`, or `rm64-platform-esp` must respect the physical budgets of the **ESP32-S3-N16R8**:

### Golden Traces (`tests/golden.rs`)
- All 8 deterministic replay traces (`idle`, `walk`, `jumps`, `edge`, `slide`, `wallkick`, `water`, `enemies`) must match `tests/traces/*.csv` bit-for-bit.
- Visual-only enhancements (such as `MarioState::visual_anim` skeletal locomotion interpolation or procedural torso tilt) must not mutate physics-gated `TraceFrame` state unless intentionally fixing a verified divergence against the N64 C reference.

### SRAM, IRAM, PSRAM & Flash Budgets
- `size_of::<ScreenTriangle>() == 40` bytes (`UVs` + packed 12-bit `tex_id` stay in the parallel `TriUv` array).
- `size_of::<SoftwareRenderer>() <= 132,000` bytes (`131,056 B`) in internal SRAM (`MAX_VISIBLE_TRIS = 1,650`, `BIN_CAPACITY = 1,152`, `DrawList::CAPACITY = 512`).
- Keep `.rwtext` IRAM usage compact (`<= 53 KB`) so Core 0 `.stack` in `dram_seg` retains ample headroom (`>= 6 KB` free above measured high-water mark, leaving `__stack_chk_guard` intact).
- Never call `esp-storage` NOR flash operations while dirty Octal PSRAM lines reside in DCache without invoking `Cache_WriteBack_All()` from `.rwtext` IRAM (`crates/rm64-platform-esp/src/save_flash.rs`).
- On `rm64-render` / `rm64-platform-esp` performance PRs, report measured **cycles (`CCOUNT`)** and **active frame time (`ms`)** — never extrapolate x86 host wall-clock timings to Xtensa LX7 silicon.

## 7. Tests and Quality Checks
Run all verification gates applicable to your change before opening a pull request:

```bash
# 1. Formatting check across the workspace
cargo fmt --all --check

# 2. Dependency DAG & libm force-soft-floats verification
cargo tree -p rm64-math -e normal,build
cargo tree -p rm64-core -e normal,build
cargo tree -p rm64-render -e normal,build

# 3. Host Clippy (zero warnings across all targets)
cargo clippy --all-targets -- -D warnings

# 4. Full host unit, golden-trace, 120-Star, render, and persistence test suite
cargo test

# 5. Xtensa ESP32-S3 bare-metal Clippy & release firmware build
#    (after sourcing ~/export-esp.sh or ~/export-esp.ps1 with esp 1.95.0.0)
cd crates/rm64-platform-esp
cargo clippy --release --lib --bins -- -D warnings
cargo build --release --bins
```

When an extracted `assets.bin` is present locally, also validate world and draw budgets:

```bash
cargo run --release -p rm64-platform-std --bin medir-dibujo
cargo run --release -p rm64-platform-std --bin medir-mundo
```

In your pull request description, list the exact commands executed and report each check honestly as `Passed`, `Failed`, `Blocked by environment` (e.g., no physical ESP32-S3 board attached), or `Not run`. Never claim hardware measurements or tests passed if they were not actually executed.

## 8. Pull Request Process
1. Branch from `develop` (or the repository's active base branch).
2. Implement the smallest complete change that solves the problem cleanly.
3. Add or update unit/integration tests and update documentation in place.
4. Audit `git status` and `git diff` to ensure zero ROM/blob artifacts, local paths, or unrelated edits are included.
5. Open a pull request describing the root cause or motivation, architectural impact, SRAM/IRAM/PSRAM/Flash delta, and verification results.

## 9. Commit Messages
Use concise **English Conventional Commits**:

```text
type(scope): concise imperative summary
```

Examples:
- `perf(render): reject subpixel and tile-seam slivers before triangle setup`
- `fix(core): animate N64 Mario locomotion without mutating golden trace clock`
- `feat(platform-esp): stream 24 kHz stereo VADPCM audio over ES8311 I2S0`
- `docs(readme): document dual-core pipeline, pinouts, and memory map`

Do not add fabricated co-author trailers for people or tools that did not author the commit.

## 10. Breaking Changes
Do not silently break `BlobHeader` binary compatibility (`v1..=v4`), `FlashSave` 64-byte `SaveFile` / journal sector format (`0x009000`), `partitions.csv`, or `.inp` / `.csv` golden-trace schemas. Document any required version bump, fallback path, or re-extraction step clearly in the PR and in `README.md`.

## 11. Questions
Open a GitHub Discussion (if enabled) or a focused GitHub Issue with your host OS, Rust/`esp` toolchain versions, board variant (`LCDwiki ES3C35P` vs discrete `ESP32-S3-N16R8`), and serial log output. For security issues, follow [SECURITY.md](SECURITY.md).
