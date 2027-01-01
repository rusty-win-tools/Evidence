<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Evidence: Compare documents with precise source references"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Evidence</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/Evidence/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/Evidence/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/Evidence/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/Evidence/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#compare-two-policies">Compare two policies</a> &middot; <a href="#privacy-and-controls">Privacy</a> &middot; <a href="#build-and-test">Build</a> &middot; <a href="https://github.com/rusty-win-tools/Evidence/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

Compare the actual wording in local documents. Search across files, choose a passage from each, and export a review with citations, differences and gaps. Evidence does not answer questions about coverage or decide what a policy means.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/Evidence/releases/latest/download/Evidence-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/Evidence/releases/latest/download/Evidence-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/Evidence/releases/latest/download/Evidence-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/Evidence/releases/latest/download/Evidence-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Evidence** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `Evidence.exe`. Keep `rusty-evidence-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`Evidence.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\Evidence-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/Evidence/releases/latest/download/SHA256SUMS.txt) from the same release.

## Compare two policies

1. In **Documents**, choose **Add files** or drop several files into the window. Check any gaps or import errors. **Read extracted text** shows what is searchable, page by page.
2. In **Search**, try `repair warranty | guarantee`. Press **Enter** or **Find**. The vertical bar means *or*. **All within 30 words** looks for every distinct word of an alternative in a single 30-word window. **Adjacent words** requires the words in order with no intervening words. Both modes ignore punctuation and case, match whole words, and never join pages.
3. Select a file. Filter by **Matches** or **Gaps** to find hits or inspect missing, insufficient and partially unreadable evidence. Use the arrows, type a match number, or open **Jump to a match**. **Include surrounding text** widens the excerpt, useful when a heading and its terms are on separate lines. **Read in context** opens the extracted page with the match highlighted, not an external viewer.
4. In **Compare**, select files A and B and check the chosen passage on each side. The summary compares literal dates, amounts and quantities. Expand **Words found on just one side** to inspect wording differences, including possible exceptions. **Mark as insufficient evidence** keeps the excerpt for inspection but excludes it from the difference summary. Choosing another match clears that mark.
5. Choose **Add pair to review**, or **Add all to review** in Search for one selection or gap per file. Repeat for more clauses. In **Review**, inspect each snapshot, add a reviewer note and **Export all** to a new UTF-8 `.txt` file or **Copy all** to the clipboard. Existing files are not overwritten.

## What the results mean

- Supported: text-bearing **PDF**, and **TXT, TEXT, MD, MARKDOWN, CSV, TSV, LOG** as UTF-8 or BOM-marked UTF-16. Tables are searched as text. Convert other formats to plain text or a searchable PDF first.
- PDF page numbers are physical positions starting at 1, not printed page labels. PDF lines refer to extraction order. Plain text uses source line numbers; a form feed starts another page. Line endings in plain text are normalized. Excerpts are contiguous text, not paraphrases.
- Image-only, blank and failed pages are listed. There is **no OCR**. On mixed pages only the readable text layer is indexed. Fonts, columns, line wrapping, hyphenation and tables can change extraction order or hide text. Check the original. For scans, import a searchable copy made with a trusted OCR tool. For locked PDFs, use an unlocked copy you are entitled to read.
- **Missing evidence** means no matching searchable text, or an insufficient match flagged by the reviewer. It does not prove absence. A file with no searchable content is marked separately. Values are text patterns, not a semantic comparison: identifiers can resemble amounts, and equivalent dates or units can appear different. Word sets ignore order, repetition and case.
- Import and search run on background workers. An in-memory word-position index avoids rereading documents for each query. Limits: 512 files, 64 MiB per input, 2,000 pages per file, 96 MiB of extracted text and six million indexed words in the workspace. Split oversized files. Search accepts up to eight alternatives, 30 words each, 256 characters total. A `+` indicates more than the first 1,000 locations per file; narrow the query.

## Privacy and controls

No accounts, network services, external PDF reader or model downloads. The app reads only files you choose. The index, searches and review live in memory. Removing documents does not delete files on disk or change existing review snapshots. To refresh a changed file, remove and import it again. Export before closing; the report is not a reloadable project. Reports and clipboard copies include full paths, excerpts and notes. Windows clipboard history or sync may retain copies.

Appearance, the matching mode and the app's session lock live in `%LOCALAPPDATA%\Rusty\Evidence.WinUI`. No document cache is written there.

| Shortcut | Action |
| --- | --- |
| Ctrl+O | Add documents |
| Ctrl+F | Go to Search |
| Enter in search | Run the query |
| Ctrl+S | Export the review |
| Ctrl+B | Toggle the sidebar |
| Esc | Close the reader or dismiss a dialog |

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

To reuse inputs, drop them into the app first. **Attach last drop** adds up to
64 local paths to a draft. Saving records the paths in plain text, not the files
or unsaved changes. Review the list and use **Open inputs in this view** to send
it through the normal drop handler. Existing format and item limits still apply.
Removing a workset never removes source files.

From Hub or a shortcut, `Evidence.exe --handoff "C:\Example\input"` routes local
paths through the same import flow at startup. Use supported input types only.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\Evidence.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyEvidence.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `Evidence.exe` in the build output. Keep `rusty-evidence-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build and test

Use current stable Rust with the Windows MSVC toolchain, Visual Studio C++ Build Tools and a Windows SDK including the resource compiler. The native UI uses the vendored `pulse_ui` (eframe/egui), with `rfd` for file dialogs, `pdf-extract` for PDF text and `regex` for literal values. Cargo fetches dependencies on the first build.

```powershell
cargo fmt --all --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
.\release.ps1
```

For an ARM64 cross-build, install the corresponding Rust and MSVC targets and use `.\release.ps1 -Architecture arm64`. The tests generate their own PDF with a non-text middle page and exercise indexing, citations, comparison, gaps and non-overwriting export.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
