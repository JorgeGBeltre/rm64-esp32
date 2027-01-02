# RM64 — Bare-Metal 3D Game Engine in `no_std` Rust for ESP32-S3

[![Toolchain](https://img.shields.io/badge/Rust-Xtensa%20(esp%201.95.0.0)-orange?logo=rust)](https://github.com/esp-rs/rust)
[![Target Platform](https://img.shields.io/badge/Platform-ESP32--S3--N16R8%20%2F%20ES3C35P-blue?logo=espressif)](https://www.espressif.com/en/products/socs/esp32-s3)
[![esp-hal](https://img.shields.io/badge/esp--hal-1.1.1%20(no__std)-blue?logo=espressif)](https://github.com/esp-rs/esp-hal)
[![Performance](https://img.shields.io/badge/Hardware%20FPS-24.6--30.3%20FPS%20TE--Locked%20(240%20MHz%20Dual--Core)-brightgreen)](#22-measured-esp32-s3-frame-telemetry--cycle-breakdown)
[![CI / Tests](https://img.shields.io/badge/Tests-1%2C069%20Passing%20%7C%208%2F8%20Golden%20Traces-brightgreen)](#44-running-on-desktop--executing-the-test-suite)
[![License](https://img.shields.io/badge/License-MIT-yellow)](LICENSE)
[![Donate](https://img.shields.io/badge/Donate-PayPal-00457C?logo=paypal)](https://www.paypal.com/donate/?hosted_button_id=2VLA8BWT967LU)

---

**RM64 (`rm64-esp32`)** is a bare-metal, clean-room 3D platforming engine written from scratch in **`no_std` Rust** that recreates the *Super Mario 64* campaign (Peach's Castle, all 15 main courses, 9 secret stages, 3 Bowser battles, and 120 obtainable Power Stars) on an **ESP32-S3-N16R8** microcontroller (`Xtensa LX7` dual-core @ `240 MHz`, `512 KB` internal SRAM, `8 MB` Octal PSRAM, `16 MB` SPI NOR Flash) **without a GPU, without FreeRTOS, and without dynamic heap allocation**.

The entire math library (`rm64-math`) and game simulation core (`rm64-core`) enforce **`#![forbid(unsafe_code)]`** and compile identically across **`xtensa-esp32s3-none-elf`**, **`x86_64`**, and **`aarch64`**. On physical **LCDwiki `ES3C35P`** hardware (`3.5"` `320×480` IPS panel over `40 MHz` Quad-SPI GDMA + `ST7123` capacitive multi-touch + `ES8311` `24 kHz` stereo I2S audio), an overlapped dual-core sort-middle software rasterizer executing from `.rwtext` IRAM sustains **30.0–30.3 FPS (`33.33 ms` exact N64 30.00 Hz timestep phase-locked to the panel's 60 Hz `TE` VBLANK pulse)** across menus, Peach's Castle, *Lethal Lava Land*, *Snowman's Land*, *Secret Aquarium*, *Vanish Cap Under the Moat*, and attract demos (**`27.9 FPS`** in *Bob-omb Battlefield*, **`26.9–27.3 FPS`** in *Wet-Dry World*, and **`24.6–26.4 FPS`** in fill-heavy *Jolly Roger Bay* shore and underwater scenes), while locking Mario kinematics against regressions via **8 deterministic golden traces**.

<p align="center">
  <img src="docs/images/hardware_es3c35p.jpg" alt="RM64 running Peach's Castle Grounds live at 30.0 FPS on physical LCDwiki ES3C35P (ESP32-S3-N16R8) hardware with speaker attached" width="760">
  <br>
  <em>Physical <b>LCDwiki ES3C35P (ESP32-S3-N16R8)</b> board running RM64 bare-metal over 40 MHz Quad-SPI GDMA with live capacitive multi-touch and 24 kHz stereo ES8311 I2S audio.</em>
</p>

| Live Hardware — 3D Elastic Goddard Mario Head (`30.2 FPS`) | Live Hardware — Bob-omb Battlefield, Course 1 (`27.9 FPS`) |
| :---: | :---: |
| <img src="docs/images/hardware_es3c35p_goddard.jpg" alt="Physical LCDwiki ES3C35P board displaying the interactive 808-vertex 3D Elastic Goddard Mario Head, SUPER MARIO 64 tiled backdrop, PRESS START text, and 3D Glove Cursor" width="420"> | <img src="docs/images/hardware_es3c35p_bob.jpg" alt="Physical LCDwiki ES3C35P board running Bob-omb Battlefield with Mario, stone mound, cannon, opaque pink Bob-omb Buddies, single-row RGBA16 HUD, and Lakitu badge" width="420"> |

### Direct Engine Framebuffer Captures (`240×160` Sort-Middle Software Rasterizer -> `480×320` 2× Output)

| 3D Splash Logo (`19.8–27.0 ms` active) | 3D Elastic Goddard Head (`23.8–25.1 ms` active) |
| :---: | :---: |
| <img src="docs/images/splash_logo_3d.png" alt="3D Super Mario 64 Splash Logo rendered by rm64-render" width="420"> | <img src="docs/images/title_goddard_3d.png" alt="808-vertex 19-joint elastic Goddard 3D Mario Head with SUPER MARIO 64 dark-navy tiled backdrop and 3D glove cursor" width="420"> |
| **3D File Select Room (`22.4 ms` active)** | **Peach's Castle Grounds (`33.9 ms` avg active)** |
| <img src="docs/images/file_select_3d.png" alt="3D File Select Room with MARIO A-D stone buttons, 3D wooden action buttons, and 3D glove cursor" width="420"> | <img src="docs/images/castle_grounds.png" alt="Mario running in Peach's Castle Grounds with 3D drop shadow, single-row RGBA16 HUD, and Lakitu cameraman badge" width="420"> |
| **Peach's Castle Main Lobby (Sun Carpet & Star Doors)** | **Bob-omb Battlefield — Course 1 (`33.1 ms` avg active)** |
| <img src="docs/images/castle_inside_lobby.png" alt="Peach's Castle Main Lobby with Sun carpet, red staircase, Big Star Door, side Star Doors, and RGBA16 SM64 HUD" width="420"> | <img src="docs/images/bob_omb_battlefield.png" alt="Mario mid-stride on the stone mound in Bob-omb Battlefield with pink Bob-omb Buddy, floating island, mountain, single-row RGBA16 HUD, and Lakitu badge" width="420"> |
| **Jolly Roger Bay — Surface Swim & `POWER` Meter** | **Jolly Roger Bay — 3D Underwater Chests & `POWER` Dial** |
| <img src="docs/images/jolly_roger_bay_shore.png" alt="Mario swimming across translucent Jolly Roger Bay water with animated POWER medallion, 3D specular bubbles, and seafloor shadow" width="420"> | <img src="docs/images/jolly_roger_bay_underwater.png" alt="Mario swimming underwater in front of the 4 articulated 3D wooden treasure chests with 8-wedge POWER dial, specular bubbles, and Lakitu badge" width="420"> |
| **The Princess's Secret Slide (`ACT_BUTT_SLIDE` & `TIME` HUD)** | **Bowser in the Dark World — 109-Bone 3D Bowser Arena** |
| <img src="docs/images/princess_secret_slide.png" alt="Mario sliding seated down The Princess's Secret Slide checkered ramp with live TIME stopwatch HUD and Lakitu badge" width="420"> | <img src="docs/images/bowser_1_arena.png" alt="Mario facing the 109-bone 3D Bowser on the octagonal Bowser 1 stone arena with perimeter mine, BossFight camera, and RGBA16 HUD" width="420"> |

---

## Table of Contents

- [1. Target Hardware & Pinout Mapping](#1-target-hardware--pinout-mapping)
  - [1.1 Hardware Specifications](#11-hardware-specifications)
  - [1.2 Integrated Target Board: LCDwiki `ES3C35P` (Verified on Silicon)](#12-integrated-target-board-lcdwiki-es3c35p-verified-on-silicon)
  - [1.3 Discrete Reference Wiring: `ESP32-S3-WROOM-1U-N16R8` + `ST7796S` i8080](#13-discrete-reference-wiring-esp32-s3-wroom-1u-n16r8--st7796s-i8080)
- [2. Status — Running on Hardware](#2-status--running-on-hardware)
  - [2.1 Verified Subsystem Capabilities](#21-verified-subsystem-capabilities)
  - [2.2 Measured ESP32-S3 Frame Telemetry & Cycle Breakdown](#22-measured-esp32-s3-frame-telemetry--cycle-breakdown)
  - [2.3 Live Boot & Runtime Serial Output](#23-live-boot--runtime-serial-output)
- [3. Architecture by Subsystem](#3-architecture-by-subsystem)
  - [3.1 Bare-Metal Boot Sequence](#31-bare-metal-boot-sequence)
  - [3.2 Workspace Topology & 6-Crate Dependency DAG](#32-workspace-topology--6-crate-dependency-dag)
  - [3.3 Hybrid Memory Architecture: Internal SRAM, `.rwtext` IRAM & Octal PSRAM](#33-hybrid-memory-architecture-internal-sram-rwtext-iram--octal-psram)
  - [3.4 Overlapped Lock-Free Dual-Core Frame Pipeline](#34-overlapped-lock-free-dual-core-frame-pipeline)
  - [3.5 Sort-Middle Software Tile Rasterizer (`rm64-render`)](#35-sort-middle-software-tile-rasterizer-rm64-render)
  - [3.6 Deterministic Core Game Engine (`rm64-core` & `rm64-math`)](#36-deterministic-core-game-engine-rm64-core--rm64-math)
  - [3.7 N64 Order-2 `VADPCM` & 16-Channel `.m64` Audio Engine](#37-n64-order-2-vadpcm--16-channel-m64-audio-engine)
  - [3.8 Zero-Copy XIP `BlobHeader v4` Asset Pipeline (`rm64-assets` & `asset-extract`)](#38-zero-copy-xip-blobheader-v4-asset-pipeline-rm64-assets--asset-extract)
  - [3.9 Multi-Modal Input & Wear-Leveled 4-Slot `FlashSave`](#39-multi-modal-input--wear-leveled-4-slot-flashsave)
  - [3.10 Deterministic Replay Engine & Golden-Trace Pipeline](#310-deterministic-replay-engine--golden-trace-pipeline)
- [4. Build, Asset Extraction & Flash Guide](#4-build-asset-extraction--flash-guide)
  - [4.1 Host & Xtensa Prerequisites](#41-host--xtensa-prerequisites)
  - [4.2 Reference Decompilation & Optional US `.z64` ROM Setup](#42-reference-decompilation--optional-us-z64-rom-setup)
  - [4.3 Extracting LUTs & Building `target/assets.bin`](#43-extracting-luts--building-targetassetsbin)
  - [4.4 Running on Desktop & Executing the Test Suite](#44-running-on-desktop--executing-the-test-suite)
  - [4.5 Building, Flashing & Playing on ESP32-S3](#45-building-flashing--playing-on-esp32-s3)
  - [4.6 Cross-Compiling for Raspberry Pi Zero 2 W (`aarch64`)](#46-cross-compiling-for-raspberry-pi-zero-2-w-aarch64)
  - [4.7 Cargo Profiles, Feature Flags & Compiler Guarantees](#47-cargo-profiles-feature-flags--compiler-guarantees)
- [5. Complete Binary, Tool & Benchmark Reference](#5-complete-binary-tool--benchmark-reference)
  - [5.1 ESP32-S3 Bare-Metal Binaries (`crates/rm64-platform-esp`)](#51-esp32-s3-bare-metal-binaries-cratesrm64-platform-esp)
  - [5.2 Desktop & Raspberry Pi Binaries (`crates/rm64-platform-std`)](#52-desktop--raspberry-pi-binaries-cratesrm64-platform-std)
  - [5.3 Build-Time & Differential CLI Tools (`tools/*`)](#53-build-time--differential-cli-tools-tools)
- [6. Repository Structure](#6-repository-structure)
- [7. Memory Map & Flash Partition Table](#7-memory-map--flash-partition-table)
  - [7.1 16 MB SPI NOR Flash Partition Table (`partitions.csv`)](#71-16-mb-spi-nor-flash-partition-table-partitionscsv)
  - [7.2 ESP32-S3 Physical & Virtual Memory Map](#72-esp32-s3-physical--virtual-memory-map)
- [8. Hardware Optimization & Silicon Engineering Notes](#8-hardware-optimization--silicon-engineering-notes)
  - [8.1 Measured Optimization Progression on ESP32-S3 Silicon](#81-measured-optimization-progression-on-esp32-s3-silicon)
  - [8.2 Key ESP32-S3 & Xtensa LX7 Lessons Learned](#82-key-esp32-s3--xtensa-lx7-lessons-learned)
- [9. Architecture Decision Records (ADRs)](#9-architecture-decision-records-adrs)
- [10. Intellectual Property & Clean-Room Notice](#10-intellectual-property--clean-room-notice)
- [11. Community, Security & Governance](#11-community-security--governance)
- [License](#license)
- [Contact](#contact)
- [Support](#support)

---

## 1. Target Hardware & Pinout Mapping

### 1.1 Hardware Specifications

| Subsystem | Specification / IC | Architectural Role in RM64 |
| :--- | :--- | :--- |
| **Primary Verified Board** | **LCDwiki `ES3C35P`** (`ESP32-S3-N16R8`) | Integrated 3.5" `320×480` QSPI IPS display, capacitive multi-touch, audio codec, speaker PA, USB-C JTAG/Serial |
| **Discrete Reference Target** | **`ESP32-S3-WROOM-1U-N16R8`** | External `480×320` `ST7796S` 8-bit i8080 `LCD_CAM` display, `2× 74HC165` shift registers, `ADC1` stick, `MAX98357A` I2S |
| **SoC & Cores** | Dual-core **Xtensa LX7** @ `240 MHz` | **Core 0 (`ProCpu`)**: input, N64 physics, skeletons, `PreparaDibujo`, geometry projection, LPT tile stealing<br>**Core 1 (`AppCpu`)**: opaque bin radix sort, LPT tile stealing, `ST77922` QSPI GDMA streaming, `24 kHz` stereo `VADPCM` audio |
| **Internal SRAM (`512 KB`)** | `dram_seg` + `dram2_seg` + `.rwtext` IRAM | `SoftwareRenderer` (`131,056 B` = `128.0 KiB`), 12-tile `TILE_COLORS` (`76.8 KB`), dual `TileBuffer`s (`TILE_PRO`/`TILE_APP`), dual `4 KB` `TMEM` caches, `52.5 KB` `.rwtext` IRAM kernels, `25.6 KB` QSPI ping-pong DMA, `4.5 KB` (`4,608 B`) I2S DMA, Core 0/1 stacks, `64 KB` 8-way `DCache` (`64 B` line) |
| **External PSRAM (`8 MB`)** | Octal SPI DDR (`PsramConfig::default()`) | `7,840 / 8,192 KiB` static arena (`0x3CAD0000`): `2,304 KiB` RGB565 texture mirror (`1,010` defs), `2,783 KiB` 3D geometry & skyboxes, `2,283 KiB` `VADPCM` sample bank, `193 KiB` skeleton/animation bank (`178` skels / `433` clips; `anim_values` via Flash XIP), `Simulacion`, `ConsolaN64`, `AudioEngine` |
| **SPI NOR Flash (`16 MB`)** | Quad SPI XIP (`0x3C000000` DROM / `0x42000000` IROM) | `savegame` wear-leveled journal + WAL scratch sector (`0x009000`, `28 KB`) + `factory` firmware & zero-copy `BlobHeader v4` archive (`11.55 / 16.71 MB`, `69.11%`) |
| **Display Bus** | `ST77922` `40 MHz` Quad-SPI (`SPI2` + `DMA_CH0`) | `RAMWR 0x2C` / `RAMWRC 0x3C` 4-line QSPI transfers with zero-extra-RAM 2× upscale + 90° portrait rotation (`St7796sDma` i8080 also supported) |
| **Touch & Input** | `ST7123` (`I2C0 0x55`) + `USB_SERIAL_JTAG` / `UART0` | Single-burst 14-byte multi-touch poll (`30 Hz` active / `15 Hz` idle, 3-frame I2C error hold & button latching), floating `±80` virtual stick, live Goddard 3D face pinching, serial keyboard, or discrete `input::Mando` (`74HC165`/`ADC1`) translation |
| **Audio Subsystem** | `ES8311` (`I2C0 0x18`) + `SC8002B` PA + `I2S0` (`DMA_CH1`) | `24 kHz` 16-bit stereo Philips I2S circular GDMA (`3 × 1,536 B` descriptors) streaming 15-voice N64 order-2 `VADPCM` instruments, prioritized Mario/Peach voices + 4 simultaneous world SFX slots, and 16-channel `.m64` sequences |
| **HAL & Compiler** | `esp-hal 1.1.1`, `esp-storage 0.9`, Rust `esp 1.95.0.0` | Bare-metal `#![no_std]` `#![no_main]` with `build-std = ["core"]`, `lto = "fat"`, `opt-level = 3`, `codegen-units = 1` |

---

### 1.2 Integrated Target Board: LCDwiki `ES3C35P` (Verified on Silicon)

On `ESP32-S3-N16R8` modules, **GPIO 26 through GPIO 37** are permanently reserved internally for the 8-bit Octal PSRAM and SPI NOR Flash MSPI bus. The `ES3C35P` board routes all remaining peripherals as follows:

| Peripheral Block | Interface / Bus | ESP32-S3 GPIO Assignment | Electrical & Driver Notes |
| :--- | :--- | :--- | :--- |
| **ST77922 IPS LCD (`320×480`)** | `SPI2` Quad-SPI + `DMA_CH0` | `CS = GPIO10`, `CLK = GPIO12`, `D0..D3 = GPIO11, 13, 14, 9` | `40 MHz` QSPI (`0x02` 1-line command / `0x32` 4-line GRAM payload), `INVON (0x21)`, dual-gate 4-pixel column alignment, `RST` tied to `CHIP_PU` (`SWRESET 0x01` + `150 ms`) |
| **LCD Backlight & Tearing** | GPIO Output / Input | `BL = GPIO41` (active HIGH), `TE = GPIO42` | `BL` stays LOW until initial full-GRAM black clear completes; `TE` (`60 Hz` VBLANK) phase-locks the `30.00 Hz` (`8,000,000` c) pacer while QSPI half-tiles stream monotonically along portrait `yp = 0..479` |
| **Capacitive Touch (`ST7123`)** | `I2C0` (`0x55`, `400 kHz`) | `SDA = GPIO38`, `SCL = GPIO39`, `TP_RST = GPIO48` | `GPIO48` pulsed LOW (`10 ms`) -> HIGH prior to `I2C0` bus bring-up so `ST7123` releases `SDA` reliably on cold power-on |
| **Audio DAC (`ES8311`)** | `I2C0` (`0x18`) + `I2S0` (`DMA_CH1`) | `MCLK = GPIO17`, `BCLK = GPIO18`, `WS = GPIO21`, `DOUT = GPIO15` | `24 kHz` 16-bit stereo Philips I2S; `I2S0` MCLK/BCLK clocks start before `ES8311` register latching |
| **Speaker PA (`SC8002B`)** | GPIO Output | `PA_SHUTDOWN = GPIO1` (**active LOW**) | Held HIGH while DAC powers up, pulled LOW after `ES8311` locks to eliminate turn-on speaker pop |
| **Dual Serial Console** | `USB_SERIAL_JTAG` + `UART0` | Native USB-C (`USB_DEVICE`), `TX = GPIO43`, `RX = GPIO44` | Non-blocking CDC telemetry + live `Teclado` input; auto-disables USB wait if no host terminal drains the endpoint |

---

### 1.3 Discrete Reference Wiring: `ESP32-S3-WROOM-1U-N16R8` + `ST7796S` i8080

`crates/rm64-platform-esp` also provides display drivers (`display::St7796sDriver`, `display::St7796sDma`) and N64 wire-button / `ADC1` stick translation primitives (`input::Mando`, `input::ShiftRegisterState`, `input::map_adc_to_n64_stick`) for discrete breadboard/PCB builds (`rm64_esp32` polls `ES3C35P` I2C multi-touch + USB/UART serial by default):

| Peripheral Block | Pin Count | ESP32-S3 GPIO Assignment | Signal Details |
| :--- | :---: | :--- | :--- |
| **ST7796S Data Bus (i8080)** | 8 | `GPIO 4, 5, 6, 7, 15, 16, 17, 18` | Parallel 8-bit `D0..D7` driven by `LCD_CAM` + `GDMA` (`20 MHz` pixel clock) |
| **ST7796S Control & Sync** | 6 | `CS = 9`, `DC = 10`, `WR = 11`, `RST = 12`, `TE = 13`, `BL = 14` | `RD` tied HIGH to `3.3V`; `TE` synchronizes vertical blanking |
| **Cascaded `2× 74HC165`** | 3 | `CLK = GPIO21`, `QH = GPIO47`, `SH/LD = GPIO48` | Samples up to 16 N64 digital wire buttons into `rm64_core::mando_hw::N64WireButtons` |
| **2-Axis Analog Stick** | 2 | `X = GPIO1`, `Y = GPIO2` | 12-bit `ADC1` (`0..4095`) symmetrically quantized to N64 integer `-80..=80` |
| **External I2S DAC** | 3 | `BCLK = GPIO41`, `WS = GPIO42`, `DOUT = GPIO40` | Compatible with breakout `MAX98357A` Class-D I2S amplifiers |
| **Serial Debug (`UART0`)** | 2 | `TX = GPIO43`, `RX = GPIO44` | `921,600` baud telemetry and keyboard input |

---

## 2. Status — Running on Hardware

### 2.1 Verified Subsystem Capabilities

Every subsystem listed below is implemented in tree, covered by **`1,000+` automated host tests**, and verified running live on physical **`LCDwiki ES3C35P` (`ESP32-S3-N16R8`)** hardware:

- **Complete Console Lifecycle (`ConsolaN64`)**:
  - **3D SM64 Splash Logo (`93` frames)** with extruded 3D mesh, copyright plaque, and *"It's-a me, Mario!"* `VADPCM` voice clip.
  - **Interactive 3D Elastic Goddard Mario Head** (`808` vertices, `1,213` triangles, `19` spring-mass facial joints, `592` vertex weights) supporting live capacitive touch pinching/stretching of Mario's nose, ears, cheeks, chin, cap, and jaw (`REGULAR_FACE` title mode + *Game Over* `DIZZY_FACE` spiral flip), `R`-button freeze, blinking, and **7 authentic US attract-mode gameplay demos** (`1,678` recorded input frames spawning at exact `MARIO_POS(area, yaw, x, y, z)` `ACT_IDLE` coordinates from `levels/*/script.c` with per-area `GEO_CAMERA` presets).
  - **3D `File Select` & `Star Select` Rooms**: 10 3D beveled stone/wood buttons (`MARIO A..D`, `SCORE`, `COPY`, `ERASE`, `SOUND: Stereo / Mono / Headset`), 3D animated Glove Cursor, and the white 3D spinning `MODEL_STAR` / `MODEL_TRANSPARENT_STAR` Act Selector (`COURSE 1..15`, `STAR 1..6`).
  - **Opening & Ending Cutscenes**: Voiced Princess Peach letter on parchment with pink signature (`DIALOG_020`), `sIntroStartToPipe` + `gIntroLakituStartToPipe` cubic B-spline Lakitu & `bhvCloud` flyby over Peach's Castle, vertical green warp-pipe emergence, single-jump landing + Lakitu tutorial (`DIALOG_033`), Bowser 3 500-frame Jumbo Star flight (`JUMBO_STAR_KEYFRAMES`), voiced Princess Peach rescue in front of the stained-glass window with 2 Toads & courtyard birds, 20-stop US `sCreditsSequence` world camera tour with active background simulation, `EndWaving` courtyard farewell, `ending/cake.png` `"THE END"` screen, and 120-Star Castle Roof cannon + Yoshi (`100` lives & sparkly triple jump).
- **Deterministic N64 Physics, Real-Time 433-Clip Skeleton & 120-Star World**:
  - **Deterministic N64-derived Mario physics & 264-action state machine** (covering stationary landing-velocity retention, running/braking/turn-around, 3-stage `mario_update_punch_sequence` + `-48 u` wall recoil, `0.1×` `ACT_CRAWLING` with jump/punch cancels, crouch/butt/stomach slides via `INPUT_ABOVE_SLIDE` & persistent `slide_yaw`, variable-height single/double/triple/long/side/backflip jumps with `double_jump_timer` & cap-aware fall damage, mid-air dive/kick/ground-pound with full `ACT_GROUND_POUND_LAND` sit recovery, 1-frame `ACT_AIR_HIT_WALL`, wall-normal wall-kicks, ledge grab/climb-up/climb-down, `HANGABLE` wire-net ceiling hanging, `SURFACE_BURNING` lava boost, `SURFACE_*_QUICKSAND` sinking/currents, horizontal/vertical wind, `CCM`/`SL` cold-water & `HMC` poison-gas health drain, Wing-Cap flight, Koopa shell riding, twirling, object/pole/cannon actions, cutscenes, and full `mario_actions_submerged.c` chained/unchained breaststrokes, `common_idle_step` stick yaw/pitch, surface swim bobbing & `water_head_pitch`, floor-slope pitch alignment, shallow-water shore exit, drowning, full-clip `ACT_WATER_PUNCH` underwater object/shell grab, per-triangle `COL_TRI_SPECIAL` `SURFACE_FLOWING_WATER` currents `[28, 12, 8, 4]`, and the 4 N64 `WHIRLPOOL` / jet-stream attractors), locked against engine regressions via **8 deterministic golden traces** (`idle`, `walk`, `jumps`, `edge`, `slide`, `wallkick`, `water`, `enemies`).
  - **Real-time hierarchical skeletal animation** across **178 per-level `SkeletonModel` trees (`3,595` bone nodes)** and **433 deduplicated N64 animation clips** (`209` Mario `0x00..=0xD0` slots + `224` enemy/boss/NPC clips), including authentic N64 `anim_and_audio_for_walk` (`START_TIPTOE` -> `TIPTOE` -> `WALKING` -> `RUNNING` with Q16.16 speed-proportional `anim_accel`), `mario_misc.c` torso lean (`geo_mario_tilt_torso` & `oMarioWalkingPitch`), head tracking, eye blinking, hand/cap switching (Wing, Metal chrome specular, Vanish translucent), 3D circular floor drop shadow (`MODEL_MARIO_SHADOW`), and synchronized terrain footstep SFX.
  - **All 45 Level Areas, `10,805` Dynamic Platform Collision Triangles & 120-Star `QuestTracker`**: `2,824` declared world spawns (`2,834` active area instances across the 45 areas including deterministic child expansions, `100%` linked to compiled behavior scripts, `100.0%` driven by active runtime behavior executors with `0` unexecuted objects — including `special_bowser`, `special_mine`, all `16` Course Paintings with 77-frame immersion & white fade, `INSTANT_WARP` seamless Castle corridor transitions, `24` `bhvFadingWarp` teleporters, and all `108` static `LOAD_COLLISION_DATA` + `21` C-table dynamic solid platform/switch behaviors such as `bhvTiltingBowserLavaPlatform` Bowser 2 arena at `20,000 u` range, `bhvFallingBowserPlatform` Bowser 3 wedges, 9-part `bhvWfBreakableWall` / `bhvTumblingBridge`, 14-piece `bhvLLLBowserPuzzle`, 4-platform `bhvFerrisWheelAxle`, 2-platform `bhvCheckerboardElevatorGroup`, `bhvPlatformOnTrack`, `bhvActivatedBackAndForthPlatform`, `bhvControllablePlatform` + 4 directional `bhvControllablePlatformSub` buttons, `bhvBitFSSinkingCagePlatform` + `bhvDDDMovingPole`, `bhvSeesawPlatform`, `bhvRotatingPlatform`, `bhvOctagonalPlatformRotating`, `bhvSlidingPlatform2`, `bhvAnimatesOnFloorSwitchPress`, `bhvCapSwitch`, `bhvFloorSwitch*`, `bhvOpenableGrill`, `bhvPyramidTop`, `bhvBowsersSub`, `bhvDDDWarp`, and `bhvTTC*` clockwork), `room.inc.c` portal culling (`0 / 45` areas overflow `MAX_VISIBLE_TRIS = 1,650`), timed *Koopa the Quick* & *Racing Penguin* trajectory races, `PSS < 21.0 s` slide timer, *Tuxie* penguin delivery, snowman head assembly, Chain Chomp gate, *Whomp's Fortress* breakable wall & *Hoot*, *Jolly Roger Bay* *Unagi* & 4 ordered articulated 3D treasure chests (`0x65` base + `-90°` hinged `0x66` lid + perspective-scaled beveled `bhvOrangeNumber` `1..4`), *Dire, Dire Docks* Manta/jet-stream rings & `SAVE_FLAG_DDD_MOVED_BACK` sub/chest puzzle, *Big Boo's Haunt* 3 distinct Big Boos (`GhostHunt` + rising `bhvBooStaircase`, `MerryGoRound`, `Balcony`) + 3 ordered `bhvBookSwitch` library books + *Mr. I* spin, *Hazy Maze Cave* circling *Dorrie* + multi-stop elevators, *Shifting Sand Land* swooping *Klepto* + hopping *Grindel* + 4 pyramid pillars + 2-hand *Eyerok*, *Wet-Dry World* pushable metal boxes + live water-level crystals, *Tall, Tall Mountain* Mario-driven rolling log & *Ukiki* falling cage, *Tiny-Huge Island* Huge↔Tiny pipes + 5 Huge Fire Piranha Plants + island-top drain + 4-part articulated *Wiggler*, *Tick Tock Clock* 4 entry-hand speeds, *Rainbow Ride* magic carpets & 31 donut platforms, 2-pillar Castle moat drain (`bhvMoatGrills`), `C-Up` 10-Star *Tower of the Wing Cap* look-up warp, 70-Star Endless Stairs, and grounded bosses (*King Bob-omb*, *Whomp King*, *Big Boo*, *Big/Chill Bully* + 3 *LLL* minions, *Wiggler*, *Eyerok*, *Bowser 1/2/3* physical key drops & Jumbo Star ending).
- **30 FPS Dual-Core `.rwtext` IRAM Software Rasterizer, Authentic `RGBA16` ROM HUD & Full Peripheral Stack**:
  - Overlapped dual-core 12-tile LPT pipeline with `.rwtext` IRAM zero-`callx8` geometry and 9 branchless `loopnez` POT texture/SWAR-water scanline kernels, `4 KB` per-core internal SRAM `TMEM` caches, panoramic `128×128` camera-tracking skyboxes, 3D rippling Castle paintings, UV-scrolling water/waterfalls/lava, 3D world-projected specular underwater bubbles (`bubble.rgba16`), per-tile stencil iris transitions, authentic US ROM `RGBA16` single-row top HUD (`main_hud_lut` sprites/digits, animated `POWER` medallion + 8-wedge dial, and `main_hud_camera_lut` Lakitu cameraman badge), continuous `24 kHz` stereo `VADPCM` + `.m64` music/voice synthesis on Core 1, and CRC-verified 4-slot wear-leveled NOR Flash persistence (`0x009000`).

---

### 2.2 Measured ESP32-S3 Frame Telemetry & Cycle Breakdown

All figures below were measured directly on physical **`LCDwiki ES3C35P` (`ESP32-S3-N16R8`, `240 MHz`, `COM10`)** hardware using the Xtensa LX7 `CCOUNT` cycle counter (`240,000` cycles = `1.00 ms`; `8,000,000` cycles = `33.33 ms` = `30.0 FPS`):

| Live Game Scene | Active Frame Time | Area Mean / `p99` / Worst | Paced Real FPS | Covered / Written Pixels (`240×160`) | CPP (`c/px`) | Dropped Tris / Bin Overflows / DMA Errors |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| **3D `Star Select` Room (`8..10` tris)** | `17.1 – 18.2 ms` | `17.5 ms` / `21.5` / `22.5` | **`30.2 FPS`** | `129..286` / `129..286` | `2,341..5,028` | `0 / 0 / 0` |
| **3D `File Select` Room (`100` tris)** | `22.4 ms` | `22.4 ms` | **`30.3 FPS`** | `43,400` / `43,105` | `104` | `0 / 0 / 0` |
| **Attract Demo / Goddard Front Loop** | `26.4 – 27.7 ms` | `29.8 ms` / `37.0` / `39.3` | **`30.2 FPS`** | `20,714` / `16,426` | `276` | `0 / 0 / 0` |
| **Lethal Lava Land (`123` objs)** | `25.9 – 27.4 ms` | `26.6 ms` / `42.5` / `44.6` | **`30.2 FPS`** | `16,947` / `13,794` | `355..371` | `0 / 0 / 0` |
| **Peach's Castle Main Lobby (`60` objs)** | `28.5 – 28.6 ms` | `30.0 ms` / `42.0` / `42.0` | **`30.2 FPS`** | `43,800` / `38,400` | `121` | `0 / 0 / 0` |
| **Vanish Cap Under the Moat (`44` objs)** | `28.8 – 31.1 ms` | `29.4 ms` / `34.0` / `42.4` | **`30.2 FPS`** | `38,854` / `38,853` | `103..123` | `0 / 0 / 0` |
| **Snowman's Land (`70` objs)** | `32.1 – 32.8 ms` | `29.5 ms` / `45.0` / `47.8` | **`30.2 FPS`** | `46,200` / `39,500` | `143..144` | `0 / 0 / 0` |
| **The Secret Aquarium (`61` objs)** | `31.3 – 31.5 ms` | `31.7 ms` / `44.0` / `46.8` | **`30.2 FPS`** | `44,669` / `38,906` | `149` | `0 / 0 / 0` |
| **Peach's Castle Grounds (`95` objs)** | `32.8 – 32.9 ms` | `33.9 ms` / `46.0` / `46.3` | **`30.0 FPS`** | `55,932` / `44,120` | `176` | `0 / 0 / 0` |
| **Bob-omb Battlefield (`138` objs)** | `34.9 – 37.8 ms` | `33.1 ms` / `51.5` / `51.7` | **`27.9 FPS`** | `54,568` / `40,788` | `196` | `0 / 0 / 0` |
| **Wet-Dry World (`94` objs)** | `34.7 – 36.3 ms` | `32.6 ms` / `47.5` / `48.2` | **`26.9 – 27.3 FPS`** | `80,259` / `61,260` | `120..121` | `0 / 0 / 0` |
| **Jolly Roger Bay — Shore (`130` objs)** | `38.5 – 38.9 ms` | `34.3 ms` / `52.5` / `53.6` | **`26.1 – 26.4 FPS`** | `64,463` / `42,123` | `183..188` | `0 / 0 / 0` |
| **Jolly Roger Bay — Swimming (`82.5k` cov px)** | `38.3 – 41.3 ms` | `31.7 ms` / `51.0` / `57.0` | **`24.6 – 25.8 FPS`** | `82,482` / `56,139` | `154..159` | `0 / 0 / 0` |

---

### 2.3 Live Boot & Runtime Serial Output

Verbatim telemetry captured over native `USB_SERIAL_JTAG` (`COM10`) on an **LCDwiki `ES3C35P` (`ESP32-S3-N16R8`)**:

```text
=== RM64 ESP32-S3 Bare-Metal Runtime (Dual-Core 6+6 Tiles + 8 MB Octal PSRAM) ===
CPU Clock: 240 MHz | SRAM: 512 KB + PSRAM Octal: 8 MB | Placa: ES3C35P (3.5" 320x480)
PSRAM activa (autotest R/W OK): 8192 KiB mapeados en 0x3cad0000
Inicializando ST77922 LCD Driver (QSPI 40 MHz: CS=10, CLK=12, D0..D3=11/13/14/9, BL=41)...
ST77922 por SPI2 QSPI + GDMA inicializado.
Recursos: 9893360 B, v4 | 110697 verts, 1647 mallas, 1097 modelos, 2824 apariciones | 1010 texturas, 10 skyboxes | 170 dialogos, 1292 inst VADPCM, 35 seq m64 | Goddard 808 vtx, 178 esqueletos, 433 clips anim, 7 demos
Atlas RGB565 espejado en PSRAM Octal: 2304 KiB (1010 descriptores)
Geometria 3D + 10 skyboxes espejados en PSRAM Octal: 2783 KiB
Area cargada: 879 superficies, 95 objetos, Mario colocado: true
Guardado FlashSave: particion 'savegame' en 0x009000 (28672 B) | MARIO A..D estrellas: [1, 0, 0, 0]
Audio I2S0 + ES8311 (0x18, 24 kHz estereo): codec=OK | PA GPIO1 activo
Tactil ST77922/ST7123 (I2C0 0x55, SDA=38, SCL=39, RST=48): OK
Banco de audio VADPCM espejado en PSRAM Octal: 2283 KiB
Banco de esqueletos y animaciones espejado en PSRAM Octal: 193 KiB (anim_values: Flash XIP directo)
Uso total PSRAM Octal: 7840 KiB de 8192 KiB
Poniendo en marcha tuberia Dual-Core (Fase 2A)...
Core 1 (AppCpu / Rasterizador) iniciado correctamente.
```

---

## 3. Architecture by Subsystem

### 3.1 Bare-Metal Boot Sequence

Entry point: `crates/rm64-platform-esp/src/bin/rm64_esp32.rs` (`#[main] fn main() -> !`). Boot executes deterministically on `ProCpu` (Core 0) before starting `AppCpu` (Core 1):

1. **240 MHz Clock Lock & Hardware `Rwdt` (`ADR-018`):** Initializes `esp_hal` with `Config::default().with_cpu_clock(CpuClock::max())` (`240 MHz`; default `esp-hal` reset clock is `80 MHz`) and arms an 8-second hardware RTC Reset Watchdog (`Rwdt`) fed once per completed dual-core frame.
2. **Non-Blocking Dual Serial Console:** Binds `UART0` (`921,600` baud on `GPIO43`/`GPIO44`) and native `UsbSerialJtag` (`USB_DEVICE`) inside `ConsolaSerie`, switching `UART0` to direct non-blocking TX-FIFO MMIO (`0x6000_0000` / `0x6000_001C`) once the 30 FPS game loop starts so an unconnected UART pin never stalls frame pacing.
3. **Pre-PSRAM `FlashSave` Journal Mount:** Scans the MD5-verified ESP-IDF partition table (`0x8000`) for `savegame` (`0x009000`, `28,672 B`) and replays all 4 wear-leveled `MARIO A..D` save sectors plus any interrupted WAL scratch backup (`FlashSave::new` + `SaveSession`) before dirty Octal PSRAM lines exist in `DCache`.
4. **8 MB Octal PSRAM Bring-Up & Deterministic R/W Self-Test:** Initializes `Psram::new(peripherals.PSRAM, PsramConfig::default())` (`8,192 KiB` mapped dynamically after Flash MMU pages at `0x3CAD0000`) and executes a 256-word volatile write/readback test (`0xA55A_5AA5 ^ (i * 0x9E37_79B9)`) before trusting external RAM.
5. **Cold-Boot `TP_RST` Release & `ST77922` 40 MHz Quad-SPI GDMA Init:** Pulses `GPIO48` (`TP_RST`) LOW (`10 ms`) -> HIGH so `ST7123` releases `SDA` (`GPIO38`), keeps `BL` (`GPIO41`) LOW, configures `SPI2` (`40 MHz` QSPI + `DMA_CH0` over `25.6 KB` ping-pong `.dram2_uninit` buffers), sends `SWRESET 0x01`, clears the entire `320×480` GRAM to black, and enables `BL`.
6. **Zero-Copy `BlobHeader v4` Parse & Hot-Data PSRAM Mirroring:** Parses `AssetArchive` from `.rodata` XIP Flash (`9,893,360 B`, magic `"RM64BLOB"`) and mirrors hot random-access tables into the 8-bit Octal DDR PSRAM arena (`PsramArena`, zero `alloc`): RGB565 textures (`2,304 KiB`), 3D vertices/indices/meshes/lights/`vertex_tex` + `10` skyboxes (`2,783 KiB`), `VADPCM` audio bank (`2,283 KiB`), and `178` skeletons + `433` animation clips (`193 KiB`; `anim_values` read zero-copy from XIP Flash).
7. **PSRAM State Allocation:** Allocates `Simulacion`, `ConsolaN64`, `AudioEngine`, and `PreparaDibujo` inside `PsramArena` (`7,840 / 8,192 KiB` total), keeping Core 0 `.stack` completely free of large game structs (`GoddardState` deform scratch included).
8. **Shared `I2C0` (`400 kHz`) Audio & Capacitive Touch Bring-Up:** Starts `I2S0` circular GDMA (`DMA_CH1`, `4,608 B` = `3 × 1,536 B` descriptors, `24 kHz` stereo on `GPIO 17/18/21/15`), configures `ES8311` (`0x18`), unmutes `SC8002B` (`GPIO1` LOW), and probes `ST7123` multi-touch (`0x55`).
9. **Hardware Canary-Safe Stack Watermark Painting:** Paints unused Core 0 `.stack` words immediately above `__stack_chk_guard` (preserving the 4-byte hardware-watched stack canary and leaving a safe `MARGEN_PILA_CORE0` frame below `a1/SP`) and all `8,192 B` of `APP_CORE_STACK` with `0xC0DE_BEEF`.
10. **`AppCpu` (Core 1) Launch:** Starts `app_core_main` on Core 1 via `CpuControl::start_app_core`.
11. **Overlapped 30 Hz Dual-Core Frame Loop:** Enters the non-terminating lock-free dual-core pipeline paced by `CCOUNT` (`8,000,000` cycles = `33.33 ms`).

---

### 3.2 Workspace Topology & 6-Crate Dependency DAG

RM64 separates platform-independent mathematics, asset structures, simulation, software rasterization, and hardware I/O into **6 workspace crates** plus **4 host CLI tools**. Dependency edges are verified on every push in `.github/workflows/ci.yml`:

```text
                    ┌──────────────────────────────────────────┐
                    │                rm64-math                 │
                    │  no_std · #![forbid(unsafe_code)]        │
                    │  s16 LUT trig · Vec3f/s · Mat4 · sqrtf   │
                    └────────────────────▲─────────────────────┘
                                         │
                    ┌────────────────────┴─────────────────────┐
                    │                rm64-assets               │
                    │  no_std · bytemuck zero-copy Blob v4     │
                    │  Vertex (16 B) · DrawList · AssetArchive │
                    └─────────▲──────────────────────▲─────────┘
                              │                      │
         ┌────────────────────┴───────┐      ┌───────┴────────────────────┐
         │         rm64-core          │      │        rm64-render         │
         │  no_std · zero alloc       │      │  no_std · zero alloc       │
         │  #![forbid(unsafe_code)]   │      │  Sort-middle 12-tile (80×40│
         │  Physics · 264 ACT_*       │      │  -> 480×320) rasterizer    │
         │  433-clip skeleton · 120★  │      │  .rwtext IRAM POT kernels  │
         │  VADPCM + .m64 · SaveFile  │      │  TMEM · Early-Z · 2D HUD   │
         └──────────────▲─────────────┘      └─────────────▲──────────────┘
                        │                                  │
                        └────────────────┬─────────────────┘
                                         │
                  ┌──────────────────────┴──────────────────────┐
                  │                                             │
     ┌────────────┴────────────┐                   ┌────────────┴────────────┐
     │    rm64-platform-esp    │                   │    rm64-platform-std    │
     │ xtensa-esp32s3-none-elf │                   │  x86_64 & aarch64 (std) │
     │ esp-hal 1.1.1 · QSPI/i80│                   │  Desktop window (`ver`) │
     │ I2S0 · Touch · FlashSave│                   │  Golden traces & benches│
     └─────────────────────────┘                   └─────────────────────────┘
```

Non-negotiable architectural invariants:
1. **`rm64-core` never depends on `rm64-render`**, and **`rm64-render` never depends on `rm64-core`**: Simulation emits a plain-data `DrawList` + `Hud2DList` (`rm64-assets`); the renderer consumes it without knowing what Mario, Goombas, or levels are.
2. **`#![forbid(unsafe_code)]` in `rm64-math` and `rm64-core`**: Hardware MMIO, DMA descriptors, dual-core shared statics, `.rwtext` inline assembly, and validated `bytemuck` zero-copy casts are confined strictly to `rm64-platform-esp`, `rm64-render`, and `rm64-assets`.
3. **Zero dynamic heap allocation (`ADR-012`)**: None of the embedded crates link `alloc`. Every pool has a compile-time static bound.
4. **`rm64-math` depends only on `libm` (`force-soft-floats`)**: Used exclusively for `libm::sqrtf` (`ADR-020`), guaranteeing bit-identical IEEE-754 square roots across `x86_64`, `aarch64`, and `Xtensa LX7` (verified FNV-1a fingerprint `0x02be27d46f06d1dd`).

---

### 3.3 Hybrid Memory Architecture: Internal SRAM, `.rwtext` IRAM & Octal PSRAM

Random per-pixel Z-buffer and RGB565 read-modify-write traffic over an external SPI bus would stall the pipeline by an order of magnitude. RM64 keeps **100% of active rasterization state, `TMEM` texel caches, and GDMA buffers in 1-cycle internal SRAM**, while streaming bulk read-mostly world state and mirrored ROM assets from **8-bit Octal DDR PSRAM**:

```text
┌──────────────────────────────────────────────────────────────────────────────────┐
│ 512 KB INTERNAL SRAM (1-cycle access; zero MSPI bus contention)                  │
├──────────────────────────────────────────────────────────────────────────────────┤
│ • `.rwtext` IRAM (`0x40378000`, `52,824 B` code / `53,848 B` load segment):      │
│     `draw_mesh_coloreada`, `rasterize_con_texturas_tmem`, 9 branchless Xtensa    │
│     `loopnez` POT/water kernels, `blit_tex_hud_iram`, `pintar_tramo_plano`,      │
│     `ordena_bins_opacos`, `clear_skybox`, `expande_mitad_retrato_320x480`        │
│ • `dram_seg` (`0x3FC95258`, `262,732 B` `.data`/`.bss` + `25,172 B` `.stack`):   │
│     - `RENDER: SoftwareRenderer` (`131,056 B`: `1,650` `ScreenTriangle`s × `40 B`│
│       + `1,650` `TriUv`s × `12 B` + `12 × 1,152` `TileBinning` + `TileBuffer`)   │
│     - `TILE_COLORS: [[u16; 3200]; 12]` (`76.8 KB` finished RGB565 tile store)    │
│     - `TILE_PRO` + `TILE_APP` (`2 × 12.8 KB` private RGB565 + 16-bit Z tiles)    │
│     - `TMEM_PRO` + `TMEM_APP` (`2 × 4 KB` 2-way associative SRAM texel caches)   │
│     - `APP_CORE_STACK` (`8,192 B`, `4,448 B` peak = `54%`, `3,744 B` free)       │
│     - Core 0 `.stack` (`25,108 B` usable, `17,356 B` peak = `69%`, `7,752 B` free)│
│ • `.dram2_uninit` (`0x3FCDB700`, `72,484 B`):                                    │
│     - `LISTA: DrawList` (`37.6 KB`, `512` `DrawCmd`s + `Hud2DList`)              │
│     - `DMA_BUFFER_ALINEADO` (`25,600 B`: two `80×80` RGB565 QSPI DMA half-tiles) │
│     - `AUDIO_DMA_BUFFER` (`4,608 B` circular `I2S0` stereo PCM ring, `3×1536 B`) │
│     - `SECTOR_TEMPORAL` (`4,096 B` word-aligned `FlashSave` scratch sector)      │
├──────────────────────────────────────────────────────────────────────────────────┤
│ 8 MB OCTAL PSRAM (`0x3CAD0000`, `7,840 / 8,192 KiB` static bump arena)           │
├──────────────────────────────────────────────────────────────────────────────────┤
│ • `2,304 KiB` RGB565 Texture Atlas mirror (`1,010` `TextureDef`s)                │
│ • `2,783 KiB` 3D Geometry (`110,697` verts, indices, meshes, lights) & Skyboxes  │
│ • `2,283 KiB` N64 `VADPCM` sample & predictor codebook mirror (`1,292` zones)    │
│ • `  193 KiB` Hierarchical Skeletons (`178`) & Animation Clips (`433`) mirror    │
│ • `  276 KiB` `Simulacion`, `ConsolaN64`, `AudioEngine`, `PreparaDibujo`         │
└──────────────────────────────────────────────────────────────────────────────────┘
```

---

### 3.4 Overlapped Lock-Free Dual-Core Frame Pipeline

Rather than idling one core during geometry setup or waiting synchronously for `SPI2` QSPI display transfers, RM64 overlaps **Frame $N+1$ simulation and geometry prep on Core 0** with **Frame $N$ bin sorting, LPT tile rasterization, QSPI GDMA flushing, and `24 kHz` audio synthesis on Core 1**:

```text
Time ──►
CORE 0 (ProCpu @ 240 MHz):
┌──────────────────────────────┬─────────────────────┬──────────────┬─────────────────────────┐
│ Stage 1 (Frame N+1):         │ Stage 2 (Frame N):  │ Stage 2b:    │ Stage 3 (Frame N+1):    │
│ • Poll USB/UART + ST7123 I2C │ • Steal heavy tiles │ • Prepara-   │ • Wait RASTER_HECHO(N)  │
│ • ConsolaN64::step_and_build │   via atomic        │   Dibujo     │ • .rwtext draw_mesh_    │
│   (Physics, 433-clip skel,   │   NEXT_RASTER_TILE  │   (Z-sort +  │   coloreada -> RENDER   │
│    120-Star quests -> LISTA) │   into TILE_PRO     │    4D AABB   │ • Wait FRAME_HECHO(N)   │
│   [Disjoint PSRAM + dram2]   │   & TMEM_PRO        │    frustum)  │ • Publish FRAME_LISTO   │
└──────────────────────────────┴──────────▲──────────┴──────────────┴────────────┬────────────┘
                                          │ BINS_LISTOS(N)                       │ FRAME_LISTO(N+1)
CORE 1 (AppCpu @ 240 MHz):                │                                      ▼
┌──────────────────────────────┬──────────┴─────────────────────────┬─────────────────────────┐
│ Frame N Bin Finalization:    │ Dynamic LPT Tile Stealing + QSPI:  │ QSPI GDMA Tail + Audio: │
│ • 8-band × 6-tex O(N) radix  │ • Steal tiles from heaviest to     │ • Drain remaining       │
│   sort (ordena_bins_opacos)  │   lightest (TILE_WORK_ORDER)       │   TILE_READY_MASK tiles │
│ • Compute LPT tile order     │ • Poll SPI2 GDMA every 4 triangles │   via RAMWR / RAMWRC    │
│ • Signal BINS_LISTOS(N)      │ • Signal RASTER_HECHO(N) at 12/12  │ • Pump 24 kHz VADPCM I2S│
└──────────────────────────────┴────────────────────────────────────┴─────────────────────────┘
```

Memory-safety contract across cores (`Ordering::Acquire` / `Ordering::Release`):
- `Simulacion` (PSRAM) and `LISTA: DrawList` (`.dram2_uninit`) are owned exclusively by Core 0.
- Between `FRAME_LISTO` / `BINS_LISTOS` and `RASTER_HECHO`, `RENDER: SoftwareRenderer` is borrowed strictly immutably (`&SoftwareRenderer`) by both cores simultaneously, each core rasterizes into its own private `TileBuffer` + `TmemCache` (`TILE_PRO`/`TMEM_PRO` vs `RENDER.tile`/`TMEM_APP`), and each `TILE_COLORS[t_idx]` slot has a unique writer selected by `NEXT_RASTER_TILE.fetch_add(1)`.
- Core 0 mutates `&mut RENDER` for Frame $N+1$ only after observing `RASTER_HECHO == marca_vuelo` (`Acquire`).

---

### 3.5 Sort-Middle Software Tile Rasterizer (`rm64-render`)

`crates/rm64-render` implements a custom GPU-less 3D pipeline tailored to the Xtensa LX7 microarchitecture:

1. **Internal `240×160` Grid (`12` Tiles of `80×40`) -> Zero-Extra-RAM `320×480` 2× Rotated Output (`ADR-006`, `ADR-007`):**
   - Each `80×40` tile requires only `6,400 B` of RGB565 color + `6,400 B` of 16-bit Z-buffer (`12.8 KB`), fitting permanently in internal SRAM.
   - To remain immune to `ST77922` lot variations in `MADCTL.MV`, `rm64-render::tile::expande_mitad_retrato_320x480` (placed in `.rwtext` IRAM using 32-bit word-paired writes) fuses the 2× upscale (`240×160 -> 480×320`) with a 90° portrait rotation (`xp = 319 - yl`, `yp = xl`) into two `80×80` (`12,800 B`) half-tile DMA buffers streamed via `RAMWR (0x2C)` + `RAMWRC (0x3C)` (`24` QSPI command transactions per frame instead of `48`).
2. **Pre-Projection 8-Corner 4D Frustum Culling & `256`-Slot Homogeneous Vertex Cache (`software.rs`):**
   - `PreparaDibujo::construir` composes `modelo × view_projection` with a 48-multiply affine fast path and tests all 8 corners of `MeshBounds` against the 5 homogeneous clip planes (`cz + cw < 0`, `cx ± cw`), rejecting off-screen meshes before touching a single vertex.
   - Surviving meshes pre-multiply `mvp` by `(Viewport, 16352.0)` once per mesh (`-12` FPU ops/vertex) and transform vertices through a generation-tagged `256`-slot vertex cache (`[u8; 256]` + `[MaybeUninit<CachedProjVert>; 256]`) using 2-step Newton-Raphson `fast_rcp_f32(cw)`.
   - Triangles straddling `cz + cw = 0` are queued into a stack-local Sutherland-Hodgman near-plane clipper (`[ClipVert; 4]`), preventing missing ground polygons under Mario's feet.
3. **Half-Pixel Center `(ix + 0.5, iy + 0.5)` Subpixel Culling & `O(1)` Single-Tile Binning (`binning.rs`, `raster.rs`):**
   - Screen coverage is evaluated strictly at half-integer pixel centers. Both `draw_mesh_coloreada`, `TileBinning::add_triangle_with_bbox`, and `rasterize_con_texturas_tmem` reject subpixel slivers that straddle zero `(ix + 0.5, iy + 0.5)` centers before lighting, UV packing, bin sorting, reciprocal setup, or `TMEM` fetches (`-167` zero-pixel triangles/frame in *Bob-omb Battlefield*).
   - Single-tile triangles (`> 75%` of all visible geometry) take an `O(1)` direct append path in `TileBinning`; multi-tile diagonal triangles (`>= 2×2` tiles) run exact separating-axis half-plane tests against tile corners.
4. **8-Band Logarithmic Front-to-Back + Texture-Grouped `O(N)` Radix Sort:**
   - `ordena_bins_opacos_frente_a_fondo` classifies opaque triangles into **8 logarithmic view-distance bands** (`d <= 470`, `470..870`, `870..1,450`, `1,450..2,325`, `2,325..3,595`, `3,595..5,635`, `5,635..8,810`, `> 8,810 u` for `near = 100, far = 20,000`) × **6 texture-hash sub-buckets** (`1..=48`, plus `49..=63` for cutouts/decals), ensuring foreground Mario (`~350 u`) and bridges (`~500 u`) always populate the Z-buffer before mid-range Castle walls (`~1,450 u`) while keeping identical `tex_id` runs grouped for `TMEM` locality.
   - Translucent triangles carry bit-15 `BIN_TAG_MEZCLA` (`0x8000`) in place (`0 B` extra SRAM) so the second pass runs only on tiles that actually contain blended geometry, and skybox pixels are filled **deferred** (`fill_skybox_uncovered`) only where `depth == u16::MAX` (skipping `100%` of skybox work on interior ground/wall tiles where `opaque_pixels == 3,200`).
5. **Zero-Float Integer Scanlines & 9 Branchless Xtensa `.rwtext` `loopnez` Texture Kernels (`raster.rs`):**
   - Horizontal edges (`a == 0`) are pre-trimmed in `[min_y, max_y)` with exact top-left `-1` Q16.16 bias so `100%` of billboards and 3D menu buttons use pure-integer Q16.16 edge walkers (`aristas_q16`).
   - Untextured opaque triangles, `POT_BLEND_SHADE` shaded walls, `POT_MEZCLA` translucent water, and affine POT textured triangles (`<= 8%` depth delta across the polygon — `> 80%` of world triangles) execute **zero FPU instructions per scanline**, feeding **9 specialized hardware zero-overhead `loopnez` Xtensa assembly kernels** in `.rwtext` IRAM: 8 opaque `{WRAP_S, CLAMP_S} × {WRAP_T, CLAMP_T} × {DECAL, RGB565-shaded}` kernels plus a 32-bit SWAR (`0x07E0_F81F`, 2-multiply) translucent water-blending kernel (`115 c/px` across `78,873` written pixels in *Jolly Roger Bay*).
6. **Zero-RAM Per-Tile Stencil Transitions & Authentic `RGBA16` 2D HUD (`transition.rs`, `hud2d.rs`):**
   - Composites N64 iris wipes (`FadeColor`, `CircleIris`, `StarCutout`, `MarioFaceCutout`, `BowserCutout`) and the 2D HUD (56 original US ROM sprites across `main_hud_lut` beveled digits/alphabet/icons, Peach's floral letter parchment & `5.ia8` signature, `power_meter` `64×64` `"POWER"` cloud medallion + 8-wedge dial with 3-phase damage/submersion glide animation, `main_hud_camera_lut` Movie Camera + Lakitu cameraman badge, and `bubble.rgba16` 3D specular bubbles via `.rwtext` IRAM Q16.16 fixed-point `blit_tex_hud_iram` scaling, with automatic procedural fallback in zero-ROM CI mode, plus paginated `170`-entry US dialog boxes and course pause menu) per `80×40` tile right before DMA flush (`0 B` full-screen framebuffer RAM).

---

### 3.6 Deterministic Core Game Engine (`rm64-core` & `rm64-math`)

- **N64 `s16` Angle & Soft-Float Discipline (`rm64-math`):**
  - Angles are `i16`/`u16` (`0x0000 = 0°`, `0x4000 = 90°`, `0x8000 = 180°`), evaluated through N64 trigonometric LUTs (`gSineTable` / `gCosineTable` `4,096` entries, `gArctanTable` `0x401` = `1,025` octant entries) extracted at build time from `RM64_DECOMP`.
- **Spatial Collision Grid & `10,805` Dynamic Object Surfaces (`rm64-core::collision`):**
  - Partitions static area triangles and live `load_object_collision_model` actor surfaces (`colision_dinamica`: all `108` static `LOAD_COLLISION_DATA` behaviors plus all `21` C-table dynamic solid platform/switch behaviors — rotating wooden/octagonal platforms, seesaws, 9-part tumbling bridges, 4-platform Ferris wheels, 2-platform checkerboard elevators, track & activated back-and-forth elevators, sliding platforms, cap & purple floor switches, openable grills, *Whomp*s, *Dorrie*, Castle doors, *Bowser 2* tilting arena at `20,000 u` range, and *Bowser 3* falling wedges — with per-behavior `oCollisionDistance` and non-uniform 3D `GameObject::scale`) into `find_floor`, `find_ceil`, and `find_wall_collisions` cells (`0` dropped surfaces across all 45 areas), dragging and rotating Mario seamlessly via `plataforma::arrastra_a_mario`.
- **Decoupled Physics & Real-Time Skeletal Animation Clock (`rm64-core::mario`, `rm64-core::skeleton`):**
  - `MarioState` separates `anim: AnimState` (mutated strictly by duration-gated N64 physics actions so all 8 golden traces remain bit-exact) from `visual_anim: AnimState` (advancing Q16.16 `anim_accel` locomotion cycles `START_TIPTOE 0xCA` -> `TIPTOE 0x92` -> `WALKING 0x48` -> `RUNNING 0x72`, `IDLE_HEAD_LEFT/RIGHT/CENTER`, jumps, landings, slides, swimming, and climbing every frame).
  - `skeleton.rs` evaluates hierarchical `GEO_ANIMATED_PART`, `GEO_ROTATION_NODE`, and `GEO_TRANSLATE_ROTATE` chains across `178` `SkeletonModel`s (`3,595` nodes) with `Mat4::rotate_zxy_and_translate` (`rendering_graph_node.c`) and exact `mario_misc.c:389` spine-axis permutation (`[torso_angle[1], torso_angle[2], torso_angle[0]]` + `walking_pitch`).
- **12-Mode Collision-Bisected `GEO_CAMERA` Lakitu & Submerged Camera (`rm64-core::camera`):**
  - Resolves per-area N64 `GEO_CAMERA` presets across all 12 `CameraMode` variants — `LakituRadial`, `AreaRadial`, `OutwardRadial`, `Fixed`, `WaterSurface`, `BehindMario`, `InsideCannon`, `FirstPerson`, `BossFight`, `Slide`, `SpiralStairs`, and `Radial8Dir` — including `C-Down` zoom-out / `C-Up` first-person look-around, `BossFight` initial `-0x2000` yaw alignment toward Bowser, `BehindMario` yaw tracking during Wing-Cap flight and deep swimming, lateral `±0x0380 / ±0x0700` wall-avoidance probes, 4-iteration binary-bisected wall collision, `<= 75 u/frame` damped inward pull-in, and `wall_hold_frames` hysteresis.

---

### 3.7 N64 Order-2 `VADPCM` & 16-Channel `.m64` Audio Engine

`crates/rm64-core/src/audio.rs` (`#![forbid(unsafe_code)]`, zero `alloc`) synthesizes authentic *Super Mario 64* music, sound effects, and voice clips in real time at `24 kHz` 16-bit stereo:

- **Order-2 `VADPCM` Voice Decoder (`15` Concurrent Voices):** Decodes N64 9-byte compressed frames (`1` scale/predictor header byte + `16` 4-bit signed nibbles) into 16 PCM samples across `10` `.m64` music voices, `1` priority-guarded Mario/Peach voice slot, and `4` prioritized simultaneous world SFX slots using 2-tap history state and per-instrument 8-entry predictor codebooks extracted from `@sound ctl us` and `@sound tbl us` (`1,292` deduplicated sample/instrument zones, `2,283 KiB`).
- **16-Channel `.m64` Sequence Bytecode Interpreter:** Executes all `34` active US `.m64` music tracks (`TitleTheme`, `FileSelect`, `PeachMessage`, `Lakitu`, `CastleGrounds` / `CastleInside`, `BobOmbBattlefield`, `Slider`, `Water`, `Snow`, `HazyMaze`, `HauntedHouse`, `LethalLava`, `BossFight`, `Bowser`, `WingCap`, `MetalCap`, `Shell`, `StarSelect`, `StarCatch`, `CourseClear`, `GameOver`, `EndlessStairs`, `FinalBowser`, `Credits`, etc.) with polyphonic voice stealing, ADSR envelopes, pitch bend, stereo panning (`Stereo` / `Mono` / `Headset`), and 3D distance attenuation.
- **Zero-ROM Procedural Fallback:** When built without a `.z64` ROM (`audio_tbl_size == 0`), `AudioEngine` automatically falls back to a built-in waveform synthesizer so audio output and all tests remain functional.

---

### 3.8 Zero-Copy XIP `BlobHeader v4` Asset Pipeline (`rm64-assets` & `asset-extract`)

`tools/asset-extract` compiles a sibling `../sm64` C decompilation tree (`RM64_DECOMP`) plus an optional legal US `.z64`/`.v64`/`.n64` ROM into a single 4-byte-aligned binary archive (`target/assets.bin`, `BlobHeader v4`, `9,893,360 B`), embedded via `include_bytes!` into Flash `.rodata` and cast zero-copy with `bytemuck`:

```text
┌───────────────────────────────────────────────────────────────────────────────┐
│ BlobHeader v4 (Magic "RM64BLOB", version = 4, 4-byte aligned, 9.43 MiB)       │
├───────────────────────────────────────────────────────────────────────────────┤
│ • Vertices (`110,697 × 16 B`, `#[repr(C, align(4))]`):                        │
│     `pos: [i16; 3]` (6 B) + `uv: [i16; 2]` (4 B) + `color/normal: [u8; 4]`    │
│     (4 B) + `light: u16` (2 B, `0xFFFF = SIN_LUZ`)                            │
│ • Indices (`u16`), Meshes (`1,647` w/ `MeshBounds` 3D AABBs), Lights (`Lights1`)│
│ • Models (`1,097` `(level, model_id)` entries resolving all 18 per-level      │
│   `script_func_global_*` banks, `LevelId::Intro`, `LevelId::Menu`,            │
│   `MODEL_MARIO_SHADOW`, `MODEL_RR_FLYING_CARPET`, `16` 3D Course Paintings,   │
│   `39` UV-scrolling water DLs)                                                │
│ • World Spawns (`2,824` `SPECIAL_OBJECT` + `MACRO_OBJECT` + `OBJECT` w/ 32-bit│
│   `bhv_params`, `pitch`/`roll`, child bridge/Ferris/grill expansions &        │
│   `act_mask`, `100%` linked to `533` compiled behaviors w/ `oCollisionDistance`)│
│ • Textures (`1,010` MIO0-decoded RGB565 `TextureDef`s including 56 canonical  │
│   US ROM HUD/`POWER`/Lakitu/bubble/Peach-letter sprites at `0..56`; cutouts as│
│   `TRANSPARENT_TEXEL = 0x0020`), per-vertex `vertex_tex: [u16]`, `10` skyboxes│
│ • Goddard 3D Elastic Mario Head (`808` base verts, `1,213` tris, `19` joints, │
│   `592` skin weights), `"SUPER MARIO 64"` / `"GAME OVER"` backdrop tiles,     │
│   `ending/cake.png` (`240×160` RGB565), and `7` US `@demos` (`1,678` records) │
│ • Hierarchical Animation Bank (`178` per-level `SkeletonModel`s, `3,595`      │
│   `SkeletonNode`s, `433` deduplicated `AnimClipDef`s across Mario & actors)   │
│ • US Localization (`170` paginated `dialogs.h` entries + `114` course titles) │
│ • N64 Audio Bank (`1,292` `VADPCM` zones + predictor books + `35` `.m64` seqs)│
└───────────────────────────────────────────────────────────────────────────────┘
```

Also note `TriUv` (`12 B`, `[[i16; 2]; 3]`): `rm64_render::binning::pack_tri_uv` packs the 12-bit `tex_id` (`0..4094`, `0xFFF = SIN_TEXTURA`) into the 2 least-significant bits of the six S10.5 coordinates (retaining `1/8`-texel precision across `±1,024` texels with **`0` extra bytes** added to `ScreenTriangle`'s `40 B` cache-critical footprint).

---

### 3.9 Multi-Modal Input & Wear-Leveled 4-Slot `FlashSave`

- **Exact `±80` Stick Invariant (`ADR-014`):** `ControllerState` stores `stick_x: i8` and `stick_y: i8` in N64 hardware units (`-80..=80`), never normalized `f32`, preventing cumulative drift in Mario's speed curves.
- **Multi-Modal Merging:** On `ES3C35P`, `TouchGamepad` (floating left-thumb analog stick, button-latched right-thumb `A`/`B`/`Z`, middle-right `C-Left`/`C-Up`/`C-Down`/`C-Right`, top-right `R`, top-bar `START`, 3-frame I2C error hold, auto-hiding 2D HUD zone labels, plus direct 2D/3D screen coordinates for pinching Goddard's face and tapping 3D `File Select` / `Star Select` buttons) is merged every frame with `ConsolaSerie` (`WASD` + `Space`/`J`, `K`, `L`, `P`, `R`, `TFGH`) via `rm64_core::touch::merge_controllers`.
- **Power-Fail-Safe `FlashSave` (`0x009000`):**
  - Stores 4 independent game slots (`MARIO A..D`) in `64`-byte `#[repr(C, align(4))]` CRC-protected records (`120` course & secret star flags, per-course coin high scores, cannon unlock flags, Castle door/moat/cap flags, and `SoundMode`), appending sequentially across 4 KB NOR Flash sectors (`64` saves per erase) and writing an atomic WAL backup into scratch sector `6` (`0x6000..0x7000`) with 4× SPI NOR retries before erasing any full slot sector.
  - Invokes ROM `Cache_WriteBack_All()` (`0x4000_16F8`) from an `#[esp_hal::ram]` (`.rwtext` IRAM) wrapper prior to every `esp-storage` read, erase, or write so dirty Octal PSRAM lines never evict onto the shared MSPI bus mid-transaction.

---

### 3.10 Deterministic Replay Engine & Golden-Trace Pipeline

Physics determinism and regression safety are enforced mechanically rather than inspected visually:

1. **`.inp` Replay Files (`tests/inputs/*.inp`):** Plain-text frame-accurate controller scripts (`stick_x stick_y BUTTONS [xN]`) covering `idle`, `walk`, `jumps`, `edge`, `slide`, `wallkick`, `water`, and `enemies`.
2. **Engine Golden-Trace Baselines (`tests/traces/*.csv`):** Deterministic 21-column per-frame `TraceFrame` snapshots (`frame`, `stick_x`, `stick_y`, `buttons`, `pos_x..z`, `vel_x..z`, `forward_vel`, `face_pitch`, `face_yaw`, `action`, `action_state`, `action_timer`, `floor_height`, `health`, `hurt_counter`, `num_coins`, `particle_flags`) generated by RM64's `trace-gen` harness and checked in CI (`crates/rm64-platform-std/tests/golden.rs`) so even a `1-ULP` floating-point or 1-frame timing change is caught immediately across `x86_64`, `aarch64`, and `Xtensa LX7`. *(Note: the checked-in `tests/traces/*.csv` files are RM64 regression baselines rather than raw N64 console hardware captures.)*
3. **Differential C-Decomp Tooling (`tools/inp-to-c` & `tools/trace-diff`):** `inp-to-c` compiles any `.inp` sequence into a C `struct` array header for `#include` inside an instrumented local `sm64/src/game/game_init.c` build, and `trace-diff` compares external reference dumps frame-by-frame against `trace-gen` output.

---

## 4. Build, Asset Extraction & Flash Guide

### 4.1 Host & Xtensa Prerequisites

1. **Rust Toolchains:** Install `rustup`. Note that `rust-toolchain.toml` specifies `channel = "esp"` (a full host + Xtensa Rust compiler installed by `espup`), while CI overrides with stable Rust (`+stable`) when verifying zero-ROM host targets on runners without `espup`.
2. **Espressif Xtensa Toolchain (`1.95.0.0`) & Flasher:**
   ```bash
   cargo install espup --locked
   cargo install espflash --locked

   # Install the pinned Xtensa Rust compiler (1.95.0.0 is required for esp-hal 1.1.1 .rwtext l32r layout)
   espup install --toolchain-version 1.95.0.0 --targets esp32s3
   ```
3. **Activate Xtensa Environment Variables (when building `rm64-platform-esp`):**
   - **Windows (PowerShell):**
     ```powershell
     . "$HOME\export-esp.ps1"
     ```
   - **Linux / macOS (Bash / Zsh):**
     ```bash
     source "$HOME/export-esp.sh"
     ```

---

### 4.2 Mandatory Reference Decompilation & Optional US `.z64` ROM Setup

RM64 builds and passes all CI tests in **zero-ROM mode** (requiring **only** the public `n64decomp/sm64` C reference tree via `RM64_DECOMP` for trigonometric LUTs, compiled behavior scripts, and collision tables; `.github/workflows/ci.yml` clones it automatically). To also extract full 3D textures, skyboxes, Goddard's Mario head, US dialogs, attract demos, and `VADPCM` / `.m64` audio:

1. Place a clean clone of the *Super Mario 64* C decompilation adjacent to `rm64-esp32` (`../sm64`, **mandatory** and kept **100% read-only**; `.cargo/config.toml` sets `RM64_DECOMP = "../sm64"`):
   ```bash
   git clone https://github.com/n64decomp/sm64 ../sm64
   ```
2. *(Optional for host tests; required for full textures/audio on hardware)* Place your legally obtained US *Super Mario 64* ROM (`.z64`, `.v64`, or `.n64` — endianness is normalized automatically; US SHA-1 `9bef1128717f958171a4afac3ed78ee2bb4e86ce`) at `../Super Mario 64 (USA).z64`, or point to any custom path via `--rom <path>` or `RM64_ROM_PATH`.

---

### 4.3 Extracting LUTs & Building `target/assets.bin`

From the `rm64-esp32` repository root:

```bash
# 1. Verify trigonometric LUT extraction and the soft-float sqrtf conformance hash (0x02be27d46f06d1dd)
cargo run -p lut-extract

# 2. Compile the zero-copy BlobHeader v4 archive into target/assets.bin (9.43 MiB / 9,661 KiB with US ROM)
cargo run --release -p asset-extract
```

To specify custom decompilation and ROM paths:

```bash
RM64_DECOMP=../sm64 cargo run --release -p asset-extract -- --rom "../Super Mario 64 (USA).z64" --out target/assets.bin
```

---

### 4.4 Running on Desktop & Executing the Test Suite

Run the complete automated verification suite on your host machine (`x86_64` or `aarch64`):

```bash
# Format, Clippy (-D warnings across all workspace targets), and full 1,069-test suite
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test

# Audit 45-area triangle/bin/command budgets and 2,824-spawn (2,834-instance) 100% behavior & collision coverage
cargo run --release -p rm64-platform-std --bin medir-dibujo
cargo run --release -p rm64-platform-std --bin medir-mundo
```

Launch the interactive `480×320` desktop runner (`ver`, powered by the exact same `no_std` `ConsolaN64` + `SoftwareRenderer` + 4-slot `DiskFlash` NOR save journal logic running on the ESP32-S3; desktop `ver` is video/input/save-only without host PCM audio output):

```bash
# Full console boot flow (Splash -> Goddard 3D Head -> 3D File Select -> Intro -> Gameplay, saves in target/rm64_save_[a..d].sav)
cargo run --release -p rm64-platform-std --features ventana --bin ver

# Jump straight into a specific level & area (e.g. Level 9 = Bob-omb Battlefield, Level 16 = Castle Grounds)
cargo run --release -p rm64-platform-std --features ventana --bin ver -- --nivel 16 --area 1
```

| Desktop Control (`ver`) | Mapped N64 Input |
| :--- | :--- |
| **`W` / `A` / `S` / `D`** or **Arrow Keys** | Analog Stick (`±80`; hold **`Shift`** for `±40` walk / tiptoe) |
| **`Space`** or **`Z`** | **`A`** Button (Jump / Confirm / Swim) |
| **`X`** | **`B`** Button (Punch / Dive / Throw / Cancel / Goddard Zoom) |
| **`C`** | **`Z`** Trigger (Crouch / Ground Pound / Long Jump) |
| **`Enter`** | **`START`** (Skip Title / Pause & 25-Destination Warp Menu) |
| **`R`** | **`R`** Trigger (Camera Mode / Freeze Goddard Face) |
| **`I` / `K` / `J` / `L`** | **`C-Up` / `C-Down` / `C-Left` / `C-Right`** Lakitu & Goddard Orbit Camera |
| **Left Mouse Click & Drag** | Capacitive Touch Emulation (Pinch & stretch Goddard's 3D face / tap 3D menu buttons) |
| **`Esc`** | Flush pending `DiskFlash` save & close window |

---

### 4.5 Building, Flashing & Playing on ESP32-S3

> **Important:** Always build `rm64-platform-esp` with **`--release`**, and generate **`target/assets.bin` first** (`§4.2–§4.3` with `../sm64` present; `target/assets.bin` is **mandatory** for compiling `rm64-platform-esp` because `crates/rm64-platform-esp/build.rs` embeds `../../target/assets.bin` into Flash `.rodata`). `esp-hal` requires release optimization for stable `8 MB` Octal PSRAM timing and to keep `.rwtext` IRAM kernels within the `33.3 ms` (`30 FPS`) frame budget.

```bash
# 1. Source the Espressif Xtensa 1.95.0.0 environment (see §4.1)
#    PowerShell: . "$HOME\export-esp.ps1"   |   Bash: source "$HOME/export-esp.sh"

# 2. Build the bare-metal ESP32-S3 firmware (crates/rm64-platform-esp/.cargo/config.toml
#    configures 64 KB 8-way DCache / 64 B line automatically, and build.rs embeds ../../target/assets.bin)
cd crates/rm64-platform-esp
cargo build --release --bin rm64_esp32

# 3. Flash with the 16 MB partition table (replace COM10 / /dev/ttyACM0 with your serial port)
cd ../..
espflash flash --port COM10 --partition-table crates/rm64-platform-esp/partitions.csv target/xtensa-esp32s3-none-elf/release/rm64_esp32

# 4. Optional: attach non-intrusive serial telemetry & keyboard console
espflash monitor --port COM10
```

| `ES3C35P` Control Surface | Mapped N64 Function |
| :--- | :--- |
| **Touchscreen — Left Half (Drag)** | Floating virtual analog stick (`-80..=80` proportional to drag radius) |
| **Touchscreen — Bottom-Right (`Z` / `B` / `A` zones)** | Crouch / Ground Pound (`Z`), Punch / Dive (`B`), Jump / Swim (`A`) |
| **Touchscreen — Mid-Right (`C-Left` / `C-Up` / `C-Down` / `C-Right`)** | Orbit / Zoom Lakitu Camera, First-Person Look, & navigate Course Select |
| **Touchscreen — Top-Right (`R`) & Top Bar (`START`)** | **`R`** Camera Mode / Freeze Goddard Face; **`START`** Pause & 25-Destination Direct Warp Selector |
| **Touchscreen — Direct 3D Tap / Drag** | Pinch & stretch **Goddard's 3D Mario Face** or tap **3D `File Select` / `Star Select`** buttons |
| **USB-C Serial / `UART0` (`WASD`, `Space`/`J`, `K`, `L`, `P`, `R`, `TFGH`)** | Live simultaneous keyboard control over `USB_SERIAL_JTAG` or `UART0` |

---

### 4.6 Cross-Compiling for Raspberry Pi Zero 2 W (`aarch64`)

With the `aarch64-unknown-linux-gnu` Rust target and `aarch64-linux-gnu-gcc` cross-linker installed (`gcc-aarch64-linux-gnu`), use the workspace alias in `.cargo/config.toml`:

```bash
cargo pi
# Equivalent to: cargo build --release --target aarch64-unknown-linux-gnu -p rm64-platform-std
```

---

### 4.7 Cargo Profiles, Feature Flags & Compiler Guarantees

- **`[profile.release]` (`Cargo.toml`):** `opt-level = 3`, `lto = "fat"`, `codegen-units = 1` (mandatory for deterministic floating-point instruction scheduling across builds), `panic = "abort"`, and `debug = true` (zero runtime flash overhead; preserves DWARF symbols for `xtensa-esp32s3-elf-objdump` `.rwtext` inspection).
- **`rm64-platform-std` Feature `ventana`:** `minifb` is isolated behind `--features ventana` (off by default) so headless CI runners (`trace-gen`, `medir-mundo`, `medir-dibujo`, `cargo test`) and `aarch64` cross-builds never pull X11/Wayland desktop libraries.

---

## 5. Complete Binary, Tool & Benchmark Reference

### 5.1 ESP32-S3 Bare-Metal Binaries (`crates/rm64-platform-esp`)

Run from `crates/rm64-platform-esp` with the `esp 1.95.0.0` toolchain active:

| Binary | Purpose & Usage |
| :--- | :--- |
| **`rm64_esp32`** | Full playable bare-metal game runtime (`ConsolaN64`, overlapped dual-core 12-tile LPT `.rwtext` rasterizer, `8 MB` Octal PSRAM mirror, `ST77922` QSPI GDMA, `ST7123` touch, `ES8311` `24 kHz` `VADPCM` + `.m64` audio, `FlashSave`). |
| **`hello_dual_core`** | Minimal dual-core `ProCpu` + `AppCpu` bring-up, `240 MHz` clock check, and lock-free atomic ping-pong smoke test over `UART0`. |
| **`bench_placa`** | Single-core on-device synthetic `Escena::muro` (`muro_denso`) cycle benchmark verifying bit-exact tile checksum (`1_999_700_285`) and `CCOUNT` cycles/pixel against host `bench-render`. |
| **`bench_dual`** | Dual-core SPSC & parallel tile rasterization throughput benchmark measuring `ProCpu`/`AppCpu` speedup and barrier overhead on silicon. |
| **`bench_tris`** | Parametric `Rejilla` subdivision sweep (`crates/rm64-render/src/rejilla.rs`) separating fixed per-triangle setup cost from per-scanline and per-pixel cycles. |
| **`bench_ablacion`** | Const-generic `corte::{ENTRADA..TODO}` 8-stage rasterizer ablation profiler isolating `clear`, `area`, `bbox`, `early_z`, `1/area` setup, scanline clipping, and pixel writes in `CCOUNT` cycles. |
| **`save_smoke`** | Hardware verification binary for the `savegame` (`0x009000`) NOR Flash wear-leveling journal across sector wrap-around and simulated resets. |

---

### 5.2 Desktop & Raspberry Pi Binaries (`crates/rm64-platform-std`)

| Binary | CLI Invocation & Purpose |
| :--- | :--- |
| **`ver`** | `cargo run --release -p rm64-platform-std --features ventana --bin ver -- [--assets target/assets.bin] [--save target/rm64_save] [--nivel <id>] [--area <1..8>]`<br>Interactive `480×320` desktop window running `ConsolaN64` + `SoftwareRenderer` + 4-slot `DiskFlash` persistence at 30 Hz. |
| **`medir-dibujo`** | `cargo run --release -p rm64-platform-std --bin medir-dibujo`<br>Loads all 45 level areas from `target/assets.bin`, renders representative camera sweeps, and verifies `0` dropped `DrawCmd`s (`<= 512`), `0` dropped triangles (`<= 1,650`), and `0` bin overflows (`<= 1,152`). |
| **`medir-mundo`** | `cargo run --release -p rm64-platform-std --bin medir-mundo`<br>Audits all `2,824` world spawns (`2,834` active area instances) across 45 areas, reporting static & `10,805` dynamic collision surface counts, pool occupancy (`0` lost surfaces), compiled behavior linkage (`100%`), and active runtime behavior coverage (`100.0%`, `0` unexecuted objects). |
| **`trace-gen`** | `cargo run --release -p rm64-platform-std --bin trace-gen -- <input.inp> <output.csv>`<br>Executes a deterministic `.inp` sequence through `rm64-core` and emits a golden-trace CSV/binary dump. |
| **`bench-render`** | `cargo run --release -p rm64-platform-std --bin bench-render`<br>Host reference counterpart to `bench_placa` (`muro_denso` pixel/overdraw stats and `1_999_700_285` checksum). |
| **`bench-colision`** | `cargo run --release -p rm64-platform-std --bin bench-colision`<br>Benchmarks `SpatialCollisionGrid` `find_floor` / `find_wall_collisions` / `find_ceil` query density across extracted SM64 areas (`benches/colision.csv`). |

---

### 5.3 Build-Time & Differential CLI Tools (`tools/*`)

| Tool Crate | CLI Invocation & Purpose |
| :--- | :--- |
| **`asset-extract`** | `RM64_DECOMP=../sm64 cargo run --release -p asset-extract -- [--rom <path.z64>] [--out target/assets.bin]`<br>Pure-Rust offline compiler generating zero-copy `BlobHeader v4` archives (or zero-ROM CI stubs). |
| **`lut-extract`** | `cargo run -p lut-extract`<br>Extracts N64 sine/cosine/atan2 tables from `../sm64` and validates the `libm::sqrtf` IEEE-754 hash (`0x02be27d46f06d1dd`). |
| **`inp-to-c`** | `cargo run -p inp-to-c -- <sequence.inp> <out.inc.c>`<br>Translates `.inp` controller recordings into C `struct` arrays for instrumentation builds of `sm64`. |
| **`trace-diff`** | `cargo run -p trace-diff -- <reference_trace> <rm64_trace>`<br>Frame-by-frame differential analyzer reporting exact bit agreement or first diverging frame, field, and values. |

Workspace aliases defined in `.cargo/config.toml`: `cargo esp`, `cargo esp-flash`, `cargo pi`, and `cargo graph`.

---

## 6. Repository Structure

```text
rm64-esp32/
├── .cargo/
│   └── config.toml                        # Workspace aliases (`esp`, `pi`, `graph`) & `RM64_DECOMP` default
├── .github/
│   ├── FUNDING.yml                        # GitHub Sponsor / PayPal funding configuration
│   └── workflows/
│       └── ci.yml                         # CI gates: 6-crate DAG, fmt, clippy, host tests, aarch64, esp32s3 1.95.0.0
├── benches/
│   ├── README.md                          # On-silicon benchmarking methodology (`CCOUNT` vs host)
│   └── {history,dual,juego,trabajo,colision}.csv
├── crates/
│   ├── rm64-math/                         # `#![no_std]`, `#![forbid(unsafe_code)]` N64 math & LUTs
│   │   ├── build.rs                       # Trig LUT generator / extractor
│   │   ├── src/{lib,angle,vec,mat,screen,conformance}.rs
│   │   └── tests/{ieee754,proyeccion,sqrt_conformance}.rs
│   ├── rm64-assets/                       # `#![no_std]` zero-copy `BlobHeader v4` & shared render vocabulary
│   │   ├── build.rs                       # Zero-ROM synthetic fallback & collision/warp/behavior table hook
│   │   └── src/lib.rs                     # `AssetArchive`, `Vertex` (16 B), `TextureAtlas`, `DrawList`, `Hud2DList`
│   ├── rm64-core/                         # `#![no_std]`, `#![forbid(unsafe_code)]`, zero-`alloc` game engine
│   │   └── src/
│   │       ├── console_flow.rs            # Unified N64 lifecycle (`Splash` -> `Goddard` -> `Menus` -> `Gameplay` -> `Ending`)
│   │       ├── simulacion.rs              # Frame step, area loader, dynamic platform coupling, interactive progression
│   │       ├── skeleton.rs                # Real-time 178-skeleton / 433-clip evaluator & `mario_misc.c` torso/head tilt
│   │       ├── goddard.rs                 # 808-vtx / 19-joint spring-mass elastic 3D Mario Head & touch pinching
│   │       ├── {intro,intro_cutscene,ending,menu,dialog,star,hud,atmosphere}.rs
│   │       ├── audio.rs                   # Real-time order-2 `VADPCM` voice synth + 16-channel `.m64` sequencer
│   │       ├── {touch,teclas,mando_hw,draw,state_machine,trace}.rs
│   │       ├── mario/                     # 264 `ACT_*` state machine, `visual_anim` Q16.16 locomotion, caps, water, air
│   │       ├── collision/                 # `SpatialCollisionGrid`, static & dynamic object surfaces, room portals
│   │       ├── objects/                   # Fixed-capacity `ObjectPool`, 533 compiled behaviors, bosses, 120-Star quests
│   │       ├── camera/                    # 12-mode collision-aware Lakitu `Mat4::look_at` camera
│   │       ├── level/                     # 45 areas, warps, paintings, course progression
│   │       └── save/                      # 64-byte `SaveFile` & wear-leveled `SaveSession` journal logic
│   ├── rm64-render/                       # `#![no_std]`, zero-`alloc` sort-middle 12-tile software rasterizer
│   │   └── src/
│   │       ├── software.rs                # `SoftwareRenderer`, `PreparaDibujo`, `256`-slot `vcache`, `TmemCache`, 8-band sort
│   │       ├── raster.rs                  # Zero-float integer scanlines & 9 branchless `.rwtext` `loopnez` POT/water kernels
│   │       ├── binning.rs                 # Half-pixel center culling, `O(1)` single-tile fast path & `TriUv` 12-bit packing
│   │       ├── tile.rs                    # `80×40` `TileBuffer`, skyboxes, `.rwtext` 2× + 90° `320×480` DMA expansion
│   │       ├── {hud2d,transition,escena,rejilla,lib}.rs
│   ├── rm64-platform-esp/                 # Bare-metal ESP32-S3 target crate (`esp-hal 1.1.1`)
│   │   ├── .cargo/config.toml             # `xtensa-esp32s3-none-elf`, `linkall.x`, `build-std = ["core"]`
│   │   ├── partitions.csv                 # 16 MB Flash layout (`savegame` @ `0x9000`, `factory` @ `0x10000`)
│   │   └── src/
│   │       ├── display/{st77922_qspi,st7796s,st7796s_dma,lcd_cam,mod}.rs
│   │       ├── input/{touch_st77922,shift_register,joystick,mod}.rs
│   │       ├── {audio_es8311,save_flash,assets_flash,spsc,lib}.rs
│   │       └── bin/{rm64_esp32,hello_dual_core,bench_placa,bench_dual,bench_tris,bench_ablacion,save_smoke}.rs
│   └── rm64-platform-std/                 # Desktop (`x86_64`) & Raspberry Pi (`aarch64`) host harness
│       ├── src/{runner,pantalla,replay,trace,save_disk,escenas,bench,lib}.rs
│       ├── src/bin/{ver,medir-dibujo,medir-mundo,trace-gen,bench-render,bench-colision}.rs
│       └── tests/{golden,estrellas_120,mundo,dibujo,persistencia}.rs
├── docs/
│   └── images/                            # Hardware photo & direct `480×320` engine framebuffer PNG captures
├── tests/
│   ├── inputs/                            # 8 deterministic N64 controller input recordings (`*.inp`) & methodology `README.md`
│   └── traces/*.csv                       # 8 deterministic engine regression golden traces (LF)
├── tools/
│   ├── asset-extract/                     # Pure-Rust C-decomp + US `.z64` MIO0/VADPCM/Goddard/Anim -> `BlobHeader v4`
│   ├── lut-extract/                       # Trigonometric LUT & `sqrt_checksum` verifier
│   ├── inp-to-c/                          # `.inp` -> C `game_init.c` array converter
│   └── trace-diff/                        # Frame-by-frame golden-trace differential tool
├── CODE_OF_CONDUCT.md                     # Community & technical conduct policy
├── CONTRIBUTING.md                        # Architectural rules, IP boundaries, budgets & verification guide
├── SECURITY.md                            # Coordinated vulnerability disclosure & security-critical surfaces
├── LICENSE                                # Project license
├── Cargo.toml                             # Workspace manifest & release LTO profile
├── espflash.toml                          # Root `espflash` configuration (`16MB` Flash + `partitions.csv`)
├── rust-toolchain.toml                    # `esp` Rust toolchain & `rust-src`/`rustfmt`/`clippy` components
└── README.md                              # Project architecture & engineering manual
```

---

## 7. Memory Map & Flash Partition Table

### 7.1 16 MB SPI NOR Flash Partition Table (`partitions.csv`)

`espflash` computes the partition-table address as `(first_partition_offset - 0x1000)`, while the ESP32-S3 ROM second-stage bootloader always expects the partition table at **`0x8000`**. Placing `savegame` first at **`0x9000`** (`0x9000 - 0x1000 = 0x8000`) ensures `espflash` writes the partition table at `0x8000` automatically and aligns `factory` to the mandatory `64 KB` MMU boundary at **`0x10000`**:

| Name | Type | SubType | Flash Offset | Size | Usage (`rm64_esp32` Release Build) |
| :--- | :---: | :---: | :---: | :---: | :--- |
| *(Bootloader & Table)* | System | — | `0x0000_0000` | `36 KB` (`0x9000`) | ESP-IDF 2nd-stage bootloader (`0x0`) + MD5 partition table (`0x8000`) |
| **`savegame`** | `data` | `undefined` | `0x0000_9000` | `28 KB` (`0x7000`) | 7 NOR sectors (`7 × 4 KB`) for 4 wear-leveled `MARIO A..D` 64-byte save journals + atomic WAL scratch sector `6` |
| **`factory`** | `app` | `factory` | `0x0001_0000` | `15.94 MB` (`0xFF0000`) | Firmware `.text`/`.rwtext`/`.data` + embedded `BlobHeader v4` (`11,549,904 / 16,711,680 B` = **`69.11%`**) |

---

### 7.2 ESP32-S3 Physical & Virtual Memory Map

| Address Range | Bus / Segment | Size Loaded | Contents in `rm64_esp32` |
| :--- | :--- | :---: | :--- |
| `0x3C00_0020 .. 0x3CA3_DC9C` | DROM (Flash XIP via 64 KB 8-way DCache) | `10,738,812 B` | `.rodata` (`BlobHeader v4` XIP archive + static behavior/collision/LUT tables) |
| `0x3CAD_0000 .. 0x3D2D_0000` | External Octal PSRAM (via 64 KB 8-way DCache) | `7,840 KiB` / `8,192 KiB` | Mirrored RGB565 textures (`2,304 KiB`), 3D geometry & skyboxes (`2,783 KiB`), `VADPCM` audio (`2,283 KiB`), skeletons/anims (`193 KiB`), `Simulacion`, `ConsolaN64` |
| `0x3FC9_5258 .. 0x3FCD_B700` | Internal SRAM `dram_seg` | `262,732 B` + `25,172 B` stack | `SoftwareRenderer` (`131,056 B`), `TILE_COLORS` (12 tiles), `TILE_PRO`/`TILE_APP`, `TMEM_PRO`/`TMEM_APP`, `APP_CORE_STACK` (`4,448 B` peak), Core 0 `.stack` (`17,356 B` true peak) |
| `0x3FCD_B700 .. 0x3FCE_D224` | Internal SRAM `.dram2_uninit` | `72,484 B` | `LISTA: DrawList`, `25.6 KB` QSPI ping-pong GDMA buffer, `4.5 KB` (`4,608 B`) `I2S0` GDMA ring, `4 KB` `FlashSave` sector |
| `0x4037_8000 .. 0x4038_5258` | Internal SRAM `.rwtext` (IRAM) | `52,824 B` (`53,848 B` seg) | Zero-wait-state 3D projection, 8-band radix sort, Q16.16 scanline setup, 9 Xtensa `loopnez` POT/water kernels, `RGBA16` HUD blitter, MSPI flush |
| `0x42A4_0020 .. 0x42AC_D949` | IROM (Flash XIP via 32 KB ICache) | `579,881 B` | Cold/once-per-frame `.text` (menus, dialog formatting, boot init, 120-Star quest state machines) |

---

## 8. Hardware Optimization & Silicon Engineering Notes

### 8.1 Measured Optimization Progression on ESP32-S3 Silicon

Every optimization in RM64 was gated on before/after `CCOUNT` cycle measurements on physical `ES3C35P` silicon (`benches/README.md`):

| Engineering Iteration | Key Architectural Change | Active Frame Time (`CastleGrounds`) | Real FPS on `ES3C35P` |
| :--- | :--- | :---: | :---: |
| **Baseline (Single-Core XIP)** | Single-core float Z + per-pixel `1/iz` XIP Flash texel fetches + `48` blocking SPI transactions | `121.0 ms` (`29.0M c`) | `8.2 FPS` |
| **Pass 1 — Q17.15 Z & `6+6` Split** | Q17.15 fixed-point Z + SRAM Early-Z before texel fetch + static even/odd dual-core raster + `2 MB` PSRAM atlas | `84.5 ms` (`20.3M c`) | `11.8 FPS` |
| **Pass 2 — Full `BlobHeader v4` Engine** | Complete 45-skeleton / 433-clip real-time evaluator + 2,617 spawns + first `.rwtext` IRAM opaque kernel | `79.0 ms` (`18.9M c`) | `12.6 FPS` |
| **Pass 3 — Full PSRAM Mirror & `TMEM`** | `7.34 MiB` Octal PSRAM mirror (geometry + textures + VADPCM + anims) + `4 KB` per-core `TMEM` + `RAMWR`/`RAMWRC` QSPI | `41.5 ms` (`9.96M c`) | `24.0 FPS` |
| **Pass 4 — Zero-`callx8` `.rwtext` & `loopnez`** | Eliminated all Flash/ROM `callx8` spills in `.rwtext`, added 8 branchless Xtensa `loopnez` POT kernels & `256`-slot `vcache` | `33.8 ms` (`8.11M c`) | `29.5 FPS` |
| **Pass 5 — Overlapped LPT + Integer Scanlines** | Overlapped `BINS_LISTOS` + `PreparaDibujo` + 12-tile LPT sharing + zero-float Q16.16 affine & horizontal-edge scanlines | `26.4 – 30.3 ms` (`33.7 ms` Bob NW) | `30.7 FPS` (`29.6` Bob NW) |
| **Pass 6 — Half-Pixel Culling & 8-Band Sort** | Half-pixel center `(ix + 0.5, iy + 0.5)` subpixel/seam culling + `O(1)` 1-tile binning + 8-band logarithmic depth radix sort | `26.4 – 31.5 ms` (`32.4 ms` Bob NW) | `30.7 – 31.0 FPS` |
| **Pass 7 — `32×32` `loopnez` SWAR Water, `RGBA16` HUD & `TE` PLL** | `32×32` `extui` hoisted-load `.rwtext` `loopnez` SWAR (`0x07E0_F81F`) water kernel + Q16.16 `RGBA16` ROM HUD + bidirectional `TE` VBLANK PLL + true 128-bin `p99` | **`27.7 ms` avg (`32.5 – 37.7 ms` JRB swim, true `p99 41.5 ms`, `114 c/px`, `-47%` `c/px`)** | **`30.0 – 30.3 FPS` `TE`-locked (`27.8 – 29.6` JRB)** |

---

### 8.2 Key ESP32-S3 & Xtensa LX7 Lessons Learned

1. **Toolchain Pinning (`esp 1.95.0.0`) & `esp-hal 1.1.1` `.rwtext` `l32r` Relocations:** `esp-hal 1.1.1` emits `__pre_init` in `.rwtext` and its literal pool across separate `global_asm!` blocks; newer nightly compilers reset the section to `.text` between blocks, causing `dangerous relocation: l32r: literal placed after use`. Pinning `1.95.0.0` links `lto = "fat"` cleanly.
2. **Calibrated Octal PSRAM DQS Timing:** Using `PsramConfig::default()` (`esp-hal 1.1.1`'s calibrated `40 MHz DDR` eye taps) passes volatile R/W self-tests across all `8,192 KiB`, whereas forcing uncalibrated `80 MHz DDR` without ESP-IDF DQS training bit-shifts burst reads.
3. **IRAM `Cache_WriteBack_All()` Before NOR Flash Writes:** Because `8 MB` Octal PSRAM and `16 MB` SPI NOR Flash share the MSPI controller via `DCache`, dirty PSRAM lines must be flushed from an `.rwtext` IRAM stub before calling `esp-storage` ROM flash routines (`crates/rm64-platform-esp/src/save_flash.rs`).
4. **Why 50/50 Dual-Core Geometry Projection Was Subtracted (`ub-mode` Empirical Discipline):** Splitting `draw_mesh_coloreada` across both cores via an `83.8 KB` PSRAM worker buffer increased per-triangle cost (`1,178 -> 1,671 c/tri`) due to shared `64 KB` `DCache` line thrashing and delayed Core 1's `SPI2` QSPI drain (`30.9 -> 34.2 ms`). Keeping `draw_mesh_coloreada` single-pointer on Core 0 while overlapping `BINS_LISTOS`, 12-tile LPT rasterization, and `PreparaDibujo` proved measurably faster.

---

## 9. Architecture Decision Records (ADRs)

| ADR | Decision | Architectural Consequence |
| :---: | :--- | :--- |
| **ADR-001** | Host/Pi First, ESP32-S3 as Target | Pure physics, input, audio, save, and raster logic live in host-testable `no_std` crates (`1,000+` tests in `cargo test`). |
| **ADR-002** | Clean-Room Reimplementation + Golden Traces | No line-by-line C translation or pervasive `unsafe`; `sm64` serves strictly as an executable numerical specification. |
| **ADR-003 / 004** | `no_std` 6-Crate DAG | Enforces strict inward dependencies and blocks `std` or circular coupling in CI. |
| **ADR-005 / 021** | `DrawList` Vocabulary in `rm64-assets` | Decouples `rm64-core` from `rm64-render` completely across a zero-copy plain-data boundary. |
| **ADR-006 / 007** | Sort-Middle `12 × (80×40)` Tiles @ `240×160` | Keeps active RGB565 + 16-bit Z tile buffers (`12.8 KB`) inside 1-cycle internal SRAM with 2× output scaling (`480×320`). |
| **ADR-008 / 016** | `ST77922` QSPI & `ST7796S` i8080 GDMA | Supports both integrated `40 MHz` Quad-SPI `ES3C35P` panels and discrete 8-bit `LCD_CAM` i8080 displays with DMA overlap. |
| **ADR-009** | Offline Asset Compilation (`BlobHeader v4`) | Resolves display lists, GeoLayouts, skeletons, MIO0 textures, skyboxes, and `VADPCM` banks at build time (`0` runtime F3D microcode overhead). |
| **ADR-010** | Fixed 30 Hz Simulation Step | Matches original N64 frame timing via `CCOUNT` (`8,000,000` cycles) without altering physics constants. |
| **ADR-011 / 012** | Fixed Index Pools & Zero Heap `alloc` | Eliminates heap fragmentation, allocator jitter, and OOM panics across the frame loop. |
| **ADR-013** | Bare-Metal without FreeRTOS or `esp-wifi` | Reclaims `> 100 KB` of internal SRAM for tile buffers, `TMEM`, and `.rwtext` IRAM kernels with zero RTOS context-switch jitter. |
| **ADR-014** | `s16` Binary Angles & Integer `±80` Stick | Preserves exact N64 fixed-circle angle wrap-around and stick acceleration curves. |
| **ADR-015 / 023** | Static Compiled Behavior Table | Compiles `533` N64 behavior scripts into static Rust descriptors + runtime loop executors (`100.0%` active world coverage + `10,805` dynamic solid platform collision tris). |
| **ADR-017** | Overlapped Dual-Core Lock-Free Pipeline | Overlaps Core 0 simulation/geometry with Core 1 bin radix sort, dynamic 12-tile LPT work-stealing, QSPI GDMA, and `24 kHz` audio. |
| **ADR-018** | Native `esp-hal 1.1.1` | Uses modern `esp-hal` 1.x `SpiDma`, `LcdCam`, `I2s`, `Psram`, and `CpuControl` APIs directly in `no_std` Rust. |
| **ADR-020** | `libm::sqrtf` (`force-soft-floats`) Only | Guarantees cross-architecture IEEE-754 square-root bit-exactness (`0x02be27d46f06d1dd`). |
| **ADR-022** | Isolated 12-Mode Lakitu Camera | Separates radial, inward/outward area-radial, fixed, swim/fly, cannon, first-person, boss, slide, spiral-stairs, and 8-direction solvers with bisected hysteresis wall collision. |
| **ADR-024** | Reference vs. Acceleration & Cycle Budgets | Mandates `CCOUNT` silicon measurements and zero golden-trace drift for every `.rwtext` / dual-core optimization. |

---

## 10. Intellectual Property & Clean-Room Notice

This repository distributes **original Rust source code, hardware drivers, build-time extraction tools, and deterministic input test vectors (`.inp` / numerical kinematics traces)**:

- **Zero Nintendo ROM images (`.z64`, `.n64`, `.v64`), extracted `.rm64blob` / `assets.bin` archives, raw texture atlases, or `VADPCM` / `.m64` audio banks** are stored in or distributed as binary blobs in this repository, and all workspace `Cargo.toml` manifests set `publish = false`. (The low-resolution `480×320` documentation screenshots under `docs/images/` are illustrative framebuffer captures rendered locally using a user-supplied US ROM to document hardware and rasterizer output.)
- `.gitignore` mechanically excludes `*.z64`, `*.n64`, `*.v64`, `*.rm64blob`, `crates/rm64-math/generated/`, and `/reference/`.
- Users must supply a clean `n64decomp/sm64` source tree (`RM64_DECOMP`) plus their own legally acquired *Super Mario 64* ROM locally to extract `target/assets.bin` via `tools/asset-extract`.
- The [MIT License](LICENSE) covers strictly RM64's original Rust code, hardware drivers, and build tools; it does not cover or grant rights to *Super Mario 64* assets, characters, audio, or trademarks. *Nintendo 64* and *Super Mario 64* are trademarks of Nintendo Co., Ltd. This independent engineering project is neither affiliated with nor endorsed by Nintendo.

---

## 11. Community, Security & Governance

- **Contributing Guidelines:** Architecture boundaries, memory/cycle budgets, clean-room IP rules, and verification commands are documented in [CONTRIBUTING.md](CONTRIBUTING.md).
- **Code of Conduct:** Community standards and evidence-based technical discussion guidelines are established in [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
- **Security Policy:** Private vulnerability reporting instructions and security-critical trust boundaries (untrusted ROM/asset parsers, zero-copy `bytemuck` validation, dual-core atomics, and MSPI `FlashSave` coherency) are detailed in [SECURITY.md](SECURITY.md).

---

## License

Licensed under the MIT License. See [LICENSE](LICENSE) for full license terms.

---

## Contact

Author: **Jorge Gaspar Beltre Rivera**  
Project: **RM64 — Bare-Metal 3D Game Engine in `no_std` Rust for ESP32-S3**

<p align="center">
  <a href="https://www.linkedin.com/in/jorge-gaspar-beltre-rivera/" target="_blank"><img src="https://user-images.githubusercontent.com/74038190/235294012-0a55e343-37ad-4b0f-924f-c8431d9d2483.gif" alt="LinkedIn" width="100"></a>
  <a href="https://github.com/JorgeGBeltre" target="_blank"><img src="https://user-images.githubusercontent.com/74038190/212257468-1e9a91f1-b626-4baa-b15d-5c385dfa7ed2.gif" alt="GitHub" width="100"></a>
  <a href="mailto:Jorgegaspar3021@gmail.com"><img src="https://user-images.githubusercontent.com/74038190/216122065-2f028bae-25d6-4a3c-bc9f-175394ed5011.png" alt="E-Mail" width="100"></a>
</p>

---

## Support

This project is developed independently. Even a small contribution helps dedicate more time to bare-metal Xtensa LX7 optimizations, hardware bring-up, and open-source systems engineering.

<p align="center">
  <a href="https://www.paypal.com/donate/?hosted_button_id=2VLA8BWT967LU">
    <img src="https://www.paypalobjects.com/webstatic/icon/pp258.png"
         alt="Donate with PayPal"
         height="60">
  </a>
</p>
