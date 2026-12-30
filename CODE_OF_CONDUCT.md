# Code of Conduct

## Our Commitment
We are committed to a respectful, professional, and welcoming environment for everyone participating in RM64 (`rm64-esp32`). The project spans `no_std` Rust systems programming, dual-core Xtensa LX7 / ESP32-S3 bare-metal hardware bring-up, sort-middle software 3D rasterization, deterministic game physics, N64 `VADPCM` / `.m64` audio synthesis, zero-copy XIP asset pipelines, and bit-exact golden-trace validation. Technical disagreement is welcome when expressed constructively and backed by measurements.

## Expected Behavior
- Be respectful, professional, and considerate.
- Critique technical designs, cycle measurements, and evidence — never individuals.
- Welcome contributors with different backgrounds and levels of embedded or graphics experience.
- Explain disagreements clearly and remain open to empirical verification and code review.
- Respect project processes, architectural invariants, and maintainer decisions.
- Respect intellectual property boundaries: never post, link to, attach, or commit copyrighted Nintendo ROM images (`.z64`, `.n64`, `.v64`), extracted `.rm64blob` / `assets.bin` archives, or proprietary SDK assets.
- Use reproducible evidence (`CCOUNT` cycle counts, stack watermarks, golden-trace diffs, and exact build commands) when discussing performance, hardware constraints, or N64 simulation fidelity.

## Unacceptable Behavior
Harassment, discrimination, threats, intimidation, personal attacks, doxxing, publishing confidential information, sharing pirated ROMs or copyrighted asset dumps, deliberately misrepresenting build, test, benchmark, or physical hardware verification results, and repeatedly disrupting technical discussions are not acceptable.

## Technical Discussions
Disagreements about ESP32-S3 hardware constraints (512 KB internal SRAM, `.rwtext` IRAM capacity, 8 MB Octal PSRAM MSPI contention, QSPI / i8080 display DMA bandwidth), Xtensa LX7 Windowed ABI and FPU behavior, software rasterizer trade-offs, or N64 physics/animation fidelity must remain evidence-based. Report suspected behavioral or hardware discrepancies with the relevant reference function or hardware datasheet section, a minimal reproducible `.inp` sequence or unit test, and exact host or serial telemetry output.

A technical disagreement alone is not a Code of Conduct violation. Contributors may request clarification or propose alternatives through normal review channels.

## Maintainer Responsibilities
Maintainers may edit or remove contributions (including any issue, comment, or pull request containing copyrighted ROM material or sensitive data) and restrict participation when necessary to protect the community and the clean-room integrity of the repository. Reports should be handled as confidentially as reasonably possible. Retaliation against good-faith reporters is prohibited.

## Reporting
Report unacceptable behavior privately to the project maintainers using the contact details listed in [README.md](README.md). Do not publish sensitive personal details in a public issue. For security vulnerabilities, follow [SECURITY.md](SECURITY.md).

Include a clear description, the relevant issue/PR or communication channel, approximate date, links or context, and any immediate confidentiality or legal concern.

## Enforcement
Maintainers will review reports and determine a proportionate response. Actions may include a warning, content removal, history scrubbing of prohibited binary assets, temporary restriction, or permanent exclusion.

## Scope
This policy applies to repository issues, pull requests, code reviews, discussions, project communication channels, and public spaces when someone is representing the project.

## Attribution
This policy is informed by the principles and structure of Contributor Covenant 2.1 and adapted for this project's bare-metal embedded engineering, clean-room intellectual property, and security-sensitive context.
